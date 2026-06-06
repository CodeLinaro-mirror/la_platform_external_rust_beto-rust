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

import android.os.ParcelUuid

/** Represents a single BLE scan result, containing information about a discovered device. */
data class PlatformScanResult(
  /** The Bluetooth address of the discovered BLE device. */
  val bleAddress: String,

  /** The service data of the discovered device, if available. */
  val serviceData: Map<ParcelUuid, ByteArray>,

  /** The device name of the discovered device, if available. */
  val deviceName: String?,

  /** Service UUIDs of the discovered device. */
  val serviceUuids: List<ParcelUuid>,

  /**
   * The transmission power level of the device in dBm, if available. This can be used to estimate
   * the distance to the device.
   */
  val txPowerLevel: Short,

  /**
   * The received signal strength indicator (RSSI) in dBm. This is a measure of the signal strength
   * at the receiver.
   */
  val rssi: Short,
)
