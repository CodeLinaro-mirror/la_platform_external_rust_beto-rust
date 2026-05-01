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

/** Callback interface for mDNS service registration events. */
interface PlatformRegistrationListener {
  fun onServiceRegistered(serviceInfo: NsdServiceInfo)

  fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int)

  fun onServiceUnregistered(serviceInfo: NsdServiceInfo)

  fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int)
}

/** Callback interface for mDNS service discovery events. */
interface PlatformDiscoveryListener {
  fun onDiscoveryStarted(serviceType: String)

  fun onDiscoveryStopped(serviceType: String)

  fun onServiceFound(serviceInfo: NsdServiceInfo)

  fun onServiceLost(serviceInfo: NsdServiceInfo)

  fun onStartDiscoveryFailed(serviceType: String, errorCode: Int)

  fun onStopDiscoveryFailed(serviceType: String, errorCode: Int)
}

/** Callback interface for mDNS service resolution events. */
interface PlatformResolveListener {
  fun onServiceResolved(serviceInfo: NsdServiceInfo)

  fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int)
}

/** Callback interface for mDNS service info updates (API 35+). */
interface PlatformServiceInfoCallback {
  fun onServiceUpdated(serviceInfo: NsdServiceInfo)

  fun onServiceLost()

  fun onServiceInfoCallbackRegistrationFailed(errorCode: Int)

  fun onServiceInfoCallbackUnregistered()
}
