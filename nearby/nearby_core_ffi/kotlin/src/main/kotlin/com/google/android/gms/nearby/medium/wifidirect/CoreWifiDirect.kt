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

package com.google.android.gms.nearby.medium.wifidirect

import android.content.Context
import android.util.Log
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectClientNetworkInfoFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectErrorFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectGroupConfigFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectGroupCreateResultFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectGroupJoinRequestFfi
import kotlinx.coroutines.CoroutineScope

/**
 * Implementation of the [WifiDirectFfi] interface that delegates to a platform-specific
 * [PlatformWifiDirect] implementation.
 */
class CoreWifiDirect(private val platformWifiDirect: PlatformWifiDirect) : WifiDirectFfi {
  constructor(
    context: Context,
    coroutineScope: CoroutineScope,
  ) : this(AndroidPlatformWifiDirect(context, coroutineScope))

  override suspend fun createGroup(
    config: WifiDirectGroupConfigFfi
  ): WifiDirectGroupCreateResultFfi {
    Log.i(TAG, "Request to create group ${config.ssid} on frequency ${config.channel}")
    if (config.ssid.isBlank() || config.passphrase.isBlank()) {
      Log.e(TAG, "SSID and passphrase cannot be empty")
      throw WifiDirectErrorFfi.InvalidArgument()
    }
    return platformWifiDirect.createGroup(config.toPlatformConfig()).toFfiGroup()
  }

  override suspend fun connectToGroup(
    groupOwner: WifiDirectGroupJoinRequestFfi
  ): WifiDirectClientNetworkInfoFfi {
    Log.i(TAG, "Request to join group ${groupOwner.ssid} on frequency ${groupOwner.frequencyMhz}")
    if (groupOwner.ssid.isBlank() || groupOwner.passphrase.isBlank()) {
      Log.e(TAG, "SSID and passphrase cannot be empty")
      throw WifiDirectErrorFfi.InvalidArgument()
    }
    return platformWifiDirect.connectToGroup(groupOwner.toPlatformGroup()).toFfiNetworkInfo()
  }

  override suspend fun removeGroup(groupToken: UInt) {
    Log.i(TAG, "Request to remove an existing group")
    platformWifiDirect.removeGroup(groupToken)
  }

  private fun WifiDirectGroupConfigFfi.toPlatformConfig() =
    PlatformWifiDirectGroupConfig(ssid = ssid, passphrase = passphrase, channel = channel)

  private fun PlatformWifiDirectGroupCreateResult.toFfiGroup() =
    WifiDirectGroupCreateResultFfi(
      ssid = ssid,
      passphrase = passphrase,
      frequencyMhz = frequencyMhz,
      ownerIpAddr = ownerIpAddr,
      groupToken = groupToken,
    )

  private fun WifiDirectGroupJoinRequestFfi.toPlatformGroup() =
    PlatformWifiDirectGroupJoinRequest(
      ssid = ssid,
      passphrase = passphrase,
      frequencyMhz = frequencyMhz,
    )

  private fun PlatformWifiDirectClientNetworkInfo.toFfiNetworkInfo() =
    WifiDirectClientNetworkInfoFfi(
      interfaceName = interfaceName,
      interfaceIpAddr = interfaceIpAddr,
      groupToken = groupToken,
    )

  companion object {
    internal const val TAG = "MEDIUM_WIFI_DIRECT"
  }
}
