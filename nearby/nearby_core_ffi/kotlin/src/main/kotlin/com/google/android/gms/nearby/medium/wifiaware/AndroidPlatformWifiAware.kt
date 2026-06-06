// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

package com.google.android.gms.nearby.medium.wifiaware

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.aware.*
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import java.net.Inet6Address
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeout

@RequiresApi(Build.VERSION_CODES.O)
class AndroidPlatformWifiAware
private constructor(
  private val context: Context,
  private val wifiAwareManager: WifiAwareManager,
  private val connectivityManager: ConnectivityManager,
) : PlatformWifiAware {
  private val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default)

  private var awareSession: WifiAwareSession? = null
  private var discoverySession: DiscoverySession? = null
  private var networkCallback: ConnectivityManager.NetworkCallback? = null

  // Tracking discovered peers
  private var lastPeerHandle: PeerHandle? = null
  private val peerHandles = mutableMapOf<Long, PeerHandle>()
  private var incomingPeerHandle = CompletableDeferred<PeerHandle>()

  // Lifecycle tracking using reference counting
  private var discoverySessionRefCount = 0

  private fun getPeerHandle(id: Long): PeerHandle? = peerHandles[id]

  @Synchronized
  private fun incrementDiscoveryRef(reason: String) {
    discoverySessionRefCount++
    Log.d(TAG, "incrementDiscoveryRef: count=$discoverySessionRefCount, reason=$reason")
  }

  @Synchronized
  private fun decrementDiscoveryRef(reason: String) {
    discoverySessionRefCount--
    Log.d(TAG, "decrementDiscoveryRef: count=$discoverySessionRefCount, reason=$reason")
    if (discoverySessionRefCount <= 0) {
      discoverySessionRefCount = 0
      if (discoverySession != null) {
        Log.i(TAG, "Cleanup: Closing discovery session (ref count reached 0)")
        discoverySession?.close()
        discoverySession = null
        peerHandles.clear()
      }
    }
  }

  private suspend fun ensureAttached(): WifiAwareSession {
    awareSession?.let {
      return it
    }
    return suspendCancellableCoroutine { cont ->
      if (!wifiAwareManager.isAvailable) {
        cont.resumeWithException(Exception("Wifi Aware hardware not available"))
        return@suspendCancellableCoroutine
      }

      wifiAwareManager.attach(
        object : AttachCallback() {
          override fun onAttached(session: WifiAwareSession) {
            awareSession = session
            cont.resume(session)
          }

          override fun onAttachFailed() {
            cont.resumeWithException(Exception("WifiAware attach failed"))
          }
        },
        null,
      )
    }
  }

  override suspend fun startPublishing(config: WifiAwareConfig) {
    val session = ensureAttached()
    if (incomingPeerHandle.isCompleted) incomingPeerHandle = CompletableDeferred()

    // Reuse session if already active
    if (discoverySession != null) {
      Log.i(TAG, "startPublishing: Reusing existing discovery session")
      incrementDiscoveryRef("startPublishing (reuse)")
      return
    }

    val builder =
      PublishConfig.Builder()
        .setServiceName(config.serviceName)
        .setPublishType(PublishConfig.PUBLISH_TYPE_UNSOLICITED)
        .setTerminateNotificationEnabled(true)
        .setServiceSpecificInfo(config.serviceInfo)

    val publishConfig = builder.build()

    return suspendCancellableCoroutine { cont ->
      session.publish(
        publishConfig,
        object : DiscoverySessionCallback() {
          override fun onPublishStarted(session: PublishDiscoverySession) {
            discoverySession = session
            incrementDiscoveryRef("onPublishStarted")
            cont.resume(Unit)
          }

          override fun onMessageReceived(ph: PeerHandle, message: ByteArray) {
            val msgStr = String(message)
            Log.i(TAG, "onMessageReceived from $ph: $msgStr")
            peerHandles[System.identityHashCode(ph).toLong()] = ph
            if (msgStr == "INIT_NDP") {
              // TODO: Sync with Darren to confirm if it is allowed or remove this once we
              // have a better way to signal NDP readiness.
              if (!incomingPeerHandle.isCompleted) {
                incomingPeerHandle.complete(ph)
              }
            }
          }
        },
        null,
      )
    }
  }

  override suspend fun stopPublishing() {
    Log.i(TAG, "stopPublishing called")
    decrementDiscoveryRef("stopPublishing")
  }

  override suspend fun startAcceptingConnections(config: WifiAwareConfig): WifiAwareNetworkInfo {
    Log.i(TAG, "Responder: startAcceptingConnections")
    incrementDiscoveryRef("startAcceptingConnections")
    // Return immediately with predicted address to break deadlock
    return WifiAwareNetworkInfo("fe80::1", "fe80::1", "aware_n0", 0)
  }

  override suspend fun establishNanDataPath(config: WifiAwareConfig): WifiAwareNetworkInfo {
    val ph =
      lastPeerHandle
        ?: run {
          Log.i(TAG, "Responder: No PeerHandle known, waiting for INIT_NDP (60s)")
          withTimeout(60000) { incomingPeerHandle.await() }
        }
    Log.i(TAG, "Responder: Using PeerHandle $ph for NDP")
    return requestNanNetwork(ph, config)
  }

  override suspend fun stopAcceptingConnections() {
    Log.i(TAG, "stopAcceptingConnections")
    stopNetworkCallback()
    decrementDiscoveryRef("stopAcceptingConnections")
  }

  override suspend fun startSubscribing(config: WifiAwareConfig): WifiAwarePeer {
    val session = ensureAttached()

    val builder =
      SubscribeConfig.Builder()
        .setServiceName(config.serviceName)
        .setSubscribeType(SubscribeConfig.SUBSCRIBE_TYPE_PASSIVE)
        .setTerminateNotificationEnabled(true)
        .setServiceSpecificInfo(config.serviceInfo)

    val subscribeConfig = builder.build()

    return suspendCancellableCoroutine { cont ->
      session.subscribe(
        subscribeConfig,
        object : DiscoverySessionCallback() {
          override fun onSubscribeStarted(session: SubscribeDiscoverySession) {
            discoverySession = session
            incrementDiscoveryRef("onSubscribeStarted")
          }

          override fun onMessageReceived(ph: PeerHandle, message: ByteArray) {
            val msgStr = String(message)
            Log.i(TAG, "onMessageReceived from $ph: $msgStr")
            peerHandles[System.identityHashCode(ph).toLong()] = ph
            if (msgStr == "INIT_NDP") {
              // TODO: Sync with Darren to confirm if it is allowed or remove this once we
              // have a better way to signal NDP readiness.
              if (!incomingPeerHandle.isCompleted) {
                incomingPeerHandle.complete(ph)
              }
            }
          }

          override fun onServiceDiscovered(ph: PeerHandle, si: ByteArray, mf: List<ByteArray>) {
            Log.i(TAG, "onServiceDiscovered: $ph")
            val phId = System.identityHashCode(ph).toLong()
            peerHandles[phId] = ph
            val peer =
              WifiAwarePeer(
                serviceId = config.serviceId,
                serviceInfo = si,
                port = config.port,
                discoverySessionId = System.identityHashCode(discoverySession).toLong(),
                peerHandleId = phId,
                sessionIdBytes = si,
              )
            if (cont.isActive) cont.resume(peer)
          }
        },
        null,
      )
    }
  }

  override suspend fun stopSubscribing() {
    Log.i(TAG, "stopSubscribing called")
    decrementDiscoveryRef("stopSubscribing")
  }

  override suspend fun initiateConnection(
    peer: WifiAwarePeer,
    config: WifiAwareConfig,
  ): WifiAwareNetworkInfo {
    val startTime = System.currentTimeMillis()
    Log.i(TAG, "Initiator: initiateConnection started for peer: ${peer.peerHandleId}")
    val ph =
      getPeerHandle(peer.peerHandleId)
        ?: throw Exception("Peer handle lost for ID ${peer.peerHandleId}")
    val session = discoverySession ?: throw Exception("No discovery session")
    incrementDiscoveryRef("initiateConnection")

    // 1. Send INIT_NDP message to the responder to provide our PeerHandle
    Log.i(
      TAG,
      "Initiator: Sending INIT_NDP message to responder (+${System.currentTimeMillis() - startTime}ms)",
    )
    session.sendMessage(ph, 0, "INIT_NDP".toByteArray())

    // Safety delay to allow responder to receive the message and start their NDP request
    kotlinx.coroutines.delay(2000)

    // 2. Start requesting the network immediately.
    Log.i(
      TAG,
      "Initiator: Triggering requestNanNetwork (+${System.currentTimeMillis() - startTime}ms)",
    )
    val networkInfo = requestNanNetwork(ph, config)
    Log.i(
      TAG,
      "Initiator: initiateConnection COMPLETED in ${System.currentTimeMillis() - startTime}ms",
    )
    return networkInfo
  }

  override suspend fun stopConnection() {
    Log.i(TAG, "stopConnection called")
    stopNetworkCallback()
    decrementDiscoveryRef("stopConnection")
  }

  private fun stopNetworkCallback() {
    networkCallback?.let {
      try {
        connectivityManager.unregisterNetworkCallback(it)
      } catch (e: Exception) {}
      networkCallback = null
    }
  }

  private suspend fun requestNanNetwork(
    ph: PeerHandle,
    config: WifiAwareConfig,
  ): WifiAwareNetworkInfo {
    Log.i(TAG, "requestNanNetwork: ph=$ph, config=$config")
    return suspendCancellableCoroutine { cont ->
      try {
        val currentSession =
          discoverySession
            ?: run {
              Log.e(TAG, "requestNanNetwork: No discovery session!")
              cont.resumeWithException(Exception("No discovery session"))
              return@suspendCancellableCoroutine
            }

        val password = config.password
        Log.i(TAG, "requestNanNetwork: Creating network specifier (password=${password != null})")

        val specifierBuilder = WifiAwareNetworkSpecifier.Builder(currentSession, ph)
        if (password != null) {
          specifierBuilder.setPskPassphrase(password)
        }
        val networkSpecifier = specifierBuilder.build()

        Log.i(TAG, "requestNanNetwork: NetworkSpecifier created: $networkSpecifier")

        val request =
          NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI_AWARE)
            .setNetworkSpecifier(networkSpecifier)
            .build()

        val callback =
          object : ConnectivityManager.NetworkCallback() {
            private var discoveredPeerIp: String? = null
            private var discoveredLocalIp: String? = null
            private var interfaceName: String? = null

            override fun onAvailable(network: android.net.Network) {
              Log.i(TAG, "requestNanNetwork: Network available: $network")
            }

            override fun onCapabilitiesChanged(
              network: android.net.Network,
              nc: NetworkCapabilities,
            ) {
              val transportInfo = nc.transportInfo
              if (
                transportInfo != null && transportInfo.javaClass.name.contains("AwareNetworkInfo")
              ) {
                try {
                  val getPeerIpv6AddrMethod = transportInfo.javaClass.getMethod("getPeerIpv6Addr")
                  val peerIp = getPeerIpv6AddrMethod.invoke(transportInfo) as? java.net.Inet6Address
                  if (peerIp != null) {
                    val cleanIp = peerIp.hostAddress?.split("%")?.get(0)
                    if (cleanIp != discoveredLocalIp) {
                      discoveredPeerIp = cleanIp
                      checkReady()
                    }
                  }
                } catch (e: Exception) {
                  Log.w(
                    TAG,
                    "requestNanNetwork: Failed to get peer IP via reflection: ${e.message}",
                  )
                }
              }
            }

            override fun onLinkPropertiesChanged(network: android.net.Network, lp: LinkProperties) {
              val localIp =
                lp.linkAddresses
                  .map { it.address }
                  .filterIsInstance<Inet6Address>()
                  .filter { it.isLinkLocalAddress }
                  .firstOrNull()
              if (localIp != null) {
                discoveredLocalIp = localIp.hostAddress?.split("%")?.get(0)
                interfaceName = lp.interfaceName
                checkReady()
              }
            }

            private fun checkReady() {
              val local = discoveredLocalIp
              val peer = discoveredPeerIp ?: "::" // Use unspecified as fallback
              val iface = interfaceName ?: "aware_data0"

              if (local != null && cont.isActive) {
                var ifaceIndex = 0
                try {
                  val ni = java.net.NetworkInterface.getByName(iface)
                  if (ni != null) {
                    ifaceIndex = ni.index
                  }
                } catch (e: Exception) {
                  Log.w(TAG, "Failed to get interface index for $iface: ${e.message}")
                }

                Log.i(
                  TAG,
                  "NDP Established: local=$local, peer=$peer, iface=$iface, index=$ifaceIndex",
                )
                cont.resume(WifiAwareNetworkInfo(local, peer, iface, ifaceIndex))
              }
            }

            override fun onUnavailable() {
              Log.w(TAG, "requestNanNetwork: Network unavailable")
              if (cont.isActive) cont.resumeWithException(Exception("NDP failed"))
            }
          }
        networkCallback = callback
        Log.i(TAG, "requestNanNetwork: Calling connectivityManager.requestNetwork")
        connectivityManager.requestNetwork(request, callback, 30000)
        cont.invokeOnCancellation { stopNetworkCallback() }
      } catch (e: Exception) {
        Log.e(TAG, "requestNanNetwork: Immediate exception: ${e.message}", e)
        cont.resumeWithException(e)
      }
    }
  }

  override suspend fun shutdown() {
    stopConnection()
    stopSubscribing()
    stopPublishing()
    awareSession?.close()
    awareSession = null
    incomingPeerHandle = CompletableDeferred()
  }

  companion object {
    private const val TAG = "AndroidWifiAware"

    fun create(context: Context): AndroidPlatformWifiAware? {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return null

      val wifiAwareManager =
        context.getSystemService(Context.WIFI_AWARE_SERVICE) as? WifiAwareManager
      val connectivityManager =
        context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

      if (wifiAwareManager == null || connectivityManager == null) {
        return null
      }

      return AndroidPlatformWifiAware(context, wifiAwareManager, connectivityManager)
    }
  }
}
