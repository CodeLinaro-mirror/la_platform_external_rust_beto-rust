// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

package com.google.android.gms.nearby.medium.wifiaware

import android.content.Context
import android.util.Log
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareConfigFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareErrorFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareNetworkInfoFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwarePeerFfi

/** Core implementation of the Wi-Fi Aware FFI interface. */
class CoreWifiAware(private val platformWifiAware: PlatformWifiAware) : WifiAwareFfi {

  override suspend fun `startPublishing`(config: WifiAwareConfigFfi) {
    Log.i(TAG, "Request: startPublishing service: ${config.serviceId}")
    try {
      platformWifiAware.startPublishing(config.toDomain())
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopPublishing`() {
    Log.i(TAG, "Request: stopPublishing")
    try {
      platformWifiAware.stopPublishing()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `startAcceptingConnections`(
    config: WifiAwareConfigFfi
  ): WifiAwareNetworkInfoFfi {
    Log.i(TAG, "Request: startAcceptingConnections")
    try {
      return platformWifiAware.startAcceptingConnections(config.toDomain()).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `establishNanDataPath`(config: WifiAwareConfigFfi): WifiAwareNetworkInfoFfi {
    Log.i(TAG, "Request: establishNanDataPath")
    try {
      return platformWifiAware.establishNanDataPath(config.toDomain()).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopAcceptingConnections`() {
    Log.i(TAG, "Request: stopAcceptingConnections")
    try {
      platformWifiAware.stopAcceptingConnections()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `startSubscribing`(config: WifiAwareConfigFfi): WifiAwarePeerFfi {
    Log.i(TAG, "Request: startSubscribing service: ${config.serviceId}")
    try {
      return platformWifiAware.startSubscribing(config.toDomain()).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopSubscribing`() {
    Log.i(TAG, "Request: stopSubscribing")
    try {
      platformWifiAware.stopSubscribing()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `initiateConnection`(
    peer: WifiAwarePeerFfi,
    config: WifiAwareConfigFfi,
  ): WifiAwareNetworkInfoFfi {
    Log.i(TAG, "Request: initiateConnection")
    try {
      return platformWifiAware.initiateConnection(peer.toDomain(), config.toDomain()).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopConnection`() {
    Log.i(TAG, "Request: stopConnection")
    try {
      platformWifiAware.stopConnection()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `shutdown`() {
    Log.i(TAG, "Request: shutdown")
    try {
      platformWifiAware.shutdown()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  companion object {
    internal const val TAG = "MEDIUM_WIFI_AWARE"

    fun create(context: Context): CoreWifiAware? {
      val platform = AndroidPlatformWifiAware.create(context) ?: return null
      return CoreWifiAware(platform)
    }
  }
}

// Extension functions for mapping
fun WifiAwareConfigFfi.toDomain(): WifiAwareConfig {
  return WifiAwareConfig(
    serviceId = this.serviceId,
    serviceName = this.serviceName,
    serviceInfo = this.serviceInfo,
    password = this.password,
    port = this.port.toInt(),
  )
}

fun WifiAwarePeerFfi.toDomain(): WifiAwarePeer {
  return WifiAwarePeer(
    serviceId = this.serviceId,
    serviceInfo = this.serviceInfo,
    port = this.port.toInt(),
    discoverySessionId = this.discoverySessionId,
    peerHandleId = this.peerHandleId,
    sessionIdBytes = this.sessionIdBytes,
  )
}

fun WifiAwarePeer.toFfi(): WifiAwarePeerFfi {
  return WifiAwarePeerFfi(
    serviceId = this.serviceId,
    serviceInfo = this.serviceInfo,
    port = this.port.toUShort(),
    discoverySessionId = this.discoverySessionId,
    peerHandleId = this.peerHandleId,
    sessionIdBytes = this.sessionIdBytes,
  )
}

fun WifiAwareNetworkInfo.toFfi(): WifiAwareNetworkInfoFfi {
  return WifiAwareNetworkInfoFfi(
    localIpAddress = this.localIpAddress,
    peerIpAddress = this.peerIpAddress,
    interfaceName = this.interfaceName,
    interfaceIndex = this.interfaceIndex.toUInt(),
  )
}
