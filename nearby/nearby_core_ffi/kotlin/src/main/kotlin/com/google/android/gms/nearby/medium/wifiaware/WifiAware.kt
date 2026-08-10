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
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareConnectionConfigFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareDiscoveredPeersCallback
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareErrorFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareIncomingConnectionsCallback
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareNetworkInfoFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwarePairingConfigFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwarePeerFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwarePublishConfigFfi
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareSubscribeConfigFfi
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Core implementation of the Wi-Fi Aware FFI interface. */
class CoreWifiAware(private val platformWifiAware: PlatformWifiAware) : WifiAwareFfi {

  private val scope = CoroutineScope(Dispatchers.Default)
  private val publishJobs = ConcurrentHashMap<String, Job>()
  private val subscribeJobs = ConcurrentHashMap<String, Job>()

  override suspend fun `startPublishing`(
    config: WifiAwarePublishConfigFfi,
    callback: WifiAwareIncomingConnectionsCallback,
  ) {
    Log.i(TAG, "Request: startPublishing service: ${config.serviceName}")
    try {
      publishJobs.remove(config.serviceName)?.cancel()
      platformWifiAware.startPublishing(config.toDomain())
      val job = scope.launch {
        platformWifiAware.incomingConnections().collect { phId ->
          callback.onIncomingConnection(phId)
        }
      }
      publishJobs[config.serviceName] = job
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopPublishing`(serviceName: String) {
    Log.i(TAG, "Request: stopPublishing for $serviceName")
    try {
      publishJobs.remove(serviceName)?.cancel()
      platformWifiAware.stopPublishing(serviceName)
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `acceptConnection`(peerHandleId: Long): WifiAwareNetworkInfoFfi {
    Log.i(TAG, "Request: acceptConnection for $peerHandleId")
    try {
      return platformWifiAware.establishNanDataPath(peerHandleId).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopAcceptingConnections`() {
    Log.i(TAG, "Request: stopAcceptingConnections")
  }

  override suspend fun `startSubscribing`(
    config: WifiAwareSubscribeConfigFfi,
    callback: WifiAwareDiscoveredPeersCallback,
  ) {
    Log.i(TAG, "Request: startSubscribing service: ${config.serviceName}")
    try {
      subscribeJobs.remove(config.serviceName)?.cancel()
      val job = scope.launch {
        platformWifiAware.discoverPeers(config.toDomain()).collect { peer ->
          callback.onPeerDiscovered(peer.toFfi())
        }
      }
      subscribeJobs[config.serviceName] = job
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopSubscribing`(serviceName: String) {
    Log.i(TAG, "Request: stopSubscribing for $serviceName")
    try {
      subscribeJobs.remove(serviceName)?.cancel()
      platformWifiAware.stopSubscribing(serviceName)
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `initiateConnection`(
    peer: WifiAwarePeerFfi,
    config: WifiAwareConnectionConfigFfi,
  ): WifiAwareNetworkInfoFfi {
    Log.i(TAG, "Request: initiateConnection")
    try {
      return platformWifiAware.initiateConnection(peer.toDomain(), config.toDomain()).toFfi()
    } catch (e: Exception) {
      throw WifiAwareErrorFfi.OperationFailed()
    }
  }

  override suspend fun `stopConnection`(peerHandleId: Long) {
    Log.i(TAG, "Request: stopConnection for peerHandleId=$peerHandleId")
    try {
      platformWifiAware.disconnectPeer(peerHandleId)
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

    @RequiresApi(Build.VERSION_CODES.O)
    fun create(context: Context): CoreWifiAware? {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        val platform = AndroidPlatformWifiAware.create(context) ?: return null
        return CoreWifiAware(platform)
      }
      return null
    }
  }
}

// Extension functions for mapping
fun WifiAwarePairingConfigFfi.toDomain(): WifiAwarePairingConfig {
  return WifiAwarePairingConfig(
    isPairingEnabled = this.isPairingEnabled,
    isPairingMatchFilterSupported = this.isPairingMatchFilterSupported,
    peerDeviceAlias = this.peerDeviceAlias,
  )
}

fun WifiAwarePublishConfigFfi.toDomain(): WifiAwarePublishConfig {
  return WifiAwarePublishConfig(
    serviceName = this.serviceName,
    serviceInfo = this.serviceInfo,
    port = this.port?.toInt(),
    password = this.password,
    pairingConfig = this.pairingConfig?.toDomain(),
  )
}

fun WifiAwareSubscribeConfigFfi.toDomain(): WifiAwareSubscribeConfig {
  return WifiAwareSubscribeConfig(serviceName = this.serviceName, serviceInfo = this.serviceInfo)
}

fun WifiAwareConnectionConfigFfi.toDomain(): WifiAwareConnectionConfig {
  return WifiAwareConnectionConfig(
    password = this.password,
    port = this.port.toInt(),
    pairingConfig = this.pairingConfig?.toDomain(),
  )
}

fun WifiAwarePeerFfi.toDomain(): WifiAwarePeer {
  return WifiAwarePeer(
    serviceInfo = this.serviceInfo,
    port = this.port.toInt(),
    discoverySessionId = this.discoverySessionId,
    peerHandleId = this.peerHandleId,
    sessionIdBytes = this.sessionIdBytes,
  )
}

fun WifiAwarePeer.toFfi(): WifiAwarePeerFfi {
  return WifiAwarePeerFfi(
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
    port = this.port,
  )
}
