/*
 * Copyright 2025 Google LLC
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

import android.Manifest
import android.bluetooth.BluetoothDevice.PHY_LE_1M
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertisingSetCallback
import android.bluetooth.le.AdvertisingSetParameters
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.os.Build
import android.os.ParcelUuid
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import com.google.android.gms.nearby.medium.ble.ffi.AdvertisePriorityFfi
import com.google.android.gms.nearby.medium.ble.ffi.AdvertisingEventFfi
import com.google.android.gms.nearby.medium.ble.ffi.AdvertisingException
import com.google.android.gms.nearby.medium.ble.ffi.AdvertisingHandleFfi
import com.google.android.gms.nearby.medium.ble.ffi.AdvertisingRequestFfi
import com.google.android.gms.nearby.medium.ble.ffi.BleFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattClientFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattErrorFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServerFfi
import com.google.android.gms.nearby.medium.ble.ffi.GattServiceFfi
import com.google.android.gms.nearby.medium.ble.ffi.L2capConnectionException
import com.google.android.gms.nearby.medium.ble.ffi.L2capConnectionToken
import com.google.android.gms.nearby.medium.ble.ffi.L2capServerFfi
import com.google.android.gms.nearby.medium.ble.ffi.ScanDataType
import com.google.android.gms.nearby.medium.ble.ffi.ScanEventFfi
import com.google.android.gms.nearby.medium.ble.ffi.ScanEventReceiver
import com.google.android.gms.nearby.medium.ble.ffi.ScanException
import com.google.android.gms.nearby.medium.ble.ffi.ScanPriorityFfi
import com.google.android.gms.nearby.medium.ble.ffi.ScanRequestFfi
import com.google.android.gms.nearby.medium.ble.ffi.ScanResultFfi
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.channels.onFailure

/**
 * Implements the `BleFfi` interface, providing the concrete BLE functionality required by the
 * native Rust code.
 *
 * This class is responsible for initiating BLE scans based on requests from the Rust layer. It
 * configures and starts the scan using the Android Bluetooth LE APIs, then hands off the management
 * of the active scan to a [CoreScanEventReceiver] instance.
 */
class CoreBle(private val platformBle: PlatformBle) : BleFfi {
  /**
   * Creates a [CoreBle] instance with the default [AndroidBle] implementation.
   *
   * @param context The [Context] to use for the [AndroidBle] implementation.
   */
  constructor(context: Context) : this(AndroidBle(context)) {
    Log.i(TAG, "Created BLE with default paltfrom BLE implementation.")
  }

  private val l2capServerSockets = ConcurrentHashMap<Int, PlatformBluetoothServerSocket>()
  private val l2capSockets = ConcurrentHashMap<L2capConnectionToken, PlatformBluetoothSocket>()
  private val nextL2capConnectionToken = AtomicLong(1)

