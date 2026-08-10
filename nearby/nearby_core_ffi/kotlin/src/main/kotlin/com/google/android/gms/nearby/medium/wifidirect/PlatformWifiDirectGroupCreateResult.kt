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

/** Information about a Wi-Fi Direct group that was created using `createGroup`. */
data class PlatformWifiDirectGroupCreateResult(
  /** The SSID of the group. */
  val ssid: String,

  /** The passphrase of the group. */
  val passphrase: String,

  /** The frequency in MHz the group is operating on. */
  val frequencyMhz: UShort,

  /** The IP address of the group owner. */
  val ownerIpAddr: String,

  /** The scope ID of the interface the group owner is operating on. */
  val scopeId: UShort,

  /** Token identifying the group that was created. */
  val groupToken: UInt,
)
