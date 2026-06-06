/*
 * Copyright 2025 Google LLC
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

package com.google.android.gms.nearby.medium.ipnetwork

import android.net.LinkProperties
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import java.io.FileDescriptor

/**
 * Interface for Android Network APIs. It may require to add more interface methods depends on
 * requirements.
 */
interface PlatformNetwork {
  /** Binds the specified `FileDescriptor` to this `Network`. */
  fun bindSocket(fd: FileDescriptor)

  /** Returns the network handle. */
  fun getNetworkHandle(): Long
}

/** Interface for receiving network events from [PlatformNetworkManager]. */
interface PlatformNetworkCallback {
  /** Called when a network is available and ready for use. */
  fun onAvailable(network: PlatformNetwork)

  /** Called when a network has been reserved. */
  fun onReserved(capabilities: NetworkCapabilities)

  /** Called when a network is no longer available. */
  fun onLost(network: PlatformNetwork)

  /** Called when a network request cannot be satisfied. */
  fun onUnavailable()
}

/** Interface for Android ConnectivityManager and Network APIs that require permissions. */
interface PlatformNetworkManager {
  fun requestNetwork(request: NetworkRequest, callback: PlatformNetworkCallback)

  fun reserveNetwork(request: NetworkRequest, callback: PlatformNetworkCallback)

  fun unregisterNetworkCallback(callback: PlatformNetworkCallback)

  fun getLinkProperties(network: PlatformNetwork): LinkProperties?

  fun bindSocket(network: PlatformNetwork, fd: FileDescriptor)
}
