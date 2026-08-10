/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 *
 * you may not use this file except in compliance with the License.
 *
 * you may obtain a copy of the License at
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

package com.google.android.gms.nearby.medium.wifiutilities

import android.content.Context
import android.net.wifi.WifiAvailableChannel
import android.util.Log
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiInfraInfoFfi
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiInfraInfoListenerFfi
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiOperationModeFfi
import com.google.android.gms.nearby.medium.wifiutilities.ffi.WifiUtilitiesFfi

class CoreWifiUtilities(private val platformWifi: PlatformWifi) : WifiUtilitiesFfi {
  constructor(context: Context) : this(AndroidPlatformWifi(context))

  override fun isWifiEnabled(): Boolean {
    return platformWifi.isWifiEnabled()
  }

  override suspend fun isP2pSupported(): Boolean {
    return platformWifi.isP2pSupported()
  }

  override suspend fun isAwareSupported(): Boolean {
    return platformWifi.isAwareSupported()
  }

  override fun getAvailableFrequencies(operationMode: WifiOperationModeFfi): List<UInt> {
    val wifiManagerOpMode =
      when (operationMode) {
        WifiOperationModeFfi.WIFI_DIRECT_GROUP_CLIENT ->
          WifiAvailableChannel.OP_MODE_WIFI_DIRECT_CLI
        WifiOperationModeFfi.WIFI_DIRECT_GROUP_OWNER -> WifiAvailableChannel.OP_MODE_WIFI_DIRECT_GO
        WifiOperationModeFfi.WIFI_AWARE -> WifiAvailableChannel.OP_MODE_WIFI_AWARE
      }

    return platformWifi.getUsableChannels(wifiManagerOpMode)
  }

  override fun getConnectedApFrequency(): UInt? {
    return platformWifi.getConnectedApFrequency()
  }

  override fun getConnectedApSsid(): String? {
    return platformWifi.getConnectedApSsid()
  }

  override fun subscribeWifiInfraInfo(listener: WifiInfraInfoListenerFfi) {
    Log.i(TAG, "subscribeWifiInfraInfo is called")
    platformWifi.subscribeWifiInfraInfo(
      object : WifiInfoObserver {
        override fun onWifiInfoChanged(ssid: String?, frequency: UInt?, localAddress: String?) {
          Log.i(
            TAG,
            "onWifiInfoChanged: ssid=$ssid, frequency=$frequency, localAddress=$localAddress",
          )
          val ffiInfo =
            if (ssid != null && frequency != null && localAddress != null) {
              WifiInfraInfoFfi(ssid, frequency, localAddress)
            } else {
              null
            }
          listener.onWifiInfraInfoChanged(ffiInfo)
        }
      }
    )
  }

  override fun getScanFrequencies(): Map<UInt, UInt> {
    return platformWifi.getScanFrequencies()
  }

  companion object {
    private const val TAG = "BETO_CORE_MEDIUM_WIFI"
  }
}
