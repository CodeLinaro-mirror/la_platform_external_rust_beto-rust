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

/**
 * Information about an existing Wi-Fi Direct group that should be joined using `connectToGroup`.
 */
data class PlatformWifiDirectGroupJoinRequest(
  /** The SSID of the group. */
  val ssid: String,

  /** The passphrase of the group. */
  val passphrase: String,

  /** The frequency in MHz the group is operating on. */
  val frequencyMhz: UShort,
)
