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

import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertisingSetParameters
import android.bluetooth.le.PeriodicAdvertisingParameters
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanSettings

/**
 * Platform-specific interface for Low Energy (BLE) operations.
 *
 * This interface defines the core operations for BLE scanning and advertising, as well as L2CAP
 * connection management, intended to be implemented by platform-specific providers (e.g., Android).
 */
interface PlatformBle {
  /**
   * Starts a BLE scan.
   *
   * @param filters the list of [ScanFilter]s to apply.
   * @param settings the [ScanSettings] for the scan.
   * @param callback the [PlatformScanCallback] to receive results.
   */
  fun startScan(filters: List<ScanFilter>, settings: ScanSettings, callback: PlatformScanCallback)

  /**
   * Stops a BLE scan.
   *
   * @param callback the [PlatformScanCallback] that was used to start the scan.
   */
  fun stopScan(callback: PlatformScanCallback)

  /**
   * Starts a BLE advertising set.
   *
   * @param parameters the [AdvertisingSetParameters] for the advertising set.
   * @param advertiseData the [AdvertiseData] to be advertised.
   * @param scanResponse the optional [AdvertiseData] for the scan response.
   * @param periodicParameters the optional [PeriodicAdvertisingParameters].
   * @param periodicData the optional [AdvertiseData] for periodic advertising.
   * @param callback the [PlatformAdvertisingSetCallback] to receive advertising set status.
   */
  fun startAdvertisingSet(
    parameters: AdvertisingSetParameters,
    advertiseData: AdvertiseData,
    scanResponse: AdvertiseData?,
    periodicParameters: PeriodicAdvertisingParameters?,
    periodicData: AdvertiseData?,
    callback: PlatformAdvertisingSetCallback,
  )

  /**
   * Stops a BLE advertising set.
   *
   * @param callback the [PlatformAdvertisingSetCallback] that was used to start the advertising
   *   set.
   */
  fun stopAdvertisingSet(callback: PlatformAdvertisingSetCallback)

  /**
   * Starts an L2CAP server to listen for incoming connections.
   *
   * @return a [PlatformBluetoothServerSocket] if the server was started successfully, or `null`
   *   otherwise.
   */
  fun startL2capServer(): PlatformBluetoothServerSocket?

  /**
   * Creates an insecure L2CAP channel to a remote device.
   *
   * @param bleAddress the BLE address of the remote device.
   * @param psm the PSM (Protocol/Service Multiplexor) value.
   * @return a [PlatformBluetoothSocket] if the channel was created successfully, or `null`
   *   otherwise.
   */
  fun createInsecureL2capChannel(bleAddress: String, psm: Int): PlatformBluetoothSocket?

  /**
   * Connects to a GATT server on a remote device.
   *
   * @param bleAddress the BLE address of the remote device.
   * @param callback the [PlatformGattCallback] to receive GATT events.
   * @return a [PlatformGattClient] if the connection was initiated successfully, or `null`
   *   otherwise.
   */
  fun connectGatt(bleAddress: String, callback: PlatformGattCallback): PlatformGattClient?

  /**
   * Opens a GATT server.
   *
   * @param callback the [PlatformGattServerCallback] to receive server events.
   * @return a [PlatformGattServer] if opened successfully, or `null` otherwise.
   */
  fun openGattServer(callback: PlatformGattServerCallback): PlatformGattServer?
}
