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

data class WifiAwareConfig(
  val serviceId: String,
  val serviceName: String,
  val serviceInfo: ByteArray,
  val password: String?,
  val port: Int,
)

data class WifiAwarePeer(
  val serviceId: String,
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
)

/** Platform-specific interface for Wi-Fi Aware (NAN) operations. */
interface PlatformWifiAware {
  /** Starts publishing a service for discovery. */
  suspend fun startPublishing(config: WifiAwareConfig)

  /** Stops publishing the service. */
  suspend fun stopPublishing()

  /** Prepares to accept an incoming data path connection. */
  suspend fun startAcceptingConnections(config: WifiAwareConfig): WifiAwareNetworkInfo

  /** Establishes the NAN Data Path (NDP) with a peer. */
  suspend fun establishNanDataPath(config: WifiAwareConfig): WifiAwareNetworkInfo

  /** Stops accepting data path connections. */
  suspend fun stopAcceptingConnections()

  /** Starts subscribing to a service. */
  suspend fun startSubscribing(config: WifiAwareConfig): WifiAwarePeer

  /** Stops subscribing to the service. */
  suspend fun stopSubscribing()

  /** Initiates a NAN Data Path connection to a discovered peer. */
  suspend fun initiateConnection(peer: WifiAwarePeer, config: WifiAwareConfig): WifiAwareNetworkInfo

  /** Stops the active data path connection. */
  suspend fun stopConnection()

  /** Shuts down the Wi-Fi Aware medium and cleans up all sessions. */
  suspend fun shutdown()
}
