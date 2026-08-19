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
import android.net.ConnectivityManager.NetworkCallback
import android.net.wifi.WifiManager
import android.net.wifi.aware.WifiAwareManager
import android.os.Build
import android.os.RemoteException
import android.os.UserManager
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiUtilityErrorFfi
import java.util.concurrent.CopyOnWriteArraySet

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

  @Volatile private var currentSsid: String? = null
  @Volatile private var currentFrequency: UInt? = null
  @Volatile private var currentLocalAddress: String? = null
  private val observers = CopyOnWriteArraySet<WifiInfoObserver>()
  private var networkCallback: android.net.ConnectivityManager.NetworkCallback? = null

  private fun getLocalIpAddress(network: android.net.Network?): String? {
    if (network == null) return null
    val connectivityManager =
      context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
        as? android.net.ConnectivityManager
    val linkProperties = connectivityManager?.getLinkProperties(network) ?: return null
    for (linkAddress in linkProperties.linkAddresses) {
      val inetAddress = linkAddress.address
      if (!inetAddress.isLoopbackAddress && !inetAddress.isMulticastAddress) {
        val hostAddress = inetAddress.hostAddress
        return hostAddress?.split("%")?.get(0)
      }
    }
    return null
  }

  private fun getLegacyLocalIpAddress(): String? {
    val wifiManager = wifiManager ?: return null
    @Suppress("DEPRECATION") val ipInt = wifiManager.connectionInfo.ipAddress
    if (ipInt == 0) return null
    return String.format(
      java.util.Locale.US,
      "%d.%d.%d.%d",
      ipInt and 0xff,
      ipInt shr 8 and 0xff,
      ipInt shr 16 and 0xff,
      ipInt shr 24 and 0xff,
    )
  }

  @Synchronized
  private fun startListeningToWifiInfraChanges() {
    if (networkCallback != null) return

    val connectivityManager =
      context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
        as? android.net.ConnectivityManager
    if (connectivityManager != null) {
      val request =
        android.net.NetworkRequest.Builder()
          .addTransportType(android.net.NetworkCapabilities.TRANSPORT_WIFI)
          .build()
      try {
        val callback =
          object : android.net.ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(
              network: android.net.Network,
              networkCapabilities: android.net.NetworkCapabilities,
            ) {
              val wifiInfo =
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                  networkCapabilities.transportInfo as? android.net.wifi.WifiInfo
                } else {
                  null
                }
              if (wifiInfo != null) {
                val rawSsid = wifiInfo.ssid
                val ssid =
                  if (rawSsid == android.net.wifi.WifiManager.UNKNOWN_SSID) {
                    null
                  } else {
                    rawSsid?.removeSurrounding("\"")
                  }
                val freq = wifiInfo.frequency
                val frequency = if (freq <= 0) null else freq.toUInt()
                val localAddress = getLocalIpAddress(network) ?: getLegacyLocalIpAddress()

                // WifiInfo may be updated even if the connected AP is not changed. We only
                // notify the observers when ssid, frequency or localAddress is changed.
                if (
                  currentSsid != ssid ||
                    currentFrequency != frequency ||
                    currentLocalAddress != localAddress
                ) {
                  currentSsid = ssid
                  currentFrequency = frequency
                  currentLocalAddress = localAddress
                  observers.forEach { it.onWifiInfoChanged(ssid, frequency, localAddress) }
                }
              }
            }

            override fun onLost(network: android.net.Network) {
              currentSsid = null
              currentFrequency = null
              currentLocalAddress = null
              observers.forEach { it.onWifiInfoChanged(null, null, null) }
            }
          }

        connectivityManager.registerNetworkCallback(request, callback)
        this.networkCallback = callback
      } catch (e: Exception) {
        Log.e(TAG, "Failed to register network callback", e)
      }
    }
  }

  @Synchronized
  private fun stopListeningToWifiInfraChanges() {
    networkCallback?.let { callback ->
      val connectivityManager =
        context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
          as? android.net.ConnectivityManager
      try {
        connectivityManager?.unregisterNetworkCallback(callback)
      } catch (e: Exception) {
        Log.e(TAG, "Failed to unregister network callback", e)
      }
      networkCallback = null
    }
  }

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
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return false
    if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI_AWARE)) return false
    val wifiAwareManager = wifiAwareManager ?: return false
    if (!wifiAwareManager.isAvailable) return false
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      val characteristics = wifiAwareManager.characteristics
      return characteristics != null && characteristics.isAwarePairingSupported()
    }
    return false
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
    currentFrequency?.let {
      return it
    }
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

  override fun getConnectedApSsid(): String? {
    return currentSsid
  }

  override fun subscribeWifiInfraInfo(callback: WifiInfoObserver) {
    observers.add(callback)
    startListeningToWifiInfraChanges()
    callback.onWifiInfoChanged(currentSsid, currentFrequency, currentLocalAddress)
  }

  override fun unsubscribeWifiInfraInfo(callback: WifiInfoObserver) {
    observers.remove(callback)
    if (observers.isEmpty()) {
      stopListeningToWifiInfraChanges()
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
