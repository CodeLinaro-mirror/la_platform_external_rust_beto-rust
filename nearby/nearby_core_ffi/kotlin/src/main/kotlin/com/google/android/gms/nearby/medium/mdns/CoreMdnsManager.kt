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

package com.google.android.gms.nearby.medium.mdns

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.ext.SdkExtensions
import android.util.Log
import com.google.android.gms.nearby.medium.mdns.CoreMdnsManager.Companion.TAG
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsDiscoveryErrorFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsDiscoveryEventFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsDiscoveryHandleFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsDiscoveryRequestFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsRegistrationErrorFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsRegistrationEventFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsRegistrationHandleFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsRegistrationRequestFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsResultFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsServiceInfoErrorFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsServiceInfoKeyFfi
import com.google.android.gms.nearby.medium.mdns.ffi.MdnsServiceInfoResolvingErrorFfi
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.onFailure
import kotlinx.coroutines.channels.trySendBlocking

/**
 * Android implementation of the mDNS FFI interface.
 *
 * This class uses Android's [NsdManager] to perform mDNS service registration and discovery. It is
 * designed to be called from the Rust side via the Uniffi bridge.
 */
class CoreMdnsManager(private val platformMdns: PlatformMdns) : MdnsFfi {
  constructor(context: Context) : this(AndroidMdns(context))

  private val activeRegistrations = ConcurrentHashMap<String, PlatformRegistrationListener>()

  // Active discoveries registry
  private val activeDiscoveries = ConcurrentHashMap<String, PlatformDiscoveryListener>()

