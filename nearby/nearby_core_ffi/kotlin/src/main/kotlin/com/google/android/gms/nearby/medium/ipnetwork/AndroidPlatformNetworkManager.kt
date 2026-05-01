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

import android.Manifest
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import java.io.FileDescriptor
import java.util.concurrent.ConcurrentHashMap

/** Implementation of [PlatformNetworkManager] using Android system services. */
internal class AndroidPlatformNetworkManager(private val connectivityManager: ConnectivityManager) :
  PlatformNetworkManager {
  private val handler = Handler(Looper.getMainLooper())
  private val callbacks =
    ConcurrentHashMap<PlatformNetworkCallback, ConnectivityManager.NetworkCallback>()

  private fun wrapCallback(callback: PlatformNetworkCallback): ConnectivityManager.NetworkCallback {
    return object : ConnectivityManager.NetworkCallback() {
      override fun onAvailable(network: Network) {
        callback.onAvailable(AndroidPlatformNetwork(network))
      }

      override fun onReserved(capabilities: NetworkCapabilities) {
        callback.onReserved(capabilities)
      }

      override fun onLost(network: Network) {
        callback.onLost(AndroidPlatformNetwork(network))
      }

      override fun onUnavailable() {
        callback.onUnavailable()
      }
    }
  }

  @RequiresApi(Build.VERSION_CODES.O)
  override fun requestNetwork(request: NetworkRequest, callback: PlatformNetworkCallback) {
    val wrappedCallback = wrapCallback(callback)
    callbacks[callback] = wrappedCallback
    connectivityManager.requestNetwork(request, wrappedCallback, handler)
  }

  @SuppressWarnings("NewApi")
  override fun reserveNetwork(request: NetworkRequest, callback: PlatformNetworkCallback) {
    val wrappedCallback = wrapCallback(callback)
    callbacks[callback] = wrappedCallback
    connectivityManager.reserveNetwork(request, handler, wrappedCallback)
  }

  override fun unregisterNetworkCallback(callback: PlatformNetworkCallback) {
    val wrappedCallback = callbacks.remove(callback)
    if (wrappedCallback != null) {
      connectivityManager.unregisterNetworkCallback(wrappedCallback)
    }
  }

  @RequiresApi(Build.VERSION_CODES.LOLLIPOP)
  @RequiresPermission(Manifest.permission.ACCESS_NETWORK_STATE)
  override fun getLinkProperties(network: PlatformNetwork): LinkProperties? {
    if (network is AndroidPlatformNetwork) {
      return connectivityManager.getLinkProperties(network.getNetwork())
    }

    return null
  }

  override fun bindSocket(network: PlatformNetwork, fd: FileDescriptor) {
    network.bindSocket(fd)
  }
}
