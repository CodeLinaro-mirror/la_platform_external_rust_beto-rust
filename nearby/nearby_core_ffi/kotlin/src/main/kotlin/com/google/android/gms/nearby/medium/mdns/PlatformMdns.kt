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
 *
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.medium.mdns

import android.net.nsd.NsdServiceInfo

/** Platform-specific interface for mDNS (Multicast DNS) operations. */
interface PlatformMdns {
  /** Registers a service for discovery on the network. */
  fun registerService(
    serviceInfo: NsdServiceInfo,
    protocolType: Int,
    listener: PlatformRegistrationListener,
  )

  /** Unregisters a service. */
  fun unregisterService(listener: PlatformRegistrationListener)

  /** Initiates service discovery. */
  fun discoverServices(serviceType: String, protocolType: Int, listener: PlatformDiscoveryListener)

  /** Stops an ongoing service discovery. */
  fun stopServiceDiscovery(listener: PlatformDiscoveryListener)

  /** Resolves a service. */
  fun resolveService(serviceInfo: NsdServiceInfo, listener: PlatformResolveListener)

  /** Registers a callback for service info updates (supported on API 35+). */
  fun registerServiceInfoCallback(
    serviceInfo: NsdServiceInfo,
    callback: PlatformServiceInfoCallback,
  )

  /** Unregisters a service info callback (supported on API 35+). */
  fun unregisterServiceInfoCallback(callback: PlatformServiceInfoCallback)
}