  /**
   * Starts mDNS service registration for the given [request].
   *
   * @param request The details of the service to register.
   * @return A handle to manage the registration.
   */
  override fun startRegistration(request: MdnsRegistrationRequestFfi): MdnsRegistrationHandleFfi {
    Log.i(TAG, "Starting mDNS service registration")
    val serviceInfo =
      NsdServiceInfo().apply {
        serviceName = request.serviceName
        serviceType = request.serviceType
        port = request.port.toInt()
        for ((key, value) in request.attributes) {
          setAttribute(key, value)
        }
      }

    val channel = Channel<MdnsRegistrationEventFfi>(Channel.UNLIMITED)
    val registrationListener =
      object : PlatformRegistrationListener {
        override fun onServiceRegistered(serviceInfo: NsdServiceInfo) {
          Log.i(TAG, "Service registered: ${serviceInfo.serviceName}")
          activeRegistrations[serviceInfo.serviceName] = this
          channel.trySendBlocking(MdnsRegistrationEventFfi.SERVICE_REGISTERED).onFailure { e ->
            Log.e(TAG, "Failed to send Registered event", e)
          }
        }

        override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
          Log.e(TAG, "Service registration failed: ${serviceInfo.serviceName}, Error: $errorCode")
          channel.trySendBlocking(MdnsRegistrationEventFfi.REGISTRATION_FAILED).onFailure { e ->
            Log.e(TAG, "Failed to send RegisterFailed event", e)
          }
          channel.close()
        }

        override fun onServiceUnregistered(serviceInfo: NsdServiceInfo) {
          Log.i(TAG, "Service unregistered: ${serviceInfo.serviceName}")
          activeRegistrations.remove(serviceInfo.serviceName)
          channel.close()
        }

        override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
          Log.e(TAG, "Service unregistration failed: ${serviceInfo.serviceName}, Error: $errorCode")
        }
      }

    try {
      platformMdns.registerService(serviceInfo, NsdManager.PROTOCOL_DNS_SD, registrationListener)
    } catch (e: CancellationException) {
      throw e
    } catch (e: Exception) {
      Log.e(TAG, "Failed to start service registration physically", e)
      throw MdnsRegistrationErrorFfi.RegistrationFailed()
    }
    return CoreMdnsRegistrationHandle(
      request.serviceName,
      channel,
      platformMdns,
      registrationListener,
    )
  }

  /**
   * Starts mDNS service discovery for the given [request].
   *
   * @param request The discovery request, specifying the service type.
   * @return A handle to manage the discovery and receive events.
   */
  override fun startDiscovery(request: MdnsDiscoveryRequestFfi): MdnsDiscoveryHandleFfi {
    Log.i(TAG, "Starting mDNS service discovery for: ${request.serviceType}")
    val channel = Channel<MdnsDiscoveryEventFfi>(Channel.UNLIMITED)

    val foundServicesCache = ConcurrentHashMap<MdnsServiceInfoKeyFfi, NsdServiceInfo>()
    val activeApi35Callbacks =
      ConcurrentHashMap<MdnsServiceInfoKeyFfi, PlatformServiceInfoCallback>()
    val activeLegacyListeners = ConcurrentHashMap<MdnsServiceInfoKeyFfi, PlatformResolveListener>()

    val discoveryListener =
      object : PlatformDiscoveryListener {
        override fun onDiscoveryStarted(serviceType: String) {
          Log.i(TAG, "Discovery started for $serviceType")
        }

        override fun onDiscoveryStopped(serviceType: String) {
          Log.i(TAG, "Discovery stopped for $serviceType")
        }

        override fun onServiceFound(serviceInfo: NsdServiceInfo) {
          val key = serviceInfo.toMdnsServiceInfoKeyFfi()
          Log.d(TAG, "Service Found: $key, Local registered services: ${activeRegistrations.keys}")
          if (activeRegistrations.containsKey(key.serviceName)) {
            Log.i(TAG, "Filtering out self-discovered service (name match): $key")
            return
          }
          foundServicesCache[key] = serviceInfo
          val event = MdnsDiscoveryEventFfi.ServiceFound(key = key)
          channel.trySendBlocking(event).onFailure { e ->
            Log.e(TAG, "Failed to send ServiceFound event", e)
          }
        }

        override fun onServiceLost(serviceInfo: NsdServiceInfo) {
          val key = serviceInfo.toMdnsServiceInfoKeyFfi()
          Log.i(TAG, "Service Lost: $key")
          foundServicesCache.remove(key)
          activeApi35Callbacks.remove(key)?.let { platformMdns.unregisterServiceInfoCallback(it) }
          activeLegacyListeners.remove(key)
          val event = MdnsDiscoveryEventFfi.ServiceLost(key = key)
          channel.trySendBlocking(event).onFailure { e ->
            Log.e(TAG, "Failed to send ServiceLost event", e)
          }
        }

        override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
          Log.e(TAG, "Discovery start failed for $serviceType: $errorCode")
          channel.close()
        }

        override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
          Log.e(TAG, "Discovery stop failed for $serviceType: $errorCode")
        }
      }

    try {
      platformMdns.discoverServices(
        request.serviceType,
        NsdManager.PROTOCOL_DNS_SD,
        discoveryListener,
      )
    } catch (e: CancellationException) {
      throw e
    } catch (e: Exception) {
      Log.e(TAG, "Failed to start service discovery physically", e)
      throw MdnsDiscoveryErrorFfi.StartDiscoveryFailed()
    }

    activeDiscoveries[request.serviceType] = discoveryListener

    return CoreMdnsDiscoveryHandle(
      request.serviceType,
      channel,
      platformMdns,
      discoveryListener,
      foundServicesCache,
      activeApi35Callbacks,
      activeLegacyListeners,
      activeDiscoveries,
    )
  }

  companion object {
    internal const val TAG = "BETO_CORE_MEDIUM_MDNS"
  }
}

/** Converts [NsdServiceInfo] to [MdnsServiceInfoKeyFfi]. */
fun NsdServiceInfo.toMdnsServiceInfoKeyFfi(): MdnsServiceInfoKeyFfi {
  return MdnsServiceInfoKeyFfi(serviceName = this.serviceName, serviceType = this.serviceType)
}

/** Converts [NsdServiceInfo] to [MdnsResultFfi]. */
fun NsdServiceInfo.toMdnsResultFfi(): MdnsResultFfi {
  val rawAttributes = this.attributes ?: emptyMap()
  val attributes = HashMap<String, ByteArray>()
  for ((key, value) in rawAttributes) {
    if (value != null) {
      attributes[key] = value
    }
  }
  val addresses =
    if (Build.VERSION.SDK_INT >= 34) {
      // Android 14+ always has this API
      this.hostAddresses.mapNotNull { it.hostAddress }
    } else if (
      Build.VERSION.SDK_INT >= 30 &&
        SdkExtensions.getExtensionVersion(Build.VERSION_CODES.TIRAMISU) >= 7
    ) {
      // Android 11, 12, or 13 with the backported "T" Extension v7
      this.hostAddresses.mapNotNull { it.hostAddress }
    } else {
      // Fallback for everything else (API 24 to 33 without the extension)
      listOfNotNull(this.host?.hostAddress)
    }
  return MdnsResultFfi(
    serviceName = this.serviceName,
    serviceType = this.serviceType,
    hostName = this.host?.hostName ?: "",
    hostAddress = addresses,
    port = this.port.toUShort(),
    attributes = attributes,
  )
}

