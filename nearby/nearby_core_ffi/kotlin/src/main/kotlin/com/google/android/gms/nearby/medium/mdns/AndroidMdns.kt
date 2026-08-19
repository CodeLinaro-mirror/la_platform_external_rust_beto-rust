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

package com.google.android.gms.nearby.medium.mdns

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import androidx.annotation.RequiresApi
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

/** Android implementation of the [PlatformMdns] interface using [NsdManager]. */
class AndroidMdns(context: Context) : PlatformMdns {
  private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as NsdManager

  private val registrationListeners =
    ConcurrentHashMap<PlatformRegistrationListener, NsdManager.RegistrationListener>()
  private val discoveryListeners =
    ConcurrentHashMap<PlatformDiscoveryListener, NsdManager.DiscoveryListener>()
  private val resolveListeners =
    ConcurrentHashMap<PlatformResolveListener, NsdManager.ResolveListener>()
  private val infoCallbacks =
    ConcurrentHashMap<PlatformServiceInfoCallback, NsdManager.ServiceInfoCallback>()

  override fun registerService(
    serviceInfo: NsdServiceInfo,
    protocolType: Int,
    listener: PlatformRegistrationListener,
  ) {
    val nsdListener =
      object : NsdManager.RegistrationListener {
        override fun onServiceRegistered(serviceInfo: NsdServiceInfo) {
          listener.onServiceRegistered(serviceInfo)
        }

        override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
          registrationListeners.remove(listener)
          listener.onRegistrationFailed(serviceInfo, errorCode)
        }

        override fun onServiceUnregistered(serviceInfo: NsdServiceInfo) {
          listener.onServiceUnregistered(serviceInfo)
        }

        override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
          listener.onUnregistrationFailed(serviceInfo, errorCode)
        }
      }
    registrationListeners[listener] = nsdListener
    try {
      nsdManager.registerService(serviceInfo, protocolType, nsdListener)
    } catch (e: Exception) {
      registrationListeners.remove(listener)
      throw e
    }
  }

  override fun unregisterService(listener: PlatformRegistrationListener) {
    val nsdListener = registrationListeners.remove(listener) ?: return
    nsdManager.unregisterService(nsdListener)
  }

  override fun discoverServices(
    serviceType: String,
    protocolType: Int,
    listener: PlatformDiscoveryListener,
  ) {
    val nsdListener =
      object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(serviceType: String) {
          listener.onDiscoveryStarted(serviceType)
        }

        override fun onDiscoveryStopped(serviceType: String) {
          listener.onDiscoveryStopped(serviceType)
        }

        override fun onServiceFound(serviceInfo: NsdServiceInfo) {
          listener.onServiceFound(serviceInfo)
        }

        override fun onServiceLost(serviceInfo: NsdServiceInfo) {
          listener.onServiceLost(serviceInfo)
        }

        override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
          discoveryListeners.remove(listener)
          listener.onStartDiscoveryFailed(serviceType, errorCode)
        }

        override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
          listener.onStopDiscoveryFailed(serviceType, errorCode)
        }
      }
    discoveryListeners[listener] = nsdListener
    try {
      nsdManager.discoverServices(serviceType, protocolType, nsdListener)
    } catch (e: Exception) {
      discoveryListeners.remove(listener)
      throw e
    }
  }

  override fun stopServiceDiscovery(listener: PlatformDiscoveryListener) {
    val nsdListener = discoveryListeners.remove(listener) ?: return
    nsdManager.stopServiceDiscovery(nsdListener)
  }

  @Suppress("DEPRECATION") // NsdManager.resolveService is still in use.
  override fun resolveService(serviceInfo: NsdServiceInfo, listener: PlatformResolveListener) {
    val nsdListener =
      object : NsdManager.ResolveListener {
        override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
          resolveListeners.remove(listener)
          listener.onServiceResolved(serviceInfo)
        }

        override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
          resolveListeners.remove(listener)
          listener.onResolveFailed(serviceInfo, errorCode)
        }
      }
    resolveListeners[listener] = nsdListener
    try {
      nsdManager.resolveService(serviceInfo, nsdListener)
    } catch (e: Exception) {
      resolveListeners.remove(listener)
      throw e
    }
  }

  @RequiresApi(Build.VERSION_CODES.VANILLA_ICE_CREAM)
  override fun registerServiceInfoCallback(
    serviceInfo: NsdServiceInfo,
    callback: PlatformServiceInfoCallback,
  ) {
    val nsdCallback =
      object : NsdManager.ServiceInfoCallback {
        override fun onServiceUpdated(serviceInfo: NsdServiceInfo) {
          callback.onServiceUpdated(serviceInfo)
        }

        override fun onServiceLost() {
          callback.onServiceLost()
        }

        override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
          infoCallbacks.remove(callback)
          callback.onServiceInfoCallbackRegistrationFailed(errorCode)
        }

        override fun onServiceInfoCallbackUnregistered() {
          infoCallbacks.remove(callback)
          callback.onServiceInfoCallbackUnregistered()
        }
      }
    infoCallbacks[callback] = nsdCallback
    try {
      nsdManager.registerServiceInfoCallback(serviceInfo, backgroundExecutor, nsdCallback)
    } catch (e: Exception) {
      infoCallbacks.remove(callback)
      throw e
    }
  }

  @RequiresApi(Build.VERSION_CODES.VANILLA_ICE_CREAM)
  override fun unregisterServiceInfoCallback(callback: PlatformServiceInfoCallback) {
    val nsdCallback = infoCallbacks.remove(callback) ?: return
    nsdManager.unregisterServiceInfoCallback(nsdCallback)
  }

  companion object {
    private val backgroundExecutor = Executors.newSingleThreadExecutor()
  }
}
