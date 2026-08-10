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
import android.net.wifi.aware.AttachCallback
import android.net.wifi.aware.AwarePairingConfig
import android.net.wifi.aware.Characteristics
import android.net.wifi.aware.DiscoverySession
import android.net.wifi.aware.DiscoverySessionCallback
import android.net.wifi.aware.PeerHandle
import android.net.wifi.aware.PublishConfig
import android.net.wifi.aware.PublishDiscoverySession
import android.net.wifi.aware.ServiceDiscoveryInfo
import android.net.wifi.aware.SubscribeConfig
import android.net.wifi.aware.SubscribeDiscoverySession
import android.net.wifi.aware.WifiAwareManager
import android.net.wifi.aware.WifiAwareNetworkSpecifier
import android.net.wifi.aware.WifiAwareSession
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import java.net.Inet6Address
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.SendChannel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class AndroidPlatformWifiAware
internal constructor(
  private val context: Context,
  private val wifiAwareManager: WifiAwareManager,
  private val connectivityManager: ConnectivityManager,
) : PlatformWifiAware {
  private val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default)

  private var awareSession: WifiAwareSession? = null
  private val publishSessions = ConcurrentHashMap<String, PublishDiscoverySession>()
  private val publishConfigs = ConcurrentHashMap<PublishDiscoverySession, WifiAwarePublishConfig>()
  private val pendingPublishConfigs =
    ConcurrentHashMap<PublishDiscoverySession, WifiAwarePublishConfig>()
  private val publishUpdateContinuations =
    ConcurrentHashMap<String, CancellableContinuation<Unit>>()
  private val publishLocks = ConcurrentHashMap<String, Mutex>()

  private val subscribeSessionsById = ConcurrentHashMap<Long, SubscribeDiscoverySession>()
  private val peerHandleToPublishSession = ConcurrentHashMap<Long, PublishDiscoverySession>()
  private val peerHandleToSubscribeSessionId = ConcurrentHashMap<Long, Long>()
  private val subscribeChannels = ConcurrentHashMap<String, SendChannel<WifiAwarePeer>>()
  private val bootstrappedPeers = ConcurrentHashMap.newKeySet<Long>()
  private val bootstrappingChannels = ConcurrentHashMap<Long, Channel<Unit>>()
  private val verifiedPeers = ConcurrentHashMap.newKeySet<Long>()
  private val pairingChannels = ConcurrentHashMap<Long, Channel<Unit>>()

  // Thread-safe registries for many-to-many tracking
  private val nextPeerHandleId = AtomicLong(1)
  private val peerHandleToId = ConcurrentHashMap<PeerHandle, Long>()
  private val idToPeerHandle = ConcurrentHashMap<Long, PeerHandle>()
  private val networkCallbacks = ConcurrentHashMap<Long, ConnectivityManager.NetworkCallback>()
  private val notifiedIncomingPeers = ConcurrentHashMap.newKeySet<Long>()
  private val incomingConnectionChannel = Channel<Long>(Channel.BUFFERED)

  private fun getOrCreatePeerHandleId(ph: PeerHandle): Long {
    return peerHandleToId.computeIfAbsent(ph) {
      val newId = nextPeerHandleId.incrementAndGet()
      idToPeerHandle[newId] = ph
      newId
    }
  }

  private fun getPeerHandle(id: Long): PeerHandle? = idToPeerHandle[id]

  private fun sendIncomingConnection(phId: Long, caller: String) {
    if (notifiedIncomingPeers.add(phId)) {
      Log.i(TAG, "Publisher: [$caller] sending phId=$phId to incomingConnectionChannel")
      val unused = incomingConnectionChannel.trySend(phId)
    } else {
      Log.i(TAG, "Publisher: [$caller] phId=$phId already notified, skipping")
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

  override suspend fun startPublishing(config: WifiAwarePublishConfig) {
    val lock = publishLocks.computeIfAbsent(config.serviceName) { Mutex() }
    lock.withLock {
      val session = ensureAttached()

      val builder =
        PublishConfig.Builder()
          .setServiceName(config.serviceName)
          .setPublishType(PublishConfig.PUBLISH_TYPE_UNSOLICITED)
          .setTerminateNotificationEnabled(true)
          .setServiceSpecificInfo(config.serviceInfo)
          .setPairingConfig(
            AwarePairingConfig.Builder()
              .setPairingCacheEnabled(true)
              .setPairingSetupEnabled(true)
              .setPairingVerificationEnabled(true)
              .setBootstrappingMethods(AwarePairingConfig.PAIRING_BOOTSTRAPPING_PASSPHRASE_DISPLAY)
              .build()
          )
      val publishConfig = builder.build()

      val existingSession = publishSessions[config.serviceName]
      if (existingSession != null) {
        Log.i(
          TAG,
          "startPublishing: Already publishing for ${config.serviceName}, updating config in-place",
        )
        pendingPublishConfigs[existingSession] = config
        return suspendCancellableCoroutine { cont ->
          publishUpdateContinuations[config.serviceName] = cont
          try {
            existingSession.updatePublish(publishConfig)
          } catch (e: Exception) {
            pendingPublishConfigs.remove(existingSession)
            publishUpdateContinuations.remove(config.serviceName)
            cont.resumeWithException(e)
          }
        }
      }

      return suspendCancellableCoroutine { cont ->
        session.publish(
          publishConfig,
          object : DiscoverySessionCallback() {
            private var localSession: PublishDiscoverySession? = null

            override fun onPublishStarted(session: PublishDiscoverySession) {
              localSession = session
              publishSessions[config.serviceName] = session
              publishConfigs[session] = config
              Log.i(TAG, "Wi-Fi Aware publishing started successfully for ${config.serviceName}")
              cont.resume(Unit)
            }

            override fun onMessageReceived(ph: PeerHandle, message: ByteArray) {
              val msgStr = String(message)
              val phId = getOrCreatePeerHandleId(ph)
              Log.i(TAG, "Publisher: onMessageReceived from $phId: $msgStr")
            }

            override fun onBootstrappingSucceeded(ph: PeerHandle, method: Int) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.i(TAG, "Publisher: onBootstrappingSucceeded with phId=$phId, method=$method")
              localSession?.let { peerHandleToPublishSession[phId] = it }
            }

            override fun onPairingSetupRequestReceived(ph: PeerHandle, requestId: Int) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.i(
                TAG,
                "Publisher: onPairingSetupRequestReceived from phId=$phId, requestId=$requestId",
              )
              val peerAlias = config.pairingConfig?.peerDeviceAlias ?: ""
              localSession?.acceptPairingRequest(
                requestId,
                ph,
                peerAlias,
                Characteristics.WIFI_AWARE_CIPHER_SUITE_NCS_PK_PASN_128,
                config.password ?: "",
              )
              localSession?.let { peerHandleToPublishSession[phId] = it }
            }

            override fun onPairingSetupSucceeded(ph: PeerHandle, alias: String) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.i(TAG, "Publisher: onPairingSetupSucceeded with phId=$phId")
              localSession?.let { peerHandleToPublishSession[phId] = it }
              sendIncomingConnection(phId, "onPairingSetupSucceeded")
            }

            override fun onPairingVerificationSucceed(ph: PeerHandle, alias: String) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.i(TAG, "Publisher: onPairingVerificationSucceed with phId=$phId")
              localSession?.let { peerHandleToPublishSession[phId] = it }
              sendIncomingConnection(phId, "onPairingVerificationSucceed")
            }

            override fun onSessionConfigUpdated() {
              Log.i(TAG, "Publisher: onSessionConfigUpdated for ${config.serviceName}")
              localSession?.let { session ->
                pendingPublishConfigs.remove(session)?.let { newConfig ->
                  publishConfigs[session] = newConfig
                }
              }
              publishUpdateContinuations.remove(config.serviceName)?.resume(Unit)
            }

            override fun onSessionConfigFailed() {
              Log.e(TAG, "Publisher: onSessionConfigFailed")
              localSession?.let { pendingPublishConfigs.remove(it) }
              publishUpdateContinuations
                .remove(config.serviceName)
                ?.resumeWithException(Exception("Failed to update Wi-Fi Aware publish config"))
            }

            override fun onPairingSetupFailed(ph: PeerHandle) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.e(TAG, "Publisher: onPairingSetupFailed for phId=$phId")
            }

            override fun onPairingVerificationFailed(ph: PeerHandle) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.e(TAG, "Publisher: onPairingVerificationFailed for phId=$phId")
            }

            override fun onBootstrappingFailed(ph: PeerHandle) {
              val phId = getOrCreatePeerHandleId(ph)
              Log.e(TAG, "Publisher: onBootstrappingFailed for phId=$phId")
            }

            override fun onSessionTerminated() {
              Log.i(TAG, "Publisher: onSessionTerminated for ${config.serviceName}")
              publishSessions.remove(config.serviceName)
              localSession?.let { session ->
                publishConfigs.remove(session)
                pendingPublishConfigs.remove(session)
              }
            }
          },
          null,
        )
      }
    }
  }

  override suspend fun stopPublishing(serviceName: String) {
    val lock = publishLocks.computeIfAbsent(serviceName) { Mutex() }
    lock.withLock {
      Log.i(TAG, "stopPublishing called for $serviceName")
      publishUpdateContinuations.remove(serviceName)?.let { cont ->
        if (cont.isActive) {
          cont.resumeWithException(Exception("Publish session stopped"))
        }
      }
      publishSessions.remove(serviceName)?.let { session ->
        session.close()
        publishConfigs.remove(session)
        pendingPublishConfigs.remove(session)
        val keysToRemove = peerHandleToPublishSession.filterValues { it == session }.keys
        for (key in keysToRemove) {
          peerHandleToPublishSession.remove(key)
          verifiedPeers.remove(key)
          bootstrappedPeers.remove(key)
          notifiedIncomingPeers.remove(key)
        }
      }
    }
  }

  override fun discoverPeers(
    config: WifiAwareSubscribeConfig
  ): kotlinx.coroutines.flow.Flow<WifiAwarePeer> = callbackFlow {
    val session = ensureAttached()
    val builder =
      SubscribeConfig.Builder()
        .setServiceName(config.serviceName)
        .setSubscribeType(SubscribeConfig.SUBSCRIBE_TYPE_ACTIVE)
        .setTerminateNotificationEnabled(true)
        .setPairingConfig(
          AwarePairingConfig.Builder()
            .setPairingCacheEnabled(true)
            .setPairingSetupEnabled(true)
            .setPairingVerificationEnabled(true)
            .setBootstrappingMethods(AwarePairingConfig.PAIRING_BOOTSTRAPPING_PASSPHRASE_KEYPAD)
            .build()
        )
    if (config.serviceInfo != null) {
      builder.setServiceSpecificInfo(config.serviceInfo)
    }

    val subscribeConfig = builder.build()

    var localSession: SubscribeDiscoverySession? = null
    subscribeChannels[config.serviceName] = this

    session.subscribe(
      subscribeConfig,
      object : DiscoverySessionCallback() {
        override fun onSubscribeStarted(session: SubscribeDiscoverySession) {
          localSession = session
          val sessionId = System.identityHashCode(session).toLong()
          subscribeSessionsById[sessionId] = session
          Log.i(
            TAG,
            "Wi-Fi Aware subscribing started successfully for ${config.serviceName} (id: $sessionId)",
          )
        }

        override fun onMessageReceived(ph: PeerHandle, message: ByteArray) {
          val msgStr = String(message)
          val phId = getOrCreatePeerHandleId(ph)
          Log.i(TAG, "Subscriber: onMessageReceived from $phId: $msgStr")
        }

        override fun onServiceDiscovered(info: ServiceDiscoveryInfo) {
          val ph = info.peerHandle
          val si = info.serviceSpecificInfo

          val phId = getOrCreatePeerHandleId(ph)
          val discoveredPort = 0
          Log.i(TAG, "Subscriber: onServiceDiscovered: phId=$phId, port=$discoveredPort")
          val sessionId = System.identityHashCode(localSession).toLong()
          peerHandleToSubscribeSessionId[phId] = sessionId
          val peer =
            WifiAwarePeer(
              serviceInfo = si ?: byteArrayOf(),
              port = discoveredPort,
              discoverySessionId = sessionId,
              peerHandleId = phId,
              sessionIdBytes = si ?: byteArrayOf(),
            )
          val unused = trySend(peer)
        }

        override fun onBootstrappingSucceeded(ph: PeerHandle, method: Int) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.i(TAG, "Subscriber: onBootstrappingSucceeded phId=$phId, method=$method")
          bootstrappedPeers.add(phId)
          val unused = bootstrappingChannels[phId]?.trySend(Unit)
        }

        override fun onPairingSetupSucceeded(ph: PeerHandle, alias: String) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.i(TAG, "Subscriber: onPairingSetupSucceeded with phId=$phId")
          verifiedPeers.add(phId)
          val unused = pairingChannels[phId]?.trySend(Unit)
        }

        override fun onPairingVerificationSucceed(ph: PeerHandle, alias: String) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.i(TAG, "Subscriber: onPairingVerificationSucceed with phId=$phId")
          verifiedPeers.add(phId)
          val unused = pairingChannels[phId]?.trySend(Unit)
        }

        override fun onSessionConfigFailed() {
          Log.e(TAG, "Subscriber: onSessionConfigFailed")
        }

        override fun onPairingSetupFailed(ph: PeerHandle) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.e(TAG, "Subscriber: onPairingSetupFailed for phId=$phId")
        }

        override fun onPairingVerificationFailed(ph: PeerHandle) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.e(TAG, "Subscriber: onPairingVerificationFailed for phId=$phId")
        }

        override fun onBootstrappingFailed(ph: PeerHandle) {
          val phId = getOrCreatePeerHandleId(ph)
          Log.e(TAG, "Subscriber: onBootstrappingFailed for phId=$phId")
        }
      },
      null,
    )

    awaitClose {
      Log.i(TAG, "discoverPeers flow closed for ${config.serviceName}")
      subscribeChannels.remove(config.serviceName)
      localSession?.let { s ->
        s.close()
        val sessionId = System.identityHashCode(s).toLong()
        subscribeSessionsById.remove(sessionId)
        val keysToRemove = peerHandleToSubscribeSessionId.filterValues { it == sessionId }.keys
        for (key in keysToRemove) {
          peerHandleToSubscribeSessionId.remove(key)
          verifiedPeers.remove(key)
          bootstrappedPeers.remove(key)
        }
      }
    }
  }

  override suspend fun stopSubscribing(serviceName: String) {
    Log.i(TAG, "stopSubscribing called for $serviceName")
    subscribeChannels.remove(serviceName)?.close()
  }

  override fun incomingConnections(): kotlinx.coroutines.flow.Flow<Long> =
    incomingConnectionChannel.receiveAsFlow()

  @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  override suspend fun establishNanDataPath(peerHandleId: Long): WifiAwareNetworkInfo {
    val ph =
      getPeerHandle(peerHandleId) ?: throw Exception("Peer handle not found for ID $peerHandleId")
    Log.i(TAG, "Responder: Using PeerHandle $peerHandleId for NDP")
    val session =
      peerHandleToPublishSession[peerHandleId]
        ?: throw Exception("No publish session for peer $peerHandleId")
    val publishConfig =
      publishConfigs[session] ?: throw Exception("No publish config found for session")
    val connectionConfig =
      WifiAwareConnectionConfig(
        password = publishConfig.password,
        port = publishConfig.port ?: 0,
        pairingConfig = publishConfig.pairingConfig,
      )
    return requestNanNetwork(session, ph, peerHandleId, connectionConfig)
  }

  @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  override suspend fun initiateConnection(
    peer: WifiAwarePeer,
    config: WifiAwareConnectionConfig,
  ): WifiAwareNetworkInfo {
    val phId = peer.peerHandleId
    Log.i(TAG, "Initiator: initiateConnection started for peer: $phId")
    val ph = getPeerHandle(phId) ?: throw Exception("Peer handle lost for ID $phId")
    val session =
      subscribeSessionsById[peer.discoverySessionId]
        ?: throw Exception("No discovery session for ID ${peer.discoverySessionId}")

    if (!verifiedPeers.contains(phId)) {
      val bootstrapChannel = Channel<Unit>(1)
      bootstrappingChannels[phId] = bootstrapChannel
      try {
        Log.i(TAG, "Initiator: initiating bootstrapping request for phId=$phId")
        session.initiateBootstrappingRequest(
          ph,
          AwarePairingConfig.PAIRING_BOOTSTRAPPING_PASSPHRASE_KEYPAD,
        )
        try {
          kotlinx.coroutines.withTimeout(PAIRING_TIMEOUT_MS) { bootstrapChannel.receive() }
          Log.i(TAG, "Initiator: bootstrapping succeeded for phId=$phId")
        } catch (e: Exception) {
          Log.w(TAG, "Initiator: bootstrapping timed out or failed for phId=$phId", e)
        }
      } finally {
        bootstrappingChannels.remove(phId)
      }

      val pairingChannel = Channel<Unit>(1)
      pairingChannels[phId] = pairingChannel
      try {
        Log.i(TAG, "Initiator: initiating pairing request for phId=$phId")
        val peerAlias = config.pairingConfig?.peerDeviceAlias ?: ""
        session.initiatePairingRequest(
          ph,
          peerAlias,
          Characteristics.WIFI_AWARE_CIPHER_SUITE_NCS_PK_PASN_128,
          config.password ?: "",
        )
        try {
          kotlinx.coroutines.withTimeout(PAIRING_TIMEOUT_MS) { pairingChannel.receive() }
          Log.i(TAG, "Initiator: pairing setup/verification succeeded for phId=$phId")
        } catch (e: Exception) {
          Log.w(
            TAG,
            "Initiator: pairing setup timed out or failed for phId=$phId, proceeding anyway",
            e,
          )
        }
      } finally {
        pairingChannels.remove(phId)
      }
    } else {
      Log.i(TAG, "Initiator: peer $phId is already paired and verified, skipping bootstrap/pairing")
    }

    val networkInfo = requestNanNetwork(session, ph, phId, config)
    return networkInfo
  }

  override suspend fun disconnectPeer(peerHandleId: Long) {
    Log.i(TAG, "disconnectPeer called for ID $peerHandleId")
    verifiedPeers.remove(peerHandleId)
    bootstrappedPeers.remove(peerHandleId)
    notifiedIncomingPeers.remove(peerHandleId)
    networkCallbacks.remove(peerHandleId)?.let { cb ->
      try {
        connectivityManager.unregisterNetworkCallback(cb)
      } catch (e: Exception) {}
    }
  }

  @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  private suspend fun requestNanNetwork(
    session: DiscoverySession,
    ph: PeerHandle,
    phId: Long,
    config: WifiAwareConnectionConfig,
  ): WifiAwareNetworkInfo {
    val role = if (session is PublishDiscoverySession) "Responder" else "Initiator"
    Log.i(TAG, "$role: requesting NAN network: phId=$phId, config=$config")
    return suspendCancellableCoroutine { cont ->
      try {
        val password = config.password
        val passphrase =
          password ?: throw Exception("Password is required for pairing data path security")
        Log.i(
          TAG,
          "requestNanNetwork: building specific specifier for peer $phId with pairing data path security (passphrase length: ${passphrase.length})",
        )
        @Suppress("DEPRECATION")
        var specifierBuilder =
          WifiAwareNetworkSpecifier.Builder(session, ph).setPskPassphrase(passphrase)
        if (config.port != 0 && session is PublishDiscoverySession) {
          specifierBuilder = specifierBuilder.setPort(config.port)
        }
        val networkSpecifier = specifierBuilder.build()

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
            private var discoveredPort: Int? = null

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
                    }
                  }
                  try {
                    val getPortMethod = transportInfo.javaClass.getMethod("getPort")
                    val portVal = getPortMethod.invoke(transportInfo) as? Int
                    if (portVal != null) {
                      discoveredPort = portVal
                    }
                  } catch (e: Exception) {
                    Log.w(TAG, "Failed to retrieve port via reflection", e)
                  }
                  checkReady()
                } catch (e: Exception) {}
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
              val peer = discoveredPeerIp
              val iface = interfaceName ?: "aware_data0"
              val port = discoveredPort ?: 0

              if (local != null && peer != null && peer != "::" && cont.isActive) {
                var ifaceIndex = 0
                try {
                  val ni = java.net.NetworkInterface.getByName(iface)
                  if (ni != null) ifaceIndex = ni.index
                } catch (e: Exception) {}

                Log.i(
                  TAG,
                  "NDP Established for $phId: local=$local, peer=$peer, iface=$iface, index=$ifaceIndex, port=$port",
                )
                cont.resume(WifiAwareNetworkInfo(local, peer, iface, ifaceIndex, port))
              }
            }

            override fun onUnavailable() {
              if (cont.isActive) {
                verifiedPeers.remove(phId)
                bootstrappedPeers.remove(phId)
                notifiedIncomingPeers.remove(phId)
                networkCallbacks.remove(phId)
                cont.resumeWithException(Exception("NDP failed for $phId"))
              }
            }

            override fun onLost(network: android.net.Network) {
              Log.i(TAG, "NDP Network lost for $phId")
              verifiedPeers.remove(phId)
              bootstrappedPeers.remove(phId)
              notifiedIncomingPeers.remove(phId)
              networkCallbacks.remove(phId)?.let { cb ->
                try {
                  connectivityManager.unregisterNetworkCallback(cb)
                } catch (e: Exception) {}
              }
              if (cont.isActive) {
                cont.resumeWithException(Exception("NDP lost for $phId"))
              }
            }
          }

        networkCallbacks[phId] = callback
        connectivityManager.requestNetwork(request, callback, NDP_TIMEOUT_MS)
        cont.invokeOnCancellation {
          networkCallbacks.remove(phId)?.let { cb ->
            try {
              connectivityManager.unregisterNetworkCallback(cb)
            } catch (e: Exception) {}
          }
        }
      } catch (e: Exception) {
        Log.e(TAG, "Exception in requestNanNetwork", e)
        verifiedPeers.remove(phId)
        bootstrappedPeers.remove(phId)
        notifiedIncomingPeers.remove(phId)
        networkCallbacks.remove(phId)
        cont.resumeWithException(e)
      }
    }
  }

  @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
  override suspend fun shutdown() {
    publishUpdateContinuations.values.forEach { cont ->
      if (cont.isActive) {
        cont.resumeWithException(Exception("Platform shutdown"))
      }
    }
    publishUpdateContinuations.clear()

    networkCallbacks.values.forEach { cb ->
      try {
        connectivityManager.unregisterNetworkCallback(cb)
      } catch (e: Exception) {}
    }
    networkCallbacks.clear()

    bootstrappingChannels.values.forEach { it.close() }
    bootstrappingChannels.clear()
    pairingChannels.values.forEach { it.close() }
    pairingChannels.clear()

    awareSession?.close()
    awareSession = null

    publishSessions.clear()
    publishConfigs.clear()
    pendingPublishConfigs.clear()
    peerHandleToPublishSession.clear()
    subscribeChannels.clear()
    subscribeSessionsById.clear()

    peerHandleToId.clear()
    idToPeerHandle.clear()
    peerHandleToSubscribeSessionId.clear()
    verifiedPeers.clear()
    bootstrappedPeers.clear()
    notifiedIncomingPeers.clear()
  }

  companion object {
    private const val TAG = "AndroidWifiAware"
    private const val PAIRING_TIMEOUT_MS = 5000L
    private const val NDP_TIMEOUT_MS = 30000

    fun create(context: Context): AndroidPlatformWifiAware? {
      val wifiAwareManager =
        context.getSystemService(Context.WIFI_AWARE_SERVICE) as? WifiAwareManager
      val connectivityManager =
        context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
      if (wifiAwareManager == null || connectivityManager == null) return null
      return AndroidPlatformWifiAware(context, wifiAwareManager, connectivityManager)
    }
  }
}
