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

import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothProfile
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicPermissionsFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattCharacteristicPropertiesFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattConnectionStateFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattDescriptorFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattErrorFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServerEventFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServerFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServiceFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattStatusFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattWriteTypeFfi
import java.io.ByteArrayOutputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.channels.onFailure
import kotlinx.coroutines.channels.trySendBlocking
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull

class CoreBleGattServer(
  private val platformBle: PlatformBle,
  private val serviceFfi: GattServiceFfi,
) : GattServerFfi, PlatformGattServerCallback {
  private val TAG = "CoreBleGattServer"
  private val callbackThread = HandlerThread("GattServerCallbackThread").apply { start() }
  private val callbackHandler = Handler(callbackThread.looper)
  private val callbackDispatcher =
    object : CoroutineDispatcher() {
      override fun dispatch(context: CoroutineContext, block: Runnable) {
        callbackHandler.post(block)
      }
    }
  private val callbackScope = CoroutineScope(callbackDispatcher)
  private val eventFFIChannel = Channel<GattServerEventFfi>(Channel.UNLIMITED)
  private var platformGattServer: PlatformGattServer? = null
  private var addedService: BluetoothGattService? = null

  private val handleGenerator = AtomicInteger(1)
  private val characteristicMap = ConcurrentHashMap<Int, BluetoothGattCharacteristic>()
  private val descriptorMap = ConcurrentHashMap<Int, BluetoothGattDescriptor>()
  private val charToHandleMap = ConcurrentHashMap<BluetoothGattCharacteristic, Int>()
  private val descToHandleMap = ConcurrentHashMap<BluetoothGattDescriptor, Int>()

  private val serviceAddedDeferredMap = ConcurrentHashMap<UUID, CompletableDeferred<Int>>()

  // Map to store connected devices
  private val connectedDevices = ConcurrentHashMap<String, BluetoothDevice>()

  private data class PrepareWriteData(
    val requestId: Int,
    val characteristic: BluetoothGattCharacteristic,
    val offset: Int,
    val value: ByteArray,
  )

  private val prepareWriteQueues = ConcurrentHashMap<String, MutableList<PrepareWriteData>>()

  fun open(timeoutMillis: Long): Boolean {
    platformGattServer = platformBle.openGattServer(this)
    if (platformGattServer == null) {
      Log.e(TAG, "Failed to open GATT server")
      return false
    }

    val service = createGattService(serviceFfi)
    if (service != null) {
      val deferred = CompletableDeferred<Int>()
      serviceAddedDeferredMap[service.uuid] = deferred

      if (platformGattServer?.addService(service) == true) {
        Log.i(TAG, "GATT service adding: ${service.uuid}")
        return runBlocking {
          withTimeoutOrNull(timeoutMillis) {
            val status = deferred.await()
            if (status == BluetoothGatt.GATT_SUCCESS) {
              Log.i(TAG, "GATT service added successfully: ${service.uuid}")
              true
            } else {
              Log.e(TAG, "Failed to add GATT service: ${service.uuid}, status: $status")
              false
            }
          }
            ?: run {
              Log.e(TAG, "Timeout waiting for GATT service to be added: ${service.uuid}")
              serviceAddedDeferredMap.remove(service.uuid)?.cancel()
              false
            }
        }
      } else {
        Log.e(TAG, "Failed to initiate add GATT service: ${service.uuid}")
        serviceAddedDeferredMap.remove(service.uuid)?.cancel()
        platformGattServer?.close()
        platformGattServer = null
        return false
      }
    } else {
      Log.e(TAG, "Failed to create GATT service from FFI")
      platformGattServer?.close()
      platformGattServer = null
      return false
    }
  }

  private fun createGattService(serviceFfi: GattServiceFfi): BluetoothGattService? {
    try {
      val serviceUuid = CoreBle.bytesToUuid(serviceFfi.uuid)
      val serviceType =
        if (serviceFfi.isPrimary) BluetoothGattService.SERVICE_TYPE_PRIMARY
        else BluetoothGattService.SERVICE_TYPE_SECONDARY
      val service = BluetoothGattService(serviceUuid, serviceType)

      for (charFfi in serviceFfi.characteristics) {
        val charUuid = CoreBle.bytesToUuid(charFfi.uuid)
        val properties = charFfi.properties.bits.toInt()
        val permissions = charFfi.permissions.bits.toInt()
        val characteristic = BluetoothGattCharacteristic(charUuid, properties, permissions)
        val charHandle = handleGenerator.getAndIncrement()
        characteristicMap[charHandle] = characteristic
        charToHandleMap[characteristic] = charHandle

        for (descFfi in charFfi.descriptors) {
          val descUuid = CoreBle.bytesToUuid(descFfi.uuid)
          val descPermissions = descFfi.permissions.bits.toInt()
          val descriptor = BluetoothGattDescriptor(descUuid, descPermissions)
          val descHandle = handleGenerator.getAndIncrement()
          descriptorMap[descHandle] = descriptor
          descToHandleMap[descriptor] = descHandle
          characteristic.addDescriptor(descriptor)
        }
        service.addCharacteristic(characteristic)
      }
      return service
    } catch (e: Exception) {
      Log.e(TAG, "Error creating service: $e")
      return null
    }
  }

  // GattServerFfi Implementation
  override suspend fun notifyCharacteristic(
    bleAddress: String,
    handle: UInt,
    characteristicUuid: ByteArray,
    data: ByteArray,
    writeType: GattWriteTypeFfi,
  ) {
    val server = platformGattServer ?: throw GattErrorFfi.PlatformException()
    val characteristic =
      characteristicMap[handle.toInt()] ?: throw GattErrorFfi.CharacteristicNotFound()
    val device = connectedDevices[bleAddress] ?: throw GattErrorFfi.DeviceNotFound()

    val confirm =
      when (writeType) {
        GattWriteTypeFfi.WITH_RESPONSE -> true
        GattWriteTypeFfi.WITHOUT_RESPONSE -> false
      }

    if (!server.notifyCharacteristicChanged(device, characteristic, confirm, data)) {
      Log.w(TAG, "Failed to queue notification to device $bleAddress")
    }
  }

  override suspend fun stop() {
    platformGattServer?.close()
    platformGattServer = null
    eventFFIChannel.close()
    callbackThread.quitSafely()
  }

  override suspend fun sendResponse(
    bleAddress: String,
    requestId: Int,
    status: GattStatusFfi,
    offset: Int,
    value: ByteArray?,
  ) {
    val server = platformGattServer ?: throw GattErrorFfi.PlatformException()
    val device = connectedDevices[bleAddress] ?: throw GattErrorFfi.DeviceNotFound()
    val androidStatus =
      if (status == GattStatusFfi.SUCCESS) BluetoothGatt.GATT_SUCCESS
      else BluetoothGatt.GATT_FAILURE
    if (!server.sendResponse(device, requestId, androidStatus, offset, value)) {
      Log.e(TAG, "sendResponse failed for device $bleAddress, requestId $requestId")
      throw GattErrorFfi.PlatformException()
    }
  }

  override suspend fun event(): GattServerEventFfi? {
    return try {
      eventFFIChannel.receive()
    } catch (_: ClosedReceiveChannelException) {
      null
    }
  }

  override fun getServices(): List<GattServiceFfi> {
    val currentService = addedService ?: return emptyList()

    val characteristicsFfi =
      currentService.characteristics.map { char ->
        val charHandle = charToHandleMap[char] ?: throw GattErrorFfi.InternalException()
        val descriptorsFfi =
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
          serviceHandle = serviceFfi.handle,
          uuid = CoreBle.uuidToBytes(char.uuid),
          properties = GattCharacteristicPropertiesFfi(bits = char.properties.toUByte()),
          permissions = GattCharacteristicPermissionsFfi(bits = char.permissions.toUShort()),
          descriptors = descriptorsFfi,
        )
      }

    return listOf(
      GattServiceFfi(
        handle = serviceFfi.handle,
        uuid = CoreBle.uuidToBytes(currentService.uuid),
        characteristics = characteristicsFfi,
        isPrimary = currentService.type == BluetoothGattService.SERVICE_TYPE_PRIMARY,
      )
    )
  }

  // PlatformGattServerCallback Implementation
  override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
    callbackScope.launch {
      Log.i(TAG, "onConnectionStateChange: ${device.address}, status=$status, newState=$newState")
      if (status != BluetoothGatt.GATT_SUCCESS) {
        Log.w(
          TAG,
          "onConnectionStateChange for ${device.address} received non-SUCCESS status: $status",
        )
      }

      val state =
        when (newState) {
          BluetoothProfile.STATE_CONNECTED -> {
            connectedDevices[device.address] = device
            GattConnectionStateFfi.CONNECTED
          }
          BluetoothProfile.STATE_DISCONNECTED -> {
            val address = device.address
            connectedDevices.remove(address)
            prepareWriteQueues.remove(address)
            GattConnectionStateFfi.DISCONNECTED
          }
          else -> return@launch
        }
      val event =
        GattServerEventFfi.ClientConnectionStateChanged(bleAddress = device.address, state = state)
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send ClientConnectionStateChanged event", e)
      }
    }
  }

  override fun onCharacteristicReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    characteristic: BluetoothGattCharacteristic,
  ) {
    callbackScope.launch {
      val handle = charToHandleMap[characteristic]
      if (handle == null) {
        Log.w(
          TAG,
          "onCharacteristicReadRequest: Unknown characteristic ${characteristic.uuid} from ${device.address}",
        )
        val unused =
          platformGattServer?.sendResponse(
            device,
            requestId,
            BluetoothGatt.GATT_FAILURE,
            offset,
            null,
          )
        return@launch
      }
      val event =
        GattServerEventFfi.CharacteristicReadRequest(
          bleAddress = device.address,
          requestId = requestId,
          handle = handle.toUInt(),
          uuid = CoreBle.uuidToBytes(characteristic.uuid),
          offset = offset,
        )
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send CharacteristicReadRequest event", e)
      }
    }
  }

  override fun onCharacteristicWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    characteristic: BluetoothGattCharacteristic,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  ) {
    callbackScope.launch {
      val handle = charToHandleMap[characteristic]
      Log.i(
        TAG,
        "onCharacteristicWrite: ${characteristic.uuid}, instanceId: ${characteristic.instanceId}, from ${device.address}, preparedWrite=$preparedWrite, responseNeeded=$responseNeeded, offset=$offset, value=${value?.contentToString() ?: "null"}",
      )
      if (handle == null) {
        Log.w(
          TAG,
          "onCharacteristicWriteRequest: Unknown characteristic ${characteristic.uuid} from ${device.address}",
        )
        if (responseNeeded) {
          val unused =
            platformGattServer?.sendResponse(
              device,
              requestId,
              BluetoothGatt.GATT_FAILURE,
              offset,
              null,
            )
        }
        return@launch
      }

      if (preparedWrite) {
        val deviceAddress = device.address
        val queue = prepareWriteQueues.computeIfAbsent(deviceAddress) { mutableListOf() }
        queue?.add(PrepareWriteData(requestId, characteristic, offset, value ?: byteArrayOf()))
        if (responseNeeded) {
          val unused =
            platformGattServer?.sendResponse(
              device,
              requestId,
              BluetoothGatt.GATT_SUCCESS,
              offset,
              value,
            )
        }
      } else {
        if (responseNeeded) {
          val unused =
            platformGattServer?.sendResponse(
              device,
              requestId,
              BluetoothGatt.GATT_SUCCESS,
              offset,
              value,
            )
        }
        val event =
          GattServerEventFfi.CharacteristicWriteRequest(
            bleAddress = device.address,
            requestId = requestId,
            handle = handle.toUInt(),
            uuid = CoreBle.uuidToBytes(characteristic.uuid),
            offset = offset,
            data = value ?: byteArrayOf(),
          )
        eventFFIChannel.trySendBlocking(event).onFailure { e ->
          Log.e(TAG, "Failed to send CharacteristicWriteRequest event", e)
        }
      }
    }
  }

  override fun onDescriptorReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    descriptor: BluetoothGattDescriptor,
  ) {
    callbackScope.launch {
      val handle = descToHandleMap[descriptor]
      if (handle == null) {
        Log.w(
          TAG,
          "onDescriptorReadRequest: Unknown descriptor ${descriptor.uuid} from ${device.address}",
        )
        val unused =
          platformGattServer?.sendResponse(
            device,
            requestId,
            BluetoothGatt.GATT_FAILURE,
            offset,
            null,
          )
        return@launch
      }
      val event =
        GattServerEventFfi.DescriptorReadRequest(
          bleAddress = device.address,
          requestId = requestId,
          handle = handle.toUInt(),
          uuid = CoreBle.uuidToBytes(descriptor.uuid),
          offset = offset,
        )
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send DescriptorReadRequest event", e)
      }
    }
  }

  override fun onDescriptorWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    descriptor: BluetoothGattDescriptor,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  ) {
    callbackScope.launch {
      val handle = descToHandleMap[descriptor]
      if (handle == null) {
        Log.w(
          TAG,
          "onDescriptorWriteRequest: Unknown descriptor ${descriptor.uuid} from ${device.address}",
        )
        if (responseNeeded) {
          val unused =
            platformGattServer?.sendResponse(
              device,
              requestId,
              BluetoothGatt.GATT_FAILURE,
              offset,
              null,
            )
        }
        return@launch
      }
      if (responseNeeded) {
        val unused =
          platformGattServer?.sendResponse(
            device,
            requestId,
            BluetoothGatt.GATT_SUCCESS,
            offset,
            value,
          )
      }
      val event =
        GattServerEventFfi.DescriptorWriteRequest(
          bleAddress = device.address,
          requestId = requestId,
          handle = handle.toUInt(),
          uuid = CoreBle.uuidToBytes(descriptor.uuid),
          offset = offset,
          data = value ?: byteArrayOf(),
        )
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send DescriptorWriteRequest event", e)
      }
    }
  }

  override fun onExecuteWrite(device: BluetoothDevice, requestId: Int, execute: Boolean) {
    callbackScope.launch {
      val deviceAddress = device.address
      val queue = prepareWriteQueues.remove(deviceAddress)

      if (queue == null || queue.isEmpty()) {
        Log.w(TAG, "onExecuteWrite: No prepared writes to execute for $deviceAddress")
        val unused =
          platformGattServer?.sendResponse(device, requestId, BluetoothGatt.GATT_FAILURE, 0, null)
        return@launch
      }

      if (execute) {
        val groupedWrites = queue.groupBy { it.characteristic }

        for ((characteristic, writes) in groupedWrites) {
          val handle = charToHandleMap[characteristic]
          if (handle == null) {
            Log.e(
              TAG,
              "onExecuteWrite: Handle not found for characteristic ${characteristic.uuid}, skipping",
            )
            continue
          }

          val sortedWrites = writes.sortedBy { it.offset }
          val assembledData = ByteArrayOutputStream()
          var currentOffset = 0
          var valid = true

          for (write in sortedWrites) {
            if (write.offset < currentOffset) {
              Log.e(TAG, "onExecuteWrite: Overlapping write detected for ${characteristic.uuid}")
              valid = false
              break
            }
            if (write.offset > currentOffset) {
              assembledData.write(ByteArray(write.offset - currentOffset))
            }
            assembledData.write(write.value)
            currentOffset = write.offset + write.value.size
          }

          if (valid) {
            val finalData = assembledData.toByteArray()
            val event =
              GattServerEventFfi.CharacteristicWriteRequest(
                bleAddress = deviceAddress,
                requestId = requestId,
                handle = handle.toUInt(),
                uuid = CoreBle.uuidToBytes(characteristic.uuid),
                offset = 0,
                data = finalData,
              )
            eventFFIChannel.trySendBlocking(event).onFailure { e ->
              Log.e(TAG, "Failed to send CharacteristicWriteRequest event for executed write", e)
            }
          } else {
            val unused =
              platformGattServer?.sendResponse(
                device,
                requestId,
                BluetoothGatt.GATT_FAILURE,
                0,
                null,
              )
            return@launch
          }
        }
        val unused =
          platformGattServer?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
      } else {
        Log.i(TAG, "onExecuteWrite: Cancelled prepared writes for $deviceAddress")
        val unused =
          platformGattServer?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
      }
    }
  }

  override fun onNotificationSent(device: BluetoothDevice, status: Int) {
    callbackScope.launch {
      if (status != BluetoothGatt.GATT_SUCCESS) {
        Log.e(TAG, "onNotificationSent for ${device.address} failed with status=$status")
      } else {
        Log.d(TAG, "onNotificationSent for ${device.address} successful")
      }
    }
  }

  override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
    callbackScope.launch {
      Log.i(TAG, "onMtuChanged for ${device.address} to $mtu")
      val event = GattServerEventFfi.MtuChanged(bleAddress = device.address, mtu = mtu.toUInt())
      eventFFIChannel.trySendBlocking(event).onFailure { e ->
        Log.e(TAG, "Failed to send MtuChanged event", e)
      }
    }
  }

  override fun onPhyRead(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) {
    Log.i(TAG, "onPhyRead for ${device.address}, txPhy=$txPhy, rxPhy=$rxPhy, status=$status")
  }

  override fun onPhyUpdate(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) {
    Log.i(TAG, "onPhyUpdate for ${device.address}, txPhy=$txPhy, rxPhy=$rxPhy, status=$status")
  }

  override fun onServiceAdded(status: Int, service: BluetoothGattService) {
    callbackScope.launch {
      Log.i(TAG, "onServiceAdded for service ${service.uuid}, status=$status")
      if (status == BluetoothGatt.GATT_SUCCESS) {
        this@CoreBleGattServer.addedService = service
      }
      serviceAddedDeferredMap.remove(service.uuid)?.complete(status)
    }
  }
}