/** Handle for an ongoing mDNS registration, implementing the FFI interface. */
private class CoreMdnsRegistrationHandle(
  private val service_name: String,
  private val channel: Channel<MdnsRegistrationEventFfi>,
  private val platformMdns: PlatformMdns,
  private val listener: PlatformRegistrationListener,
) : MdnsRegistrationHandleFfi {
  /**
   * Receives the next registration event from the Rust side. Returns `null` if the channel is
   * closed.
   */
  override suspend fun event(): MdnsRegistrationEventFfi? {
    return channel.receiveCatching().getOrNull()
  }

  /** Stops the mDNS service registration. */
  override suspend fun stopRegistration() {
    Log.i(TAG, "Stopping registration for $service_name")
    try {
      platformMdns.unregisterService(listener)
    } catch (e: CancellationException) {
      throw e
    } catch (e: Exception) {
      Log.e(TAG, "Failed to stop service registration physically", e)
      throw MdnsRegistrationErrorFfi.UnregistrationFailed()
    }
    channel.close()
  }
}

/** Handle for an ongoing mDNS discovery, implementing the FFI interface. */
private class CoreMdnsDiscoveryHandle(
  private val serviceType: String,
  private val channel: Channel<MdnsDiscoveryEventFfi>,
  private val platformMdns: PlatformMdns,
  private val discoveryListener: PlatformDiscoveryListener,
  private val foundServicesCache: ConcurrentHashMap<MdnsServiceInfoKeyFfi, NsdServiceInfo>,
  private val activeApi35Callbacks:
    ConcurrentHashMap<MdnsServiceInfoKeyFfi, PlatformServiceInfoCallback>,
  private val activeLegacyListeners:
    ConcurrentHashMap<MdnsServiceInfoKeyFfi, PlatformResolveListener>,
  private val activeDiscoveries: ConcurrentHashMap<String, PlatformDiscoveryListener>,
) : MdnsDiscoveryHandleFfi {

  /**
   * Receives the next discovery event from the Rust side. Returns `null` if the channel is closed.
   */
  override suspend fun event(): MdnsDiscoveryEventFfi? {
    return channel.receiveCatching().getOrNull()
  }

  /**
   * Resolves a service. The result will be sent as a `ServiceResolved` or `ResolutionFailed` event.
   */
  override suspend fun resolve(key: MdnsServiceInfoKeyFfi) {
    val serviceInfo = foundServicesCache[key]
    if (serviceInfo == null) {
      Log.w(TAG, "Resolve failed: Service not found in cache for key $key")
      throw MdnsServiceInfoErrorFfi.NotFound()
    }

    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) {
      Log.d(TAG, "Resolving with ServiceInfoCallback for $key")
      if (activeApi35Callbacks.containsKey(key)) {
        throw MdnsServiceInfoErrorFfi.AlreadyProcessing()
      }

      val callback =
        object : PlatformServiceInfoCallback {
          override fun onServiceUpdated(serviceInfo: NsdServiceInfo) {
            Log.i(TAG, "ServiceInfoCallback: onServiceUpdated for $key")
            val result = serviceInfo.toMdnsResultFfi()
            channel
              .trySendBlocking(MdnsDiscoveryEventFfi.ServiceResolved(key = key, result = result))
              .onFailure { e -> Log.e(TAG, "Failed to send ServiceResolved", e) }
            try {
              platformMdns.unregisterServiceInfoCallback(this)
            } catch (e: Exception) {
              Log.e(TAG, "Failed to unregister ServiceInfoCallback in onServiceUpdated", e)
            }
            activeApi35Callbacks.remove(key)
          }

          override fun onServiceLost() {
            Log.i(TAG, "ServiceInfoCallback: onServiceLost for $key")
            channel.trySendBlocking(MdnsDiscoveryEventFfi.ServiceLost(key = key)).onFailure { e ->
              Log.e(TAG, "Failed to send ServiceLost", e)
            }
            try {
              platformMdns.unregisterServiceInfoCallback(this)
            } catch (e: Exception) {
              Log.e(TAG, "Failed to unregister ServiceInfoCallback in onServiceLost", e)
            }
            activeApi35Callbacks.remove(key)
          }

          override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
            Log.e(TAG, "ServiceInfoCallback registration failed for $key: $errorCode")
            channel
              .trySendBlocking(
                MdnsDiscoveryEventFfi.ResolutionFailed(
                  key = key,
                  error =
                    MdnsServiceInfoResolvingErrorFfi.ServiceInfoCallbackRegistrationFailed(
                      serviceName = key.serviceName,
                      serviceType = key.serviceType,
                    ),
                )
              )
              .onFailure { e -> Log.e(TAG, "Failed to send ResolutionFailed", e) }
            activeApi35Callbacks.remove(key)
          }

          override fun onServiceInfoCallbackUnregistered() {
            Log.i(TAG, "ServiceInfoCallback unregistered for $key")
          }
        }
      activeApi35Callbacks[key] = callback
      try {
        platformMdns.registerServiceInfoCallback(serviceInfo, callback)
      } catch (e: CancellationException) {
        throw e
      } catch (e: Exception) {
        Log.e(TAG, "Failed to register ServiceInfoCallback for $key", e)
        activeApi35Callbacks.remove(key)
        throw MdnsServiceInfoErrorFfi.Internal()
      }
    } else {
      Log.d(TAG, "Resolving with ResolveListener for $key")
      if (activeLegacyListeners.containsKey(key)) {
        throw MdnsServiceInfoErrorFfi.AlreadyProcessing()
      }

      val listener =
        object : PlatformResolveListener {
          override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
            Log.i(TAG, "ResolveListener: onServiceResolved for $key")
            val result = serviceInfo.toMdnsResultFfi()
            channel
              .trySendBlocking(MdnsDiscoveryEventFfi.ServiceResolved(key = key, result = result))
              .onFailure { e -> Log.e(TAG, "Failed to send ServiceResolved", e) }
            activeLegacyListeners.remove(key)
          }

          override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
            Log.e(TAG, "ResolveListener: onResolveFailed for $key: $errorCode")
            channel
              .trySendBlocking(
                MdnsDiscoveryEventFfi.ResolutionFailed(
                  key = key,
                  error =
                    MdnsServiceInfoResolvingErrorFfi.ResolveFailed(
                      serviceName = key.serviceName,
                      serviceType = key.serviceType,
                      errorCode = errorCode,
                    ),
                )
              )
              .onFailure { e -> Log.e(TAG, "Failed to send ResolutionFailed", e) }
            activeLegacyListeners.remove(key)
          }
        }
      activeLegacyListeners[key] = listener
      try {
        platformMdns.resolveService(serviceInfo, listener)
      } catch (e: CancellationException) {
        throw e
      } catch (e: Exception) {
        Log.e(TAG, "Failed to call resolveService for $key", e)
        activeLegacyListeners.remove(key)
        throw MdnsServiceInfoErrorFfi.Internal()
      }
    }
  }

  /** Stops an ongoing resolution for a service. effects may not be immediate. */
  override suspend fun stopResolving(key: MdnsServiceInfoKeyFfi) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) {
      activeApi35Callbacks.remove(key)?.let {
        Log.i(TAG, "Stopping resolution with ServiceInfoCallback for $key")
        try {
          platformMdns.unregisterServiceInfoCallback(it)
        } catch (e: CancellationException) {
          throw e
        } catch (e: Exception) {
          Log.e(TAG, "Failed to stop resolving physically for $key", e)
          throw MdnsServiceInfoErrorFfi.Internal()
        }
      }
    } else {
      Log.i(TAG, "stopResolving is not supported for API < 35 for key $key")
      throw MdnsServiceInfoErrorFfi.NotSupported()
    }
  }

  /** Stops the mDNS service discovery. */
  override suspend fun stopDiscovery() {
    Log.i(TAG, "Stopping discovery for $serviceType")
    try {
      platformMdns.stopServiceDiscovery(discoveryListener)
    } catch (e: CancellationException) {
      throw e
    } catch (e: Exception) {
      Log.e(TAG, "Failed to stop discovery physically", e)
      throw MdnsDiscoveryErrorFfi.StopDiscoveryFailed()
    }
    activeDiscoveries.remove(serviceType)

    // Stop any active API 35+ resolvers
    for (callback in activeApi35Callbacks.values) {
      try {
        platformMdns.unregisterServiceInfoCallback(callback)
      } catch (e: Exception) {
        // Ignore if other exception
      }
    }
    activeApi35Callbacks.clear()

    // Legacy listeners don't have a stop mechanism

    activeLegacyListeners.clear()
    foundServicesCache.clear()
    channel.close()
  }
}
