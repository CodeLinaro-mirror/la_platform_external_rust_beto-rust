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
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope

/**
 * Implementation of the [WifiDirectFfi] interface that delegates to a platform-specific
 * [PlatformWifiDirect] implementation.
 */
class CoreWifiDirect(private val platformWifiDirect: PlatformWifiDirect) : WifiDirectFfi {
  constructor(
    context: Context,
    coroutineScope: CoroutineScope,
  ) : this(AndroidWifiDirect(context.applicationContext, coroutineScope))

  /**
   * Creates a group with the given configuration.
   *
   * @param config The configuration of the group to create.
   * @return The result of the group creation, including the SSID, passphrase, frequency, and group
   *   token.
   * @throws WifiDirectErrorFfi.InvalidArgument if the SSID or passphrase is empty.
   * @throws WifiDirectErrorFfi.NotAvailable if the platform WifiDirect is not available.
   * @throws WifiDirectErrorFfi.OperationCancelled if the operation is cancelled.
   * @throws WifiDirectErrorFfi.OperationFailed if the operation fails.
   */
  override suspend fun createGroup(
    config: WifiDirectGroupConfigFfi
  ): WifiDirectGroupCreateResultFfi {
    Log.i(TAG, "Request to create group ${config.ssid} on frequency ${config.channel}")
    if (config.ssid.isBlank() || config.passphrase.isBlank()) {
      Log.e(TAG, "SSID and passphrase cannot be empty")
      throw WifiDirectErrorFfi.InvalidArgument()
    }
    return runWifiDirectAction("Failed to create group") {
      val result = platformWifiDirect.createGroup(config.toPlatformConfig()).toFfiGroup()
      Log.i(TAG, "Group created with SSID ${result.ssid} and passphrase ${result.passphrase}")
      result
    }
  }

  /**
   * Connects to a group with the given configuration.
   *
   * @param groupOwner The configuration of the group to join.
   * @return The result of the group connection, including the interface name, IP address, and group
   *   token.
   * @throws WifiDirectErrorFfi.InvalidArgument if the SSID or passphrase is empty.
   * @throws WifiDirectErrorFfi.NotAvailable if the platform WifiDirect is not available.
   * @throws WifiDirectErrorFfi.OperationCancelled if the operation is cancelled.
   * @throws WifiDirectErrorFfi.OperationFailed if the operation fails.
   */
  override suspend fun connectToGroup(
    groupOwner: WifiDirectGroupJoinRequestFfi
  ): WifiDirectClientNetworkInfoFfi {
    Log.i(TAG, "Request to join group ${groupOwner.ssid} on frequency ${groupOwner.frequencyMhz}")
    if (groupOwner.ssid.isBlank() || groupOwner.passphrase.isBlank()) {
      Log.e(TAG, "SSID and passphrase cannot be empty")
      throw WifiDirectErrorFfi.InvalidArgument()
    }
    return runWifiDirectAction("Failed to connect to group") {
      val result =
        platformWifiDirect.connectToGroup(groupOwner.toPlatformGroup()).toFfiNetworkInfo()
      Log.i(
        TAG,
        "Connected to group ${groupOwner.ssid} on interface ${result.interfaceName} with IP address ${result.interfaceIpAddr}",
      )
      result
    }
  }

  /**
   * Removes the group with the given token.
   *
   * @param groupToken The token of the group to remove.
   * @throws WifiDirectErrorFfi.NotAvailable if the platform WifiDirect is not available.
   * @throws WifiDirectErrorFfi.OperationCancelled if the operation is cancelled.
   * @throws WifiDirectErrorFfi.OperationFailed if the operation fails.
   */
  override suspend fun removeGroup(groupToken: UInt) {
    Log.i(TAG, "Request to remove group with token $groupToken")
    val unused =
      runWifiDirectAction("Failed to remove group") {
        platformWifiDirect.removeGroup(groupToken)
        Log.i(TAG, "Group removed successfully")
      }
  }

  private inline fun <T> runWifiDirectAction(errorMessage: String, action: () -> T): T {
    try {
      return action()
    } catch (e: CancellationException) {
      throw e
    } catch (e: WifiDirectErrorFfi) {
      throw e
    } catch (e: Exception) {
      Log.e(TAG, errorMessage, e)
      throw WifiDirectErrorFfi.OperationFailed()
    }
  }

  private fun WifiDirectGroupConfigFfi.toPlatformConfig() =
    PlatformWifiDirectGroupConfig(ssid = ssid, passphrase = passphrase, channel = channel)

  private fun PlatformWifiDirectGroupCreateResult.toFfiGroup() =
    WifiDirectGroupCreateResultFfi(
      ssid = ssid,
      passphrase = passphrase,
      frequencyMhz = frequencyMhz,
      ownerIpAddr = ownerIpAddr,
      scopeId = scopeId,
      groupToken = groupToken,
      localDeviceName = null,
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
      scopeId = scopeId,
      groupToken = groupToken,
    )

  companion object {
    internal const val TAG = "MEDIUM_WIFI_DIRECT"
  }
}
