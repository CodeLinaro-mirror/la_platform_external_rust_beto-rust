/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * you may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.medium.wifiutilities

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.net.wifi.WifiManager
import android.net.wifi.aware.WifiAwareManager
import android.os.Build
import android.os.RemoteException
import android.os.UserManager
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiUtilityErrorFfi

/** Android implementation of [PlatformWifi] using system services. */
class AndroidPlatformWifi(private val context: Context) : PlatformWifi {
  private val wifiManager: WifiManager? =
    context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
  private val wifiAwareManager: WifiAwareManager? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      context.applicationContext.getSystemService(Context.WIFI_AWARE_SERVICE) as? WifiAwareManager
    } else {
      null
    }
  private val userManager: UserManager? =
    context.applicationContext.getSystemService(Context.USER_SERVICE) as? UserManager

  override fun isWifiEnabled(): Boolean {
    val wifiManager = wifiManager ?: return false
    return wifiManager.isWifiEnabled
  }

  override fun isP2pSupported(): Boolean {
    val wifiManager = wifiManager ?: return false
    if (!wifiManager.isP2pSupported) return false

    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      val userManager = userManager ?: return true
      if (userManager.userRestrictions.getBoolean(UserManager.DISALLOW_WIFI_DIRECT, false)) {
        return false
      }
    }
    return true
  }

  @RequiresApi(Build.VERSION_CODES.O)
  @RequiresPermission(Manifest.permission.ACCESS_WIFI_STATE)
  override fun isAwareSupported(): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
    if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI_AWARE)) return false
    val wifiAwareManager = wifiAwareManager ?: return false
    return wifiAwareManager.isAvailable
  }

  @SuppressLint("NewApi")
  @RequiresPermission(Manifest.permission.NEARBY_WIFI_DEVICES)
  override fun getUsableChannels(wifiManagerOpMode: Int): List<UInt> {
    val wifiManager = wifiManager ?: throw WifiUtilityErrorFfi.NotAvailable()
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
      throw WifiUtilityErrorFfi.NotAvailable()
    }

    return try {
      wifiManager.getUsableChannels(0 /* WIFI_BAND_UNSPECIFIED */, wifiManagerOpMode).map {
        it.frequencyMhz.toUInt()
      }
    } catch (e: RemoteException) {
      Log.e(TAG, "getUsableChannels encountered remote exception", e)
      throw WifiUtilityErrorFfi.NotAvailable()
    } catch (e: Exception) {
      Log.e(TAG, "getUsableChannels encountered an unexpected error", e)
      throw WifiUtilityErrorFfi.NotAvailable()
    }
  }

  override fun getConnectedApFrequency(): UInt? {
    val wifiManager = wifiManager ?: throw WifiUtilityErrorFfi.NotAvailable()
    return try {
      @Suppress("DEPRECATION") val wifiInfo = wifiManager.connectionInfo
      val frequency = wifiInfo.frequency
      if (frequency <= 0) null else frequency.toUInt()
    } catch (e: RemoteException) {
      Log.e(TAG, "getConnectedApFrequency encountered remote exception", e)
      throw WifiUtilityErrorFfi.NotAvailable()
    } catch (e: Exception) {
      Log.e(TAG, "getConnectedApFrequency encountered an unexpected error", e)
      throw WifiUtilityErrorFfi.NotAvailable()
    }
  }

  @RequiresPermission(
    allOf = [Manifest.permission.ACCESS_WIFI_STATE, Manifest.permission.ACCESS_FINE_LOCATION]
  )
  override fun getScanFrequencies(): Map<UInt, UInt> {
    if (wifiManager == null) {
      Log.i(TAG, "WifiManager is not available")
      throw WifiUtilityErrorFfi.NotAvailable()
    }

    val scanResults =
      try {
        wifiManager.getScanResults()
      } catch (e: RemoteException) {
        Log.e(TAG, "getScanFrequencies encountered remote exception", e)
        throw WifiUtilityErrorFfi.NotAvailable()
      }

    // Map each frequency to the number of times it appears in the scan results
    val freqCounts = mutableMapOf<UInt, UInt>()
    for (result in scanResults) {
      val frequency = result.frequency.toUInt()
      val currentCount = freqCounts.getOrPut(frequency) { 0u }
      freqCounts[frequency] = currentCount + 1u
    }
    return freqCounts
  }

  companion object {
    private const val TAG = "AndroidPlatformWifi"
  }
}
