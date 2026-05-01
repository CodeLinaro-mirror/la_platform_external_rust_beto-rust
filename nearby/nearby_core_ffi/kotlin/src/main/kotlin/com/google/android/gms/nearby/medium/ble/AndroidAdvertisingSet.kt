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
import android.bluetooth.le.AdvertisingSet
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission

/** PlatformAdvertisingSet implementation for Android. */
class AndroidAdvertisingSet(private val advertisingSet: AdvertisingSet) : PlatformAdvertisingSet {
  /**
   * Enables or disables periodic advertising.
   *
   * @param enable true to enable periodic advertising, false to disable it.
   */
  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.BLUETOOTH_ADVERTISE)
  override fun setPeriodicAdvertisingEnabled(enable: Boolean) {
    advertisingSet.setPeriodicAdvertisingEnabled(enable)
  }
}
