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

/** Network information retrieved on the client side. */
data class PlatformWifiDirectClientNetworkInfo(
  /** Interface on which the P2P group is operating. */
  val interfaceName: String,

  /** IPv6 address of the P2P network interface. */
  val interfaceIpAddr: String,

  /** The scope ID of the interface. */
  val scopeId: UShort,

  /** Token identifying the group that was joined. */
  val groupToken: UInt,
)