  /**
   * Starts a BLE scan based on the provided [ScanRequestFfi].
   *
   * This function configures and starts the scan using the Android Bluetooth LE APIs, then hands
   * off the management of the active scan to a [CoreScanEventReceiver] instance.
   *
   * @param filter The [ScanRequestFfi] containing the filter and priority for the scan.
   * @return A [ScanEventReceiver] instance for receiving scan events.
   * @throws ScanException.InvalidScanFilterUuid if the filter UUID is invalid.
   * @throws ScanException.StartFailure if the scan failed to start in the Android layer.
   */
  @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
  @RequiresApi(Build.VERSION_CODES.O)
  override fun startScan(filter: ScanRequestFfi): ScanEventReceiver {
    Log.i(TAG, "Starting BLE scan; filter: $filter")
    val serviceUuid =
      uuid(filter.filterUuid)
        ?: run {
          Log.e(TAG, "Failed to start BLE scan: invalid UUID length")
          throw ScanException.InvalidScanFilterUuid()
        }
    val scanMode = calculateScanMode(filter.priority)

    val scanSettings =
      ScanSettings.Builder()
        .setScanMode(scanMode)
        .setPhy(PHY_LE_1M)
        .setCallbackType(ScanSettings.CALLBACK_TYPE_ALL_MATCHES)
        .setLegacy(false)
        .build()

    val serviceDataList = filter.serviceData
    val serviceDataMask = filter.serviceDataMask

    val scanFilters = buildList {
      if (serviceDataList != null && serviceDataMask != null) {
        // If service data and mask are provided, we create a filter for each service data and mask.
        for (serviceData in serviceDataList) {
          add(
            ScanFilter.Builder().setServiceData(serviceUuid, serviceData, serviceDataMask).build()
          )
        }
      } else {
        // We create two filters to handle different advertising patterns that are common in BLE:
        // 1. Devices advertising with the service UUID in the dedicated service UUID field. This is
        //    the standard way to announce a service.
        // 2. Devices advertising with service data, which also implicitly includes the service
        //    UUID. This is often used to broadcast a small amount of data related to the service.
        add(ScanFilter.Builder().setServiceUuid(serviceUuid).build())
        add(ScanFilter.Builder().setServiceData(serviceUuid, byteArrayOf(), byteArrayOf()).build())
      }
    }
    val channel = Channel<ScanEventFfi>(Channel.UNLIMITED)
    val callback =
      object : PlatformScanCallback {
        override fun onScanResult(callbackType: Int, result: PlatformScanResult) {
          val scanResultFfi =
            ScanResultFfi(
              bleAddress = result.bleAddress,
              data = result.data,
              dataType =
                when (result.dataType) {
                  PlatformScanDataType.SERVICE_DATA -> ScanDataType.SERVICE_DATA
                  PlatformScanDataType.DEVICE_NAME -> ScanDataType.DEVICE_NAME
                },
              txPowerLevel = result.txPowerLevel.toShort(),
              rssi = result.rssi.toShort(),
            )
          channel.trySend(ScanEventFfi.Result(scanResultFfi)).onFailure {
            Log.e(TAG, "Failed to send BLE scan result")
          }
        }

        override fun onScanFailed(errorCode: Int) {
          channel.trySend(ScanEventFfi.StartFailure).onFailure {
            Log.e(TAG, "Failed to send BLE scan failure event!")
          }
        }
      }

    try {
      platformBle.startScan(scanFilters, scanSettings, callback)
    } catch (e: Exception) {
      Log.e(TAG, "Start BLE scan failed", e)
      throw ScanException.StartFailure()
    }

    Log.i(TAG, "BLE scan started successfully; filters: $scanFilters, settings: $scanSettings")
    // The CoreScanEventReceiver takes ownership of the scan session, including the BLE
    // scanner, the channel for communicating events, and the scan callback. It is now
    // responsible for stopping the scan when requested by the Rust layer.
    return CoreScanEventReceiver(platformBle, channel, callback)
  }

