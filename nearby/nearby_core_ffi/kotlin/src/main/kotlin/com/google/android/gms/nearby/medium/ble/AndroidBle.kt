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

import android.Manifest
import android.bluetooth.BluetoothManager
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertisingSet
import android.bluetooth.le.AdvertisingSetCallback
import android.bluetooth.le.AdvertisingSetParameters
import android.bluetooth.le.BluetoothLeAdvertiser
import android.bluetooth.le.BluetoothLeScanner
import android.bluetooth.le.PeriodicAdvertisingParameters
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import java.util.concurrent.ConcurrentHashMap

/**  */
class AndroidBle(private val context: Context) : PlatformBle {
  private val bleManager: BluetoothManager =
    (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)
      ?: throw IllegalStateException("Bluetooth manager is null")
  private val bleScanner: BluetoothLeScanner =
    bleManager.adapter.bluetoothLeScanner
      ?: throw IllegalStateException("Bluetooth scanner is null")
  private val bleAdvertiser: BluetoothLeAdvertiser =
    bleManager.adapter.bluetoothLeAdvertiser
      ?: throw IllegalStateException("Bluetooth advertiser is null")
  private val scanCallbacks = ConcurrentHashMap<PlatformScanCallback, ScanCallback>()
  private val advertisingSetCallbacks =
    ConcurrentHashMap<PlatformAdvertisingSetCallback, AdvertisingSetCallback>()

  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
  override fun startScan(
    filters: List<ScanFilter>,
    settings: ScanSettings,
    callback: PlatformScanCallback,
  ) {

    val scanCallback =
      object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
          val platformResult = convertScanResult(result, filters)
          callback.onScanResult(callbackType, platformResult)
        }

        override fun onScanFailed(errorCode: Int) {
          callback.onScanFailed(errorCode)
        }
      }

    scanCallbacks[callback] = scanCallback
    bleScanner.startScan(filters, settings, scanCallback)
  }

  private fun convertScanResult(
    scanResult: ScanResult,
    filters: List<ScanFilter>,
  ): PlatformScanResult {
    val scanRecord = scanResult.scanRecord
    val txPower =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && scanResult.txPower != 127) {
        scanResult.txPower
      } else if (scanRecord != null && scanRecord.txPowerLevel != Int.MIN_VALUE) {
        scanRecord.txPowerLevel
      } else {
        0
      }

    if (scanRecord == null) {
      return PlatformScanResult(
        bleAddress = scanResult.device.address,
        data = byteArrayOf(),
        dataType = PlatformScanDataType.SERVICE_DATA,
        txPowerLevel = txPower,
        rssi = scanResult.rssi,
      )
    }

    var matchedServiceData: ByteArray? = null
    for (filter in filters) {
      val filterUuid = filter.serviceUuid ?: filter.serviceDataUuid
      if (filterUuid != null) {
        val serviceData = scanRecord.getServiceData(filterUuid)
        if (serviceData != null) {
          matchedServiceData = serviceData
          break
        }
      }
    }

    if (matchedServiceData == null && scanRecord.serviceData.isNotEmpty()) {
      matchedServiceData = scanRecord.serviceData.values.firstOrNull()
    }

    if (matchedServiceData != null) {
      return PlatformScanResult(
        bleAddress = scanResult.device.address,
        data = matchedServiceData,
        dataType = PlatformScanDataType.SERVICE_DATA,
        txPowerLevel = txPower,
        rssi = scanResult.rssi,
      )
    }

    val deviceNameBytes = scanRecord.deviceName?.toByteArray()
    if (deviceNameBytes != null) {
      return PlatformScanResult(
        bleAddress = scanResult.device.address,
        data = deviceNameBytes,
        dataType = PlatformScanDataType.DEVICE_NAME,
        txPowerLevel = txPower,
        rssi = scanResult.rssi,
      )
    }

    return PlatformScanResult(
      bleAddress = scanResult.device.address,
      data = byteArrayOf(),
      dataType = PlatformScanDataType.SERVICE_DATA,
      txPowerLevel = txPower,
      rssi = scanResult.rssi,
    )
  }

  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_SCAN)
  override fun stopScan(callback: PlatformScanCallback) {
    val scanCallback = scanCallbacks.remove(callback) ?: return
    bleScanner.stopScan(scanCallback)
  }

  /** Starts a BLE advertising set. */
  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
  override fun startAdvertisingSet(
    parameters: AdvertisingSetParameters,
    advertiseData: AdvertiseData,
    scanResponse: AdvertiseData?,
    periodicParameters: PeriodicAdvertisingParameters?,
    periodicData: AdvertiseData?,
    callback: PlatformAdvertisingSetCallback,
  ) {

    val advertisingSetCallback =
      object : AdvertisingSetCallback() {
        override fun onAdvertisingSetStarted(
          advertisingSet: AdvertisingSet?,
          txPower: Int,
          status: Int,
        ) {
          callback.onAdvertisingSetStarted(
            advertisingSet?.let { AndroidAdvertisingSet(it) },
            txPower,
            status,
          )
        }

        override fun onAdvertisingSetStopped(advertisingSet: AdvertisingSet) {
          callback.onAdvertisingSetStopped(AndroidAdvertisingSet(advertisingSet))
        }
      }

    advertisingSetCallbacks[callback] = advertisingSetCallback

    bleAdvertiser.startAdvertisingSet(
      parameters,
      advertiseData,
      scanResponse,
      periodicParameters,
      periodicData,
      advertisingSetCallback,
    )
  }

  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
  override fun stopAdvertisingSet(callback: PlatformAdvertisingSetCallback) {
    val advertisingSetCallback = advertisingSetCallbacks.remove(callback) ?: return
    bleAdvertiser.stopAdvertisingSet(advertisingSetCallback)
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(
    allOf = [Manifest.permission.BLUETOOTH_CONNECT, Manifest.permission.BLUETOOTH_ADVERTISE]
  )
  override fun startL2capServer(): PlatformBluetoothServerSocket? {
    return AndroidBluetoothServerSocket(bleManager.adapter.listenUsingInsecureL2capChannel())
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(Manifest.permission.BLUETOOTH_CONNECT)
  override fun createInsecureL2capChannel(bleAddress: String, psm: Int): PlatformBluetoothSocket? {
    return AndroidBluetoothSocket(
      bleManager.adapter.getRemoteDevice(bleAddress).createInsecureL2capChannel(psm)
    )
  }

  @Suppress("DEPRECATION")
  override fun connectGatt(
    bleAddress: String,
    callback: PlatformGattCallback,
  ): PlatformGattClient? {
    val device = bleManager.adapter.getRemoteDevice(bleAddress)
    val wrappedCallback = AndroidGattCallbackWrapper(callback)
    val bluetoothGatt = device.connectGatt(this.context, false, wrappedCallback)
    return bluetoothGatt?.let { AndroidGattClient(it) }
  }

  override fun openGattServer(callback: PlatformGattServerCallback): PlatformGattServer? {
    val wrappedCallback = AndroidGattServerCallbackWrapper(callback)
    val bluetoothGattServer = bleManager.openGattServer(this.context, wrappedCallback)
    return bluetoothGattServer?.let { AndroidGattServer(it) }
  }
}
