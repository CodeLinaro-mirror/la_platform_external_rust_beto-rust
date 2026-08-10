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

/** Callback interface for BLE advertising set operations. */
interface PlatformAdvertisingSetCallback {
  /**
   * Called when an advertising set has started.
   *
   * @param advertisingSet the [PlatformAdvertisingSet] that was started.
   * @param txPower the transmission power used.
   * @param status the status of the operation.
   */
  fun onAdvertisingSetStarted(advertisingSet: PlatformAdvertisingSet?, txPower: Int, status: Int)

  /**
   * Called when an advertising set has stopped.
   *
   * @param advertisingSet the [PlatformAdvertisingSet] that was stopped.
   */
  fun onAdvertisingSetStopped(advertisingSet: PlatformAdvertisingSet)
}