  /**
   * Starts a BLE advertising session based on the provided [AdvertisingRequestFfi].
   *
   * This function configures and starts the advertising session using the Android Bluetooth LE
   * APIs, then hands off the management of the active advertising session to a
   * [CoreAdvertisingHandle] instance.
   *
   * @param request The [AdvertisingRequestFfi] containing the service UUID, data, and priority for
   *   the advertising session.
   * @return A [AdvertisingHandleFfi] instance for managing the advertising session.
   * @throws AdvertisingException.InvalidServiceUuid if the service UUID is invalid.
   * @throws AdvertisingException.AdvertisingDataTooLong if the advertising data is too long.
   * @throws AdvertisingException.StartFailure if the advertising session failed to start in the
   *   Android layer.
   */
  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
  override fun startAdvertising(request: AdvertisingRequestFfi): AdvertisingHandleFfi {
    Log.i(TAG, "Starting BLE advertising; request: $request")
    val serviceUuid =
      uuid(request.serviceUuid)
        ?: run {
          Log.e(TAG, "Failed to start BLE advertising: invalid service UUID length")
          throw AdvertisingException.InvalidServiceUuid()
        }
    val advertiseData =
      AdvertiseData.Builder()
        .addServiceData(serviceUuid, request.data)
        .setIncludeDeviceName(false)
        .setIncludeTxPowerLevel(false)
        .build()

    Log.i(
      TAG,
      "BLE raw advertising data for service UUID $serviceUuid: ${request.data.joinToString("") { "%02x".format(it) }}",
    )

    val channel = Channel<AdvertisingEventFfi>(Channel.UNLIMITED)
    val advertisingCallback =
      object : PlatformAdvertisingSetCallback {
        override fun onAdvertisingSetStarted(
          advertisingSet: PlatformAdvertisingSet?,
          txPower: Int,
          status: Int,
        ) {
          if (status == AdvertisingSetCallback.ADVERTISE_SUCCESS) {
            Log.i(TAG, "BLE advertising started successfully")
            val unused = channel.trySend(AdvertisingEventFfi.START_SUCCESS)
          } else {
            Log.e(TAG, "BLE advertising failed to start; errorCode: $status")
            val unused = channel.trySend(AdvertisingEventFfi.START_FAILURE)
          }
        }

        override fun onAdvertisingSetStopped(advertisingSet: PlatformAdvertisingSet) {
          Log.i(TAG, "BLE advertising stopped successfully")
        }
      }
    val advertisingSetParameters =
      AdvertisingSetParameters.Builder()
        .setLegacyMode(request.legacy)
        .setConnectable(request.isConnectable)
        .setScannable(request.legacy)
        .setInterval(calculateAdvertisingInterval(request.priority))
        .setTxPowerLevel(calculateTxPowerLevel(request.priority))
        .build()
    try {
      platformBle.startAdvertisingSet(
        advertisingSetParameters,
        advertiseData,
        null,
        null,
        null,
        advertisingCallback,
      )
    } catch (e: Exception) {
      Log.e(TAG, "startAdvertisingSet failed in BLE platform", e)
      throw AdvertisingException.StartFailure()
    }
    Log.i(TAG, "Started BLE advertising successfully")

    return CoreAdvertisingHandle(platformBle, channel, advertisingCallback)
  }

  /**
   * Starts a L2CAP server based on the provided [L2capServerFfi].
   *
   * This function configures and starts the L2CAP server using the Android Bluetooth LE APIs, then
   * hands off the management of the active L2CAP server to a [CoreL2capServer] instance.
   *
   * @return A [L2capServerFfi] instance for managing the L2CAP server.
   * @throws L2capConnectionException.ServerStartFailure if the L2CAP server failed to start in the
   *   Android layer.
   */
  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(
    allOf = [Manifest.permission.BLUETOOTH_CONNECT, Manifest.permission.BLUETOOTH_ADVERTISE]
  )
  override fun startL2capServer(): L2capServerFfi {
    Log.i(TAG, "Starting L2CAP server.")
    return try {
      val serverSocket =
        platformBle.startL2capServer() ?: throw IOException("Failed to start L2CAP server")
      l2capServerSockets[serverSocket.getPsm()] = serverSocket
      CoreL2capServer(serverSocket, l2capSockets, nextL2capConnectionToken)
    } catch (e: Exception) {
      Log.e(TAG, "Failed to start L2CAP server", e)
      throw L2capConnectionException.ServerStartFailure()
    }
  }

  /**
   * Starts a L2CAP connection to a remote device.
   *
   * This function configures and starts the L2CAP connection using the Android Bluetooth LE APIs,
   * then hands off the management of the active L2CAP connection to a [L2capConnectionToken]
   * instance.
   *
   * @param bleAddress The Bluetooth address of the remote device.
   * @param psm The PSM of the remote device.
   * @return A [L2capConnectionToken] instance for managing the L2CAP connection.
   * @throws L2capConnectionException.FailedToConnect if the L2CAP connection failed to start in the
   *   Android layer.
   */
  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
  override fun l2capConnect(bleAddress: String, psm: UShort): L2capConnectionToken {
    Log.i(TAG, "Starting L2CAP connection to $bleAddress on PSM $psm.")
    val socket =
      try {
        platformBle.createInsecureL2capChannel(bleAddress, psm.toInt())
          ?: throw IOException("Failed to create L2CAP channel")
      } catch (e: Exception) {
        Log.e(TAG, "Failed to create L2CAP channel for $bleAddress on PSM $psm", e)
        throw L2capConnectionException.FailedToConnect()
      }

    try {
      socket.connect()
      val token = L2capConnectionToken(nextL2capConnectionToken.getAndIncrement().toULong())
      l2capSockets[token] = socket
      return token
    } catch (e: Exception) {
      Log.e(TAG, "Failed to connect to L2CAP socket for $bleAddress on PSM $psm", e)
      socket.close()
      throw L2capConnectionException.FailedToConnect()
    }
  }

