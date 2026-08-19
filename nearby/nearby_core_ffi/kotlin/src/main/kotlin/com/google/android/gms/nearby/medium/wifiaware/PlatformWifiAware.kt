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

data class WifiAwarePairingConfig(
  val isPairingEnabled: Boolean,
  val isPairingMatchFilterSupported: Boolean,
  val peerDeviceAlias: String?,
)

data class WifiAwarePublishConfig(
  val serviceName: String,
  val serviceInfo: ByteArray,
  val port: Int? = null,
  val password: String? = null,
  val pairingConfig: WifiAwarePairingConfig? = null,
)

data class WifiAwareSubscribeConfig(
  val serviceName: String,
  val serviceInfo: ByteArray? = null,
  val password: String? = null,
)

data class WifiAwareConnectionConfig(
  val password: String?,
  val port: Int,
  val pairingConfig: WifiAwarePairingConfig? = null,
)

data class WifiAwarePeer(
  val serviceInfo: ByteArray,
  val port: Int,
  val discoverySessionId: Long,
  val peerHandleId: Long,
  val sessionIdBytes: ByteArray,
)

data class WifiAwareNetworkInfo(
  val localIpAddress: String,
  val peerIpAddress: String,
  val interfaceName: String,
  val interfaceIndex: Int,
  val port: Int,
)

/** Platform-specific interface for Wi-Fi Aware (NAN) operations. */
interface PlatformWifiAware {
  /** Starts publishing a service for discovery. */
  suspend fun startPublishing(config: WifiAwarePublishConfig)

  /** Stops publishing the service. */
  suspend fun stopPublishing(serviceName: String)

  /** Continuously emits incoming connection requests from peers (yields peerHandleId). */
  fun incomingConnections(): kotlinx.coroutines.flow.Flow<Long>

  /** Establishes the NAN Data Path (NDP) with a specific peer. */
  suspend fun establishNanDataPath(peerHandleId: Long): WifiAwareNetworkInfo

  /** Starts subscribing to a service and continuously emits discovered peers over time. */
  fun discoverPeers(config: WifiAwareSubscribeConfig): kotlinx.coroutines.flow.Flow<WifiAwarePeer>

  /** Stops subscribing to the service. */
  suspend fun stopSubscribing(serviceName: String)

  /** Initiates a NAN Data Path connection to a discovered peer. */
  suspend fun initiateConnection(
    peer: WifiAwarePeer,
    config: WifiAwareConnectionConfig,
  ): WifiAwareNetworkInfo

  /** Disconnects a specific active connection without affecting others. */
  suspend fun disconnectPeer(peerHandleId: Long)

  /** Shuts down the Wi-Fi Aware medium and cleans up all sessions. */
  suspend fun shutdown()
}
