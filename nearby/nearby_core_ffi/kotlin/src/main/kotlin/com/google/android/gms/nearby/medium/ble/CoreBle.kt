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

  @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
  @RequiresApi(Build.VERSION_CODES.O)
  override fun startScan(filter: ScanRequestFfi): ScanEventReceiver {
    Log.i(TAG, "start BLE scanning: $filter")
    val serviceUuid =
      uuid(filter.filterUuid)
        ?: run {
          Log.e(TAG, "Invalid uuid length")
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

    // We create two filters to handle different advertising patterns that are common in BLE:
    // 1. Devices advertising with the service UUID in the dedicated service UUID field. This is the
    //    standard way to announce a service.
    // 2. Devices advertising with service data, which also implicitly includes the service UUID.
    //    This is often used to broadcast a small amount of data related to the service.
    val scanFilters =
      listOf(
        ScanFilter.Builder().setServiceUuid(serviceUuid).build(),
        ScanFilter.Builder().setServiceData(serviceUuid, byteArrayOf(), byteArrayOf()).build(),
      )
    val channel = Channel<ScanEventFfi>(Channel.UNLIMITED)
    val callback =
      object : PlatformScanCallback {
        override fun onScanResult(callbackType: Int, result: PlatformScanResult) {
          val scanResult = convertScanResult(result, serviceUuid) ?: return
          channel.trySend(ScanEventFfi.Result(scanResult)).onFailure {
            Log.e(TAG, "Failed to send scan result!")
          }
        }

        override fun onScanFailed(errorCode: Int) {
          channel.trySend(ScanEventFfi.StartFailure).onFailure {
            Log.e(TAG, "Failed to send scan start failure!")
          }
        }
      }

    platformBle.startScan(scanFilters, scanSettings, callback)

    Log.i(TAG, "BLE start scanning called: $scanFilters, $scanSettings.")
    // The CoreScanEventReceiver takes ownership of the scan session, including the BLE
    // scanner, the channel for communicating events, and the scan callback. It is now
    // responsible for stopping the scan when requested by the Rust layer.
    return CoreScanEventReceiver(platformBle, channel, callback)
  }

  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
  override fun startAdvertising(request: AdvertisingRequestFfi): AdvertisingHandleFfi {
    Log.i(TAG, "start advertising: $request")
    val serviceUuid =
      uuid(request.serviceUuid)
        ?: run {
          Log.e(TAG, "Invalid uuid length")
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
      "Raw advertisement data for $serviceUuid: ${request.data.joinToString { "%02X".format(it) }}",
    )

    val channel = Channel<AdvertisingEventFfi>(Channel.UNLIMITED)
    val advertisingCallback =
      object : PlatformAdvertisingSetCallback {
        override fun onAdvertisingSetStarted(
          advertisingSet: PlatformAdvertisingSet,
          txPower: Int,
          status: Int,
        ) {
          if (status == AdvertisingSetCallback.ADVERTISE_SUCCESS) {
            Log.i(TAG, "Advertising started successfully")
            val unused = channel.trySend(AdvertisingEventFfi.START_SUCCESS)
          } else {
            Log.e(TAG, "Advertising failed to start with error code: $status")
            val unused = channel.trySend(AdvertisingEventFfi.START_FAILURE)
          }
        }

        override fun onAdvertisingSetStopped(advertisingSet: PlatformAdvertisingSet) {
          Log.i(TAG, "Advertising stopped successfully")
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
      Log.e(TAG, "startAdvertisingSet crashed", e)
    }
    Log.i(TAG, "startAdvertisingSet called")

    return CoreAdvertisingHandle(platformBle, channel, advertisingCallback)
  }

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
    } catch (e: IOException) {
      Log.e(TAG, "Failed to start L2CAP server", e)
      throw L2capConnectionException.ServerStartFailure()
    }
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
  override fun l2capConnect(bleAddress: String, psm: UShort): L2capConnectionToken {
    Log.i(TAG, "Starting L2CAP connection to $bleAddress:$psm.")
    val socket =
      try {
        platformBle.createInsecureL2capChannel(bleAddress, psm.toInt())
          ?: throw IOException("Failed to create L2CAP channel")
      } catch (e: IOException) {
        Log.e(TAG, "Failed to create L2CAP channel", e)
        throw L2capConnectionException.FailedToConnect()
      }

    try {
      socket.connect()
      val token = L2capConnectionToken(nextL2capConnectionToken.getAndIncrement().toULong())
      l2capSockets[token] = socket
      return token
    } catch (e: IOException) {
      Log.e(TAG, "Failed to connect to L2CAP socket", e)
      throw L2capConnectionException.FailedToConnect()
    }
  }

  @RequiresApi(Build.VERSION_CODES.TIRAMISU)
  override fun l2capRead(token: L2capConnectionToken, expectSize: UInt): ByteArray {
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "Socket not found for token ${token.id}")
          throw L2capConnectionException.ConnectionClosed()
        }
    return try {
      val size = expectSize.toInt()
      val buffer = ByteArray(size)
      val bytesRead = socket.read(buffer, 0, size)
      if (bytesRead < size) {
        // If readNBytes returns less than size, it means the stream ended prematurely.
        l2capSockets.remove(token)
        socket.close()
        Log.e(TAG, "Read failed: Expected $size bytes, but only read $bytesRead bytes.")
        throw L2capConnectionException.ConnectionClosed()
      }
      Log.i(TAG, "Read L2CAP connection ${buffer.joinToString("") { "%02x".format(it) }}.")
      buffer
    } catch (e: IOException) {
      l2capSockets.remove(token)
      socket.close()
      Log.e(TAG, "Read failed", e)
      throw L2capConnectionException.ConnectionClosed()
    }
  }

  override fun l2capWrite(token: L2capConnectionToken, data: ByteArray) {
    Log.i(TAG, "Write to L2CAP connection ${data.joinToString("") { "%02x".format(it) }}.")
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "Socket not found for token ${token.id}")
          throw L2capConnectionException.ConnectionClosed()
        }
    try {
      socket.write(data, 0, data.size)
    } catch (e: IOException) {
      l2capSockets.remove(token)
      socket.close()
      Log.e(TAG, "Write failed", e)
      throw L2capConnectionException.ConnectionClosed()
    }
  }

  override fun l2capFlush(token: L2capConnectionToken) {
    val socket =
      l2capSockets[token]
        ?: run {
          Log.e(TAG, "Socket not found for token ${token.id}")
          throw L2capConnectionException.ConnectionClosed()
        }
    try {
      socket.flush()
    } catch (e: IOException) {
      l2capSockets.remove(token)
      socket.close()
      Log.e(TAG, "Flush failed", e)
      throw L2capConnectionException.ConnectionClosed()
    }
  }

  override fun l2capClose(token: L2capConnectionToken) {
    l2capSockets.remove(token)?.close()
  }

  override fun connectGatt(bleAddress: String): GattClientFfi {
    Log.i(TAG, "Connecting GATT to $bleAddress")

    try {
      val clientInstance = CoreBleGattClient(platformBle, bleAddress)
      if (clientInstance.connect(GATT_CLIENT_CONNECT_TIMEOUT_MS)) {
        return clientInstance
      } else {
        throw GattErrorFfi.PlatformException()
      }
    } catch (e: Exception) {
      Log.e(TAG, "Error connecting GATT", e)
      throw GattErrorFfi.ConnectionTimeout()
    }
  }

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
        // The channel is closed, which signals the end of the scan session.
        null
      }
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
    override fun stopScan() {
      platformBle.stopScan(activeScanCallback)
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
        null
      }
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
    @RequiresApi(Build.VERSION_CODES.O)
    override fun stopAdvertising() {
      Log.i(TAG, "Advertising stopped.")
      platformBle.stopAdvertisingSet(advertisingCallback)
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
      return serverSocket.getPsm().toUShort()
    }

    @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
    override suspend fun incomingConnection(): L2capConnectionToken? {
      return try {
        val socket = serverSocket.accept()
        val token = L2capConnectionToken(nextL2capConnectionToken.getAndIncrement().toULong())
        l2capSockets[token] = socket
        Log.i(TAG, "Incoming L2CAP connection")
        token
      } catch (_: IOException) {
        null
      }
    }

    override fun stop() {
      serverSocket.close()
    }
  }

  companion object {

    private const val TAG = "BETO_CORE_MEDIUM_BLE"
    private const val GATT_SERVER_OPEN_TIMEOUT_MS = 3000L
    private const val GATT_CLIENT_CONNECT_TIMEOUT_MS = 10000L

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

    /**
     * Converts an Android [ScanResult] to our custom FFI [ScanResultFfi], making it suitable for
     * passing to the Rust layer.
     *
     * This function handles two common advertising patterns to maximize compatibility with
     * different BLE devices:
     * 1. The advertisement data is in the service data field. This is the preferred method.
     * 2. The service UUID is advertised, and the data is in the device name field. This is a
     *    fallback for devices that use this pattern.
     */
    @RequiresApi(Build.VERSION_CODES.O)
    private fun convertScanResult(
      scanResult: PlatformScanResult,
      uuid: ParcelUuid,
    ): ScanResultFfi? {
      val serviceData = scanResult.serviceData[uuid]
      if (serviceData != null) {
        return ScanResultFfi(
          bleAddress = scanResult.bleAddress,
          data = serviceData,
          dataType = ScanDataType.SERVICE_DATA,
          txPowerLevel = scanResult.txPowerLevel,
          rssi = scanResult.rssi,
        )
      }
      // If service data is not found, check if the service UUID is present in the list of
      // advertised service UUIDs and, if so, use the device name as the data payload. This
      // provides a fallback mechanism for devices that don't use service data.
      if (!scanResult.serviceUuids.contains(uuid)) {
        // Can't find the UUID in service data or service uuid fields, so we can't associate
        // this scan result with the requested service.
        return null
      }
      val deviceNameBytes = scanResult.deviceName?.toByteArray() ?: return null

      return ScanResultFfi(
        bleAddress = scanResult.bleAddress,
        data = deviceNameBytes,
        dataType = ScanDataType.DEVICE_NAME,
        txPowerLevel = scanResult.txPowerLevel,
        rssi = scanResult.rssi,
      )
    }
  }
}
