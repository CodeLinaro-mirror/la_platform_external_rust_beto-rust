/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 */

package com.google.android.gms.nearby.medium.ble

/** Specifies whether the data comes from the service data or device name. */
enum class PlatformScanDataType {
  SERVICE_DATA,
  DEVICE_NAME,
}

/** Platform-specific BLE scan result. */
data class PlatformScanResult(
  /** The Bluetooth address of the discovered BLE device. */
  val bleAddress: String,
  /** The advertised data (service data or device name). */
  val data: ByteArray,
  /** Specifies whether the data comes from the service data or device name. */
  val dataType: PlatformScanDataType,
  /** The transmission power level of the device in dBm. */
  val txPowerLevel: Int,
  /** The received signal strength indicator (RSSI) in dBm. */
  val rssi: Int,
) {
  override fun equals(other: Any?): Boolean {
    if (this === other) return true
    if (javaClass != other?.javaClass) return false

    other as PlatformScanResult

    if (bleAddress != other.bleAddress) return false
    if (!data.contentEquals(other.data)) return false
    if (dataType != other.dataType) return false
    if (txPowerLevel != other.txPowerLevel) return false
    if (rssi != other.rssi) return false

    return true
  }

  override fun hashCode(): Int {
    var result = bleAddress.hashCode()
    result = 31 * result + data.contentHashCode()
    result = 31 * result + dataType.hashCode()
    result = 31 * result + txPowerLevel
    result = 31 * result + rssi
    return result
  }
}
