/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 *
 * you may not use this file except in compliance with the License.
 *
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 *
 * distributed under the License is distributed on an "AS IS" BASIS,
 *
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 *
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 *
 */
package com.google.android.gms.nearby.medium.ble

import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattService
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicPermissionsFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicPropertiesFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattClientEventFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattClientFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattConnectionStateFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattDescriptorFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattErrorFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServiceFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattWriteTypeFfi
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.channels.onFailure
import kotlinx.coroutines.channels.trySendBlocking
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

class CoreBleGattClient(private val platformBle: PlatformBle, private val bleAddress: String) :
  GattClientFfi, PlatformGattCallback {
  private val TAG = "CoreBleGattClient"

  companion object {
    /** The maximum MTU size for Bluetooth LE GATT. 517 is the maximum possible value. */
    private const val GATT_MAX_MTU = 517
  }

  private val callbackThread = HandlerThread("GattCallbackThread").apply { start() }
  private val callbackHandler = Handler(callbackThread.looper)
  private val callbackDispatcher =
    object : CoroutineDispatcher() {
      override fun dispatch(context: CoroutineContext, block: Runnable) {
        callbackHandler.post(block)
      }
    }
  private val callbackScope = CoroutineScope(callbackDispatcher)

  private val eventFFIChannel = Channel<GattClientEventFfi>(Channel.UNLIMITED)
  private var platformGattClient: PlatformGattClient? = null
  private val handleGenerator = AtomicInteger(1)

  // Maps to store relationships between generated handles and Android Bluetooth objects
  private val serviceMap = ConcurrentHashMap<Int, BluetoothGattService>()
  private val characteristicMap = ConcurrentHashMap<Int, BluetoothGattCharacteristic>()
  private val descriptorMap = ConcurrentHashMap<Int, BluetoothGattDescriptor>()

  // Reverse maps for efficient handle lookups
  private val charToHandleMap = ConcurrentHashMap<BluetoothGattCharacteristic, Int>()
  private val descToHandleMap = ConcurrentHashMap<BluetoothGattDescriptor, Int>()

  // Maps to store continuations for pending GATT operations
  private val readCharacteristicContinuations =
    ConcurrentHashMap<Int, CancellableContinuation<ByteArray>>()
  private val writeCharacteristicContinuations =
    ConcurrentHashMap<Int, CancellableContinuation<Unit>>()
  private val readDescriptorContinuations =
    ConcurrentHashMap<Int, CancellableContinuation<ByteArray>>()
  private val writeDescriptorContinuations = ConcurrentHashMap<Int, CancellableContinuation<Unit>>()

  private var connectDeferred: CompletableDeferred<Unit>? = null
  private var servicesDiscoveredDeferred: CompletableDeferred<Unit>? = null
  private var mtuChangedDeferred: CompletableDeferred<Unit>? = null

  fun connect(timeoutMillis: Long): Boolean {
    if (platformGattClient != null) {
      Log.w(TAG, "Already connected or connecting.")
      return true
    }

    val connDeferred = CompletableDeferred<Unit>()
    connectDeferred = connDeferred

    this.platformGattClient = platformBle.connectGatt(this.bleAddress, this)
    if (this.platformGattClient == null) {
      Log.e(TAG, "platformBle.connectGatt failed to return a client.")
      connectDeferred = null
      return false
    }

    return runBlocking {
      withTimeoutOrNull(timeoutMillis) {
        try {
          connDeferred.await()
          Log.i(TAG, "Connection process completed successfully.")
          true
        } catch (e: Exception) {
          Log.e(TAG, "Connection process failed in await: ${e.message}")
          false
        }
      }
        ?: run {
          Log.e(TAG, "Connection process timed out.")
          failAllConnectionDeferreds(GattErrorFfi.ConnectionTimeout(), "Timeout")
          cleanupClient()
          false
        }
    }
  }

  private fun failAllConnectionDeferreds(exception: Exception, context: String) {
    Log.w(TAG, "Failing connection deferreds: $context")
    servicesDiscoveredDeferred?.completeExceptionally(exception)
    mtuChangedDeferred?.completeExceptionally(exception)
    connectDeferred?.completeExceptionally(exception)
    servicesDiscoveredDeferred = null
    mtuChangedDeferred = null
    connectDeferred = null
  }

  private fun cleanupClient() {
    Log.i(TAG, "Cleaning up GATT client.")
    failAllConnectionDeferreds(GattErrorFfi.InternalException(), "Cleanup")
    platformGattClient?.disconnect()
    platformGattClient?.close()
    platformGattClient = null
  }

  private fun gattStatusToFfiError(status: Int): GattErrorFfi {
    return when (status) {
      BluetoothGatt.GATT_SUCCESS -> GattErrorFfi.InternalException()
      BluetoothGatt.GATT_READ_NOT_PERMITTED -> GattErrorFfi.OperationNotPermitted()
      BluetoothGatt.GATT_WRITE_NOT_PERMITTED -> GattErrorFfi.OperationNotPermitted()
      BluetoothGatt.GATT_INSUFFICIENT_AUTHENTICATION -> GattErrorFfi.InsufficientAuthentication()
      BluetoothGatt.GATT_INSUFFICIENT_AUTHORIZATION -> GattErrorFfi.InsufficientAuthorization()
      BluetoothGatt.GATT_INSUFFICIENT_ENCRYPTION -> GattErrorFfi.InsufficientAuthentication()
      BluetoothGatt.GATT_INVALID_ATTRIBUTE_LENGTH -> GattErrorFfi.InvalidHandle()
      BluetoothGatt.GATT_INVALID_OFFSET -> GattErrorFfi.InvalidHandle()
      BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED -> GattErrorFfi.OperationNotPermitted()
      else -> GattErrorFfi.PlatformException()
    }
  }

  override suspend fun readCharacteristic(handle: UInt, characteristicUuid: ByteArray): ByteArray {
    val client = platformGattClient ?: throw GattErrorFfi.PlatformException()
    val characteristic =
      characteristicMap[handle.toInt()] ?: throw GattErrorFfi.CharacteristicNotFound()
    return suspendCancellableCoroutine { continuation ->
      if (readCharacteristicContinuations.putIfAbsent(handle.toInt(), continuation) != null) {
        continuation.resumeWithException(
          GattErrorFfi.InternalException()
        ) // Operation already in progress
        return@suspendCancellableCoroutine
      }
      continuation.invokeOnCancellation { readCharacteristicContinuations.remove(handle.toInt()) }
      if (!client.readCharacteristic(characteristic)) {
        readCharacteristicContinuations.remove(handle.toInt())
        continuation.resumeWithException(GattErrorFfi.ReadFailed())
      }
    }
  }

  override suspend fun writeCharacteristic(
    handle: UInt,
    characteristicUuid: ByteArray,
    data: ByteArray,
    writeType: GattWriteTypeFfi,
  ) {
    val client = platformGattClient ?: throw GattErrorFfi.PlatformException()
    val characteristic =
      characteristicMap[handle.toInt()] ?: throw GattErrorFfi.CharacteristicNotFound()
    val androidWriteType =
      when (writeType) {
        GattWriteTypeFfi.WITH_RESPONSE -> BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
        GattWriteTypeFfi.WITHOUT_RESPONSE -> BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
      }
    return suspendCancellableCoroutine { continuation ->
      if (writeCharacteristicContinuations.putIfAbsent(handle.toInt(), continuation) != null) {
        continuation.resumeWithException(
          GattErrorFfi.InternalException()
        ) // Operation already in progress
        return@suspendCancellableCoroutine
      }
      continuation.invokeOnCancellation { writeCharacteristicContinuations.remove(handle.toInt()) }
      if (!client.writeCharacteristic(characteristic, data, androidWriteType)) {
        writeCharacteristicContinuations.remove(handle.toInt())
        continuation.resumeWithException(GattErrorFfi.WriteFailed())
      }
    }
  }

  override suspend fun setCharacteristicNotification(
    handle: UInt,
    characteristicUuid: ByteArray,
    enable: Boolean,
  ) {
    val client = platformGattClient ?: throw GattErrorFfi.PlatformException()
    val characteristic =
      characteristicMap[handle.toInt()] ?: throw GattErrorFfi.CharacteristicNotFound()
    if (!client.setCharacteristicNotification(characteristic, enable)) {
      throw GattErrorFfi.SubscriptionFailed()
    }
  }

  override suspend fun readDescriptor(handle: UInt, descriptorUuid: ByteArray): ByteArray {
    val client = platformGattClient ?: throw GattErrorFfi.PlatformException()
    val descriptor = descriptorMap[handle.toInt()] ?: throw GattErrorFfi.DescriptorNotFound()
    return suspendCancellableCoroutine { continuation ->
      if (readDescriptorContinuations.putIfAbsent(handle.toInt(), continuation) != null) {
        continuation.resumeWithException(
          GattErrorFfi.InternalException()
        ) // Operation already in progress
        return@suspendCancellableCoroutine
      }
      continuation.invokeOnCancellation { readDescriptorContinuations.remove(handle.toInt()) }
      if (!client.readDescriptor(descriptor)) {
        readDescriptorContinuations.remove(handle.toInt())
        continuation.resumeWithException(GattErrorFfi.ReadFailed())
      }
    }
  }

  override suspend fun writeDescriptor(handle: UInt, descriptorUuid: ByteArray, data: ByteArray) {
    val client = platformGattClient ?: throw GattErrorFfi.PlatformException()
    val descriptor = descriptorMap[handle.toInt()] ?: throw GattErrorFfi.DescriptorNotFound()
    return suspendCancellableCoroutine { continuation ->
      if (writeDescriptorContinuations.putIfAbsent(handle.toInt(), continuation) != null) {
        continuation.resumeWithException(
          GattErrorFfi.InternalException()
        ) // Operation already in progress
        return@suspendCancellableCoroutine
      }
      continuation.invokeOnCancellation { writeDescriptorContinuations.remove(handle.toInt()) }
      if (!client.writeDescriptor(descriptor, data)) {
        writeDescriptorContinuations.remove(handle.toInt())
        continuation.resumeWithException(GattErrorFfi.WriteFailed())
      }
    }
  }

  private fun populateHandleMaps(services: List<BluetoothGattService>) {
    serviceMap.clear()
    characteristicMap.clear()
    descriptorMap.clear()
    charToHandleMap.clear()
    descToHandleMap.clear()

    for (srv in services) {
      val serviceHandle = handleGenerator.getAndIncrement()
      serviceMap[serviceHandle] = srv
      for (char in srv.characteristics) {
        val charHandle = handleGenerator.getAndIncrement()
        characteristicMap[charHandle] = char
        charToHandleMap[char] = charHandle
        for (desc in char.descriptors) {
          val descHandle = handleGenerator.getAndIncrement()
          descriptorMap[descHandle] = desc
          descToHandleMap[desc] = descHandle
        }
      }
    }
  }

  override fun getServices(): List<GattServiceFfi> {
    val ffiServices =
      serviceMap.entries.map { (serviceHandle, srv) ->
        val characteristics =
          srv.characteristics.map { char ->
            val charHandle = charToHandleMap[char] ?: throw GattErrorFfi.InternalException()
            val descriptors =
              char.descriptors.map { desc ->
                val descHandle = descToHandleMap[desc] ?: throw GattErrorFfi.InternalException()
                GattDescriptorFfi(
                  handle = descHandle.toUInt(),
                  charHandle = charHandle.toUInt(),
                  uuid = CoreBle.uuidToBytes(desc.uuid),
                  permissions = GattCharacteristicPermissionsFfi(bits = desc.permissions.toUShort()),
                )
              }
            GattCharacteristicFfi(
              handle = charHandle.toUInt(),
              serviceHandle = serviceHandle.toUInt(),
              uuid = CoreBle.uuidToBytes(char.uuid),
              properties = GattCharacteristicPropertiesFfi(bits = char.properties.toUByte()),
              permissions = GattCharacteristicPermissionsFfi(bits = char.permissions.toUShort()),
              descriptors = descriptors,
            )
          }
        GattServiceFfi(
          handle = serviceHandle.toUInt(),
          uuid = CoreBle.uuidToBytes(srv.uuid),
          characteristics = characteristics,
          isPrimary = srv.type == BluetoothGattService.SERVICE_TYPE_PRIMARY,
        )
      }
    return ffiServices
  }

  override suspend fun disconnect() {
    cleanupClient()
    eventFFIChannel.close()
    callbackThread.quitSafely()
  }

  override suspend fun event(): GattClientEventFfi? {
    return try {
      eventFFIChannel.receive()
    } catch (_: ClosedReceiveChannelException) {
      null
    }
  }

  private fun cleanupPendingOperations(error: GattErrorFfi) {
    for ((_, cont) in readCharacteristicContinuations) {
      cont.resumeWithException(error)
    }
    readCharacteristicContinuations.clear()
    for ((_, cont) in writeCharacteristicContinuations) {
      cont.resumeWithException(error)
    }
    writeCharacteristicContinuations.clear()
    for ((_, cont) in readDescriptorContinuations) {
      cont.resumeWithException(error)
    }
    readDescriptorContinuations.clear()
    for ((_, cont) in writeDescriptorContinuations) {
      cont.resumeWithException(error)
    }
    writeDescriptorContinuations.clear()
  }

  // PlatformGattCallback Implementation
  override fun onConnectionStateChange(status: Int, newState: Int) {
    callbackScope.launch {
      Log.i(TAG, "onConnectionStateChange: status=$status, newState=$newState")

      when (newState) {
        BluetoothGatt.STATE_CONNECTED -> {
          if (status == BluetoothGatt.GATT_SUCCESS) {
            Log.i(TAG, "GATT Connected, starting discovery and MTU request")

            val sDeferred = CompletableDeferred<Unit>()
            val mDeferred = CompletableDeferred<Unit>()
            servicesDiscoveredDeferred = sDeferred
            mtuChangedDeferred = mDeferred

            callbackScope.launch {
              try {
                sDeferred.await()
                Log.i(TAG, "Services Discovered completed.")
                mDeferred.await()
                Log.i(TAG, "MTU Changed completed.")
                connectDeferred?.complete(Unit)
              } catch (e: Exception) {
                Log.e(TAG, "Error in connection setup coroutine", e)
                connectDeferred?.completeExceptionally(e)
                cleanupClient()
              } finally {
                servicesDiscoveredDeferred = null
                mtuChangedDeferred = null
                connectDeferred = null
              }
            }

            val discoveryStarted = platformGattClient?.discoverServices() ?: false
            if (!discoveryStarted) {
              val error = GattErrorFfi.InternalException()
              sDeferred.completeExceptionally(error)
            }

            val mtuRequested = platformGattClient?.requestMtu(GATT_MAX_MTU) ?: false
            if (!mtuRequested) {
              val error = GattErrorFfi.InternalException()
              mDeferred.completeExceptionally(error)
            }
          } else {
            Log.e(TAG, "GATT Connected state with error status: $status")
            failAllConnectionDeferreds(gattStatusToFfiError(status), "Connected with error")
            cleanupClient()
          }
        }
        BluetoothGatt.STATE_DISCONNECTED -> {
          Log.i(TAG, "GATT Disconnected")
          val error =
            if (status == BluetoothGatt.GATT_SUCCESS) {
              GattErrorFfi.ConnectionTimeout()
            } else {
              gattStatusToFfiError(status)
            }
          failAllConnectionDeferreds(error, "Disconnected")
          cleanupPendingOperations(error)
          eventFFIChannel
            .trySendBlocking(
              GattClientEventFfi.ConnectionStateChanged(GattConnectionStateFfi.DISCONNECTED)
            )
            .onFailure { e -> Log.e(TAG, "Failed to send DISCONNECTED event", e) }
          eventFFIChannel.close()
          cleanupClient()
        }
      }
    }
  }

  override fun onServicesDiscovered(status: Int) {
    callbackScope.launch {
      if (status == BluetoothGatt.GATT_SUCCESS) {
        val services = platformGattClient?.getServices() ?: emptyList()
        Log.i(TAG, "onServicesDiscovered: ${services.size} services")
        populateHandleMaps(services)
        servicesDiscoveredDeferred?.complete(Unit)
      } else {
        Log.e(TAG, "Service Discovery Failed: $status")
        servicesDiscoveredDeferred?.completeExceptionally(gattStatusToFfiError(status))
      }
    }
  }

  override fun onCharacteristicRead(
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray?,
    status: Int,
  ) {
    callbackScope.launch {
      val charHandle = charToHandleMap[characteristic]
      Log.i(
        TAG,
        "onCharacteristicRead: ${characteristic.uuid}, instanceId: ${characteristic.instanceId}, status: $status",
      )
      if (charHandle != null) {
        val continuation = readCharacteristicContinuations.remove(charHandle)
        if (continuation != null) {
          if (status == BluetoothGatt.GATT_SUCCESS) {
            continuation.resume(value ?: byteArrayOf())
          } else {
            continuation.resumeWithException(gattStatusToFfiError(status))
          }
        } else {
          Log.w(TAG, "No continuation for onCharacteristicRead handle $charHandle")
        }
      } else {
        Log.w(TAG, "No handle found for onCharacteristicRead ${characteristic.uuid}")
      }
    }
  }

  override fun onCharacteristicWrite(characteristic: BluetoothGattCharacteristic, status: Int) {
    callbackScope.launch {
      val charHandle = charToHandleMap[characteristic]
      Log.i(
        TAG,
        "onCharacteristicWrite: ${characteristic.uuid}, instanceId: ${characteristic.instanceId}, status: $status",
      )
      if (charHandle != null) {
        val continuation = writeCharacteristicContinuations.remove(charHandle)
        if (continuation != null) {
          if (status == BluetoothGatt.GATT_SUCCESS) {
            continuation.resume(Unit)
          } else {
            continuation.resumeWithException(gattStatusToFfiError(status))
          }
        } else {
          Log.w(TAG, "No continuation for onCharacteristicWrite handle $charHandle")
        }
      } else {
        Log.w(TAG, "No handle found for onCharacteristicWrite ${characteristic.uuid}")
      }
    }
  }

  override fun onCharacteristicChanged(
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray,
  ) {
    callbackScope.launch {
      Log.i(
        TAG,
        "onCharacteristicChanged: ${characteristic.uuid}, instanceId: ${characteristic.instanceId}",
      )
      val characteristicUuid = characteristic.uuid
      val charHandle = charToHandleMap[characteristic]
      val event =
        GattClientEventFfi.Notification(
          handle = charHandle?.toUInt() ?: 0u, // Or some error indication
          uuid = CoreBle.uuidToBytes(characteristicUuid),
          data = value,
        )
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send Notification event", e)
      }
    }
  }

  override fun onDescriptorRead(
    descriptor: BluetoothGattDescriptor,
    value: ByteArray?,
    status: Int,
  ) {
    callbackScope.launch {
      val descHandle = descToHandleMap[descriptor]
      Log.i(TAG, "onDescriptorRead: ${descriptor.uuid}, status: $status, handle: $descHandle")
      if (descHandle != null) {
        val continuation = readDescriptorContinuations.remove(descHandle)
        if (continuation != null) {
          if (status == BluetoothGatt.GATT_SUCCESS) {
            continuation.resume(value ?: byteArrayOf())
          } else {
            continuation.resumeWithException(gattStatusToFfiError(status))
          }
        } else {
          Log.w(TAG, "No continuation for onDescriptorRead handle $descHandle")
        }
      } else {
        Log.w(TAG, "No handle found for onDescriptorRead ${descriptor.uuid}")
      }
    }
  }

  override fun onDescriptorWrite(descriptor: BluetoothGattDescriptor, status: Int) {
    callbackScope.launch {
      val descHandle = descToHandleMap[descriptor]
      Log.i(TAG, "onDescriptorWrite: ${descriptor.uuid}, status: $status, handle: $descHandle")
      if (descHandle != null) {
        val continuation = writeDescriptorContinuations.remove(descHandle)
        if (continuation != null) {
          if (status == BluetoothGatt.GATT_SUCCESS) {
            continuation.resume(Unit)
          } else {
            continuation.resumeWithException(gattStatusToFfiError(status))
          }
        } else {
          Log.w(TAG, "No continuation for onDescriptorWrite handle $descHandle")
        }
      } else {
        Log.w(TAG, "No handle found for onDescriptorWrite ${descriptor.uuid}")
      }
    }
  }

  override fun onMtuChanged(mtu: Int, status: Int) {
    callbackScope.launch {
      Log.i(TAG, "onMtuChanged: mtu=$mtu, status=$status")
      if (status == BluetoothGatt.GATT_SUCCESS) {
        eventFFIChannel.trySendBlocking(GattClientEventFfi.MtuChanged(mtu.toUInt())).onFailure { e
          ->
          Log.e(TAG, "Failed to send MtuChanged event", e)
        }
        mtuChangedDeferred?.complete(Unit)
      } else {
        Log.e(TAG, "MTU Change Failed: $status")
        mtuChangedDeferred?.completeExceptionally(gattStatusToFfiError(status))
      }
    }
  }
}
