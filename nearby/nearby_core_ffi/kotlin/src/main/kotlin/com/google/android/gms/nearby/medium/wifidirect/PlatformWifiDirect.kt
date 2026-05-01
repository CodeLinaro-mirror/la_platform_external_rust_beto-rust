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

package com.google.android.gms.nearby.medium.wifidirect

/** Platform-specific interface for Wi-Fi Direct (P2P) operations. */
interface PlatformWifiDirect {
  /** Creates a new Wi-Fi Direct group with the given configuration. */
  suspend fun createGroup(
    config: PlatformWifiDirectGroupConfig
  ): PlatformWifiDirectGroupCreateResult

  /** Connects to an existing Wi-Fi Direct group owned by the provided `group_owner`. */
  suspend fun connectToGroup(
    groupOwner: PlatformWifiDirectGroupJoinRequest
  ): PlatformWifiDirectClientNetworkInfo

  /** Removes a Wi-Fi Direct group that is currently active. */
  suspend fun removeGroup(groupToken: UInt)
}