  /**
   * Reads data from a L2CAP connection.
   *
   * This function reads data from a L2CAP connection using the Android Bluetooth LE APIs.
   *
   * @param token The [L2capConnectionToken] the token representing an L2CAP connection.
   * @param expectSize the expected size of the data to be read.
   * @return A [ByteArray] data read from the L2CAP connection.
   * @throws L2capConnectionException.ExceedMaxPacketSize if the expected size of the data to be
   *   read exceeds the maximum L2CAP allowed size.
   * @throws L2capConnectionException.SocketNotFound if the socket is not found.
   * @throws L2capConnectionException.IoException if an I/O error occurred during the L2CAP
   *   connection.
   */
  override fun l2capRead(token: L2capConnectionToken, expectSize: UInt): ByteArray {
    if (expectSize > MAX_L2CAP_PACKET_SIZE) {
      Log.e(
        TAG,
        "Requested read size $expectSize exceeds maximum L2CAP allowed size $MAX_L2CAP_PACKET_SIZE",
      )
      throw L2capConnectionException.ExceedMaxPacketSize()
    }
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "L2CAP read failed: socket not found for token ${token.id}")
          throw L2capConnectionException.SocketNotFound()
        }
    return try {
      val size = expectSize.toInt()
      val buffer = ByteArray(size)
      var totalBytesRead = 0

      while (totalBytesRead < size) {
        val requestedBytes = size - totalBytesRead
        val bytesRead = socket.read(buffer, totalBytesRead, requestedBytes)
        if (bytesRead < 0) {
          throw IOException("L2CAP read failed: reached end of stream")
        }
        totalBytesRead += bytesRead
      }

      buffer
    } catch (e: Exception) {
      l2capSockets.remove(token)?.let { removedSocket ->
        Log.e(TAG, "L2CAP Read failed for token ${token.id}", e)
        try {
          removedSocket.close()
        } catch (closeException: Exception) {
          Log.e(TAG, "L2CAP socket close failed for token ${token.id}", closeException)
        }
      } ?: Log.i(TAG, "L2CAP Read failed: socket already removed or closed.")
      throw L2capConnectionException.IoException()
    }
  }

  /**
   * Writes data to a L2CAP connection.
   *
   * This function writes data to a L2CAP connection using the Android Bluetooth LE APIs.
   *
   * @param token The [L2capConnectionToken] the token representing an L2CAP connection.
   * @param data The data to be written.
   * @throws L2capConnectionException.ExceedMaxPacketSize if the expected size of the data to be
   *   written exceeds the maximum L2CAP allowed size.
   * @throws L2capConnectionException.SocketNotFound if the socket is not found.
   * @throws L2capConnectionException.IoException if an I/O error occurred during the L2CAP
   *   connection.
   */
  override fun l2capWrite(token: L2capConnectionToken, data: ByteArray) {
    if (data.size.toUInt() > MAX_L2CAP_PACKET_SIZE) {
      Log.e(
        TAG,
        "Requested write size ${data.size} exceeds maximum L2CAP allowed size $MAX_L2CAP_PACKET_SIZE",
      )
      throw L2capConnectionException.ExceedMaxPacketSize()
    }
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "Socket not found in L2CAP write for token ${token.id}")
          throw L2capConnectionException.SocketNotFound()
        }
    try {
      socket.write(data, 0, data.size)
    } catch (e: Exception) {
      l2capSockets.remove(token)?.let { removedSocket ->
        Log.e(TAG, "L2CAP Write failed for token ${token.id}", e)
        try {
          removedSocket.close()
        } catch (closeException: Exception) {
          Log.e(TAG, "L2CAP socket close failed for token ${token.id}", closeException)
        }
      } ?: Log.i(TAG, "L2CAP Write failed: socket already removed or closed.")
      throw L2capConnectionException.IoException()
    }
  }

  /**
   * Flushes the L2CAP connection.
   *
   * This function flushes the L2CAP connection using the Android Bluetooth LE APIs.
   *
   * @param token The [L2capConnectionToken] the token representing an L2CAP connection.
   */
  override fun l2capFlush(token: L2capConnectionToken) {
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "L2CAP Socket not found for token ${token.id}")
          return
        }
    try {
      socket.flush()
    } catch (e: Exception) {
      l2capSockets.remove(token)?.let { removedSocket ->
        Log.e(TAG, "L2CAP Flush failed for token ${token.id}", e)
        try {
          removedSocket.close()
        } catch (closeException: Exception) {
          Log.e(TAG, "L2CAP socket close failed for token ${token.id}", closeException)
        }
      } ?: Log.i(TAG, "L2CAP Flush failed for token ${token.id}: socket already removed or closed.")
    }
  }

  /**
   * Closes the L2CAP connection.
   *
   * This function closes the L2CAP connection using the Android Bluetooth LE APIs.
   *
   * @param token The [L2capConnectionToken] the token representing an L2CAP connection.
   */
  override fun l2capClose(token: L2capConnectionToken) {
    Log.i(TAG, "Closing L2CAP connection for token ${token.id}")
    try {
      l2capSockets.remove(token)?.close()
    } catch (e: Exception) {
      Log.e(TAG, "L2CAP Close failed for token ${token.id}", e)
    }
  }

  /**
   * Connects to a GATT server at the specified Bluetooth address.
   *
   * @param bleAddress The Bluetooth address of the remote device.
   * @return A [GattClientFfi] instance for managing the GATT connection.
   * @throws GattErrorFfi.ConnectionTimeout if the GATT connection timed out.
   */
  override fun connectGatt(bleAddress: String): GattClientFfi {
    Log.i(TAG, "Connecting to GATT server at address $bleAddress")

    try {
      val clientInstance = CoreBleGattClient(platformBle, bleAddress)
      if (clientInstance.connect(GATT_CLIENT_CONNECT_TIMEOUT_MS)) {
        return clientInstance
      } else {
        throw GattErrorFfi.PlatformException()
      }
    } catch (e: Exception) {
      Log.e(TAG, "Failed to connect to GATT server at address $bleAddress", e)
      throw GattErrorFfi.ConnectionTimeout()
    }
  }

  /**
   * Starts a GATT server with the specified service.
   *
   * @param service The [GattServiceFfi] instance for managing the GATT service.
   * @return A [GattServerFfi] instance for managing the GATT server.
   * @throws GattErrorFfi.ServerStartFailed if the GATT server failed to start.
   */
  override fun startGattServer(service: GattServiceFfi): GattServerFfi {
    Log.i(TAG, "Starting GATT server")
    try {
      val serverInstance = CoreBleGattServer(platformBle, service)
      if (serverInstance.open(GATT_SERVER_OPEN_TIMEOUT_MS)) {
        return serverInstance
      } else {
        throw GattErrorFfi.ServerStartFailed()
      }
    } catch (e: Exception) {
      Log.e(TAG, "Failed to start GATT server", e)
      throw GattErrorFfi.ServerStartFailed()
    }
  }

  /**
   * Manages a single BLE scan session, bridging the callback-based Android BLE API with the
   * asynchronous world of Rust's `async/await`.
   *
   * This class is responsible for two primary tasks:
   * 1. Receiving scan events from a Kotlin Channel and exposing them through the `event()` suspend
   *    function, which can be called from the Rust FFI layer.
   * 2. Stopping the scan session via the `stopScan()` method, which cleans up the active scan
   *    callback and releases system resources.
   *
   * @property bleScanner The [BluetoothLeScanner] instance used to stop the scan.
   * @property channel The [Channel] that receives scan events from the active scan callback.
   * @property activeScanCallback The active [ScanCallback] to be unregistered when the scan is
   *   stopped.
   */
  private class CoreScanEventReceiver(
    private val platformBle: PlatformBle,
    private val channel: Channel<ScanEventFfi>,
    private var activeScanCallback: PlatformScanCallback,
  ) : ScanEventReceiver {
    override suspend fun event(): ScanEventFfi? {
      return try {
        channel.receive()
      } catch (_: ClosedReceiveChannelException) {
        Log.i(TAG, "BLE Scan session ended.")
        // The channel is closed, which signals the end of the scan session.
        null
      }
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
    override fun stopScan() {
      try {
        platformBle.stopScan(activeScanCallback)
      } catch (e: Exception) {
        Log.e(TAG, "Failed to stop BLE scan", e)
      }
    }
  }

  /**
   * Manages a single BLE advertising session, bridging the callback-based Android BLE API with the
   * Rust FFI layer.
   *
   * This class is responsible for stopping the advertising session via the `stop()` method, which
   * cleans up the active advertising callback and releases system resources.
   *
   * @property bleAdvertiser The [BluetoothLeAdvertiser] instance used to stop the advertisement.
   * @property advertisingCallback The active [android.bluetooth.le.AdvertiseCallback] to be
   *   unregistered when the advertisement is stopped.
   */
  @RequiresApi(Build.VERSION_CODES.O)
  private class CoreAdvertisingHandle(
    private val platformBle: PlatformBle,
    private val channel: Channel<AdvertisingEventFfi>,
    private val advertisingCallback: PlatformAdvertisingSetCallback,
  ) : AdvertisingHandleFfi {
    override suspend fun event(): AdvertisingEventFfi? {
      return try {
        channel.receive()
      } catch (_: ClosedReceiveChannelException) {
        // The channel is closed, which signals the end of the advertising session.
        Log.i(TAG, "BLE Advertising session ended.")
        null
      }
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
    @RequiresApi(Build.VERSION_CODES.O)
    override fun stopAdvertising() {
      Log.i(TAG, "BLE Advertising stopped.")
      try {
        platformBle.stopAdvertisingSet(advertisingCallback)
      } catch (e: Exception) {
        Log.e(TAG, "Failed to stop BLE advertising", e)
      }
    }
  }

  private class CoreL2capServer(
    private val serverSocket: PlatformBluetoothServerSocket,
    private val l2capSockets: ConcurrentHashMap<L2capConnectionToken, PlatformBluetoothSocket>,
    private val nextL2capConnectionToken: AtomicLong,
  ) : L2capServerFfi {
    @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
    @RequiresApi(Build.VERSION_CODES.Q)
    override fun psm(): UShort {
      try {
        return serverSocket.getPsm().toUShort()
      } catch (e: Exception) {
        Log.e(TAG, "Failed to get PSM for L2CAP server", e)
        return 0u
      }
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
    override suspend fun incomingConnection(): L2capConnectionToken? {
      return try {
        val socket = serverSocket.accept()
        val token = L2capConnectionToken(nextL2capConnectionToken.getAndIncrement().toULong())
        l2capSockets[token] = socket
        Log.i(TAG, "Incoming L2CAP connection accepted; token: ${token.id}")
        token
      } catch (_: IOException) {
        null
      }
    }

    override fun stop() {
      try {
        serverSocket.close()
      } catch (e: Exception) {
        Log.e(TAG, "Failed to close L2CAP server socket", e)
      }
    }
  }

  companion object {

    private const val TAG = "BETO_CORE_MEDIUM_BLE"
    private const val GATT_SERVER_OPEN_TIMEOUT_MS = 3000L
    private const val GATT_CLIENT_CONNECT_TIMEOUT_MS = 10000L
    private const val MAX_L2CAP_PACKET_SIZE = 65536u // 64KB

    // The standard Bluetooth Base UUID is used for deriving 128-bit UUIDs from shorter 16-bit or
    // 32-bit UUIDs, which is a common practice in BLE.
    private val BASE_UUID = ParcelUuid.fromString("00000000-0000-1000-8000-00805F9B34FB")

    fun bytesToUuid(bytes: ByteArray): UUID {
      val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
      return UUID(buffer.long, buffer.long)
    }

    fun uuidToBytes(uuid: UUID): ByteArray {
      val bb = ByteBuffer.wrap(ByteArray(16)).order(ByteOrder.BIG_ENDIAN)
      bb.putLong(uuid.mostSignificantBits)
      bb.putLong(uuid.leastSignificantBits)
      return bb.array()
    }

    /**
     * Converts a byte array from the FFI layer into a `ParcelUuid` that can be used by Android's
     * BLE APIs. This function supports 2-byte (16-bit), 4-byte (32-bit), and 16-byte (128-bit)
     * UUIDs.
     */
    private fun uuid(uuidBytes: ByteArray): ParcelUuid? {
      val length = uuidBytes.size
      if (length != 2 && length != 4 && length != 16) {
        return null
      }

      if (length == 16) {
        // For 128-bit UUIDs, the bytes are often transmitted in reverse order (little-endian).
        // The native representation is little-endian, so we construct the UUID
        // from the least significant bits (LSB) and most significant bits (MSB) to ensure the
        // correct byte order.
        val buffer = ByteBuffer.wrap(uuidBytes).order(ByteOrder.LITTLE_ENDIAN)
        val lsb = buffer.getLong(0)
        val msb = buffer.getLong(8)
        return ParcelUuid(UUID(msb, lsb))
      }

      // For 2 and 4 byte UUIDs (16-bit and 32-bit), we construct the full 128-bit UUID
      // by replacing a portion of the standard Bluetooth Base UUID. This is the standard way to
      // represent short UUIDs in the Bluetooth ecosystem.
      val shortUuid =
        when (length) {
          2 -> (uuidBytes[1].toLong() and 0xFF) + ((uuidBytes[0].toLong() and 0xFF) shl 8)
          4 ->
            (uuidBytes[3].toLong() and 0xFF) +
              ((uuidBytes[2].toLong() and 0xFF) shl 8) +
              ((uuidBytes[1].toLong() and 0xFF) shl 16) +
              ((uuidBytes[0].toLong() and 0xFF) shl 24)

          else -> return null // Should not happen due to the length check above.
        }

      val msb = BASE_UUID.uuid.mostSignificantBits + (shortUuid shl 32)
      val lsb = BASE_UUID.uuid.leastSignificantBits
      return ParcelUuid(UUID(msb, lsb))
    }

    /**
     * Maps the FFI scan priority, which is an abstract representation, to the corresponding Android
     * `ScanSettings` constant, which determines the actual scanning behavior.
     */
    private fun calculateScanMode(priority: ScanPriorityFfi): Int {
      return when (priority) {
        ScanPriorityFfi.LOW_LATENCY -> ScanSettings.SCAN_MODE_LOW_LATENCY
        ScanPriorityFfi.BALANCED -> ScanSettings.SCAN_MODE_BALANCED
        ScanPriorityFfi.LOW_POWER -> ScanSettings.SCAN_MODE_LOW_POWER
        ScanPriorityFfi.PASSIVE -> ScanSettings.SCAN_MODE_OPPORTUNISTIC
      }
    }

    @RequiresApi(Build.VERSION_CODES.O)
    private fun calculateAdvertisingInterval(priority: AdvertisePriorityFfi): Int {
      return when (priority) {
        AdvertisePriorityFfi.LOW_LATENCY -> AdvertisingSetParameters.INTERVAL_MIN
        AdvertisePriorityFfi.BALANCED -> AdvertisingSetParameters.INTERVAL_MEDIUM
        AdvertisePriorityFfi.LOW_POWER -> AdvertisingSetParameters.INTERVAL_MAX
      }
    }

    @RequiresApi(Build.VERSION_CODES.O)
    private fun calculateTxPowerLevel(priority: AdvertisePriorityFfi): Int {
      return when (priority) {
        AdvertisePriorityFfi.LOW_LATENCY -> AdvertisingSetParameters.TX_POWER_HIGH
        AdvertisePriorityFfi.BALANCED -> AdvertisingSetParameters.TX_POWER_MEDIUM
        AdvertisePriorityFfi.LOW_POWER -> AdvertisingSetParameters.TX_POWER_LOW
      }
    }
  }
}
