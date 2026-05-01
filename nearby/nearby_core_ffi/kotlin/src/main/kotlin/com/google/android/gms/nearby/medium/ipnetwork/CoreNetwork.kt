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

import android.content.Context
import android.net.ConnectivityManager
import android.net.L2capNetworkSpecifier
import android.net.LinkProperties
import android.net.MacAddress
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ext.SdkExtensions
import android.util.Log
import com.google.android.gms.nearby.medium.ipnetwork.ffi.BluetoothL2capClientOptionsFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.BluetoothL2capServerOptionsFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.BluetoothOptionsFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkCapabilitiesFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkErrorFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkEventFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkEventReceiverFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkInfoFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkRequestFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkStateFfi
import com.google.android.gms.nearby.medium.ipnetwork.ffi.NetworkTransportFfi
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull

/**
 * State diagram for NetworkState:
 *
 * States:
 * - UNAVAILABLE: The default state before any network operation is started.
 * - WAITING_FOR_NETWORK: A network request has been initiated and is waiting for a callback.
 * - RESERVED: The network has been reserved (only applicable for L2CAP server role).
 * - AVAILABLE: The network is available and ready for use.
 *
 * Transitions:
 * - UNAVAILABLE -> WAITING_FOR_NETWORK: When requestNetwork / reserveNetwork is called.
 * - WAITING_FOR_NETWORK -> RESERVED: Upon receiving onReserved.
 * - WAITING_FOR_NETWORK -> AVAILABLE: Upon receiving onAvailable.
 * - RESERVED -> AVAILABLE: Upon receiving onAvailable.
 * - RESERVED or WAITING_FOR_NETWORK -> UNAVAILABLE: Upon receiving onUnavailable.
 * - AVAILABLE -> WAITING_FOR_NETWORK: Upon receiving onLost.
 */
enum class NetworkState {
  UNAVAILABLE,
  WAITING_FOR_NETWORK,
  RESERVED,
  AVAILABLE,
}

internal class CoreNetwork(internal val networkManager: PlatformNetworkManager) : NetworkFfi {
  constructor(
    context: Context
  ) : this(
    AndroidPlatformNetworkManager(
      context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
    )
  )

  private val nextNetworkConnectionToken = AtomicLong(1)

  internal data class NetworkSession(
    val callback: PlatformNetworkCallback,
    val request: NetworkRequest,
    var network: PlatformNetwork? = null,
    var capabilities: NetworkCapabilities? = null,
    var linkProperties: LinkProperties? = null,
    var state: NetworkState = NetworkState.UNAVAILABLE,
  ) {
    fun updateState(newState: NetworkState, token: Long) {
      Log.i(TAG, "NetworkSession($token): Status changed $state -> $newState")
      if (state != newState) {
        state = newState
      }
    }
  }

  internal val networkSessions = ConcurrentHashMap<Long, NetworkSession>()

  override fun requestNetwork(request: NetworkRequestFfi): NetworkEventReceiverFfi {
    Log.i(TAG, "Requesting network with request: $request")
    try {
      return when (val transport = request.transport) {
        is NetworkTransportFfi.Bluetooth -> {
          when (val transportOptions = transport.options) {
            is BluetoothOptionsFfi.L2capServer -> {
              runBlocking { requestL2capServerNetwork(transportOptions.options) }
            }

            is BluetoothOptionsFfi.L2capClient -> {
              requestL2capClientNetwork(transportOptions.options)
            }
          }
        }
      }
    } catch (e: NetworkException.InvalidRequest) {
      throw e.toFfiException()
    } catch (e: NetworkException.OperationFailed) {
      throw e.toFfiException()
    }
  }

  private fun isIpOverL2capApiSupported(): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
      Log.w(TAG, "L2CAP API not supported, requires Android S+")
      return false
    }

    if (
      Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
        SdkExtensions.getExtensionVersion(Build.VERSION_CODES.S) < 17
    ) {
      Log.w(
        TAG,
        "L2CAP API not supported, requires SDK Extension version 17+ for Android S, found " +
          SdkExtensions.getExtensionVersion(Build.VERSION_CODES.S),
      )
      return false
    }
    return true
  }

  @SuppressWarnings("NewApi")
  private suspend fun requestL2capServerNetwork(
    options: BluetoothL2capServerOptionsFfi
  ): NetworkEventReceiverFfi {
    if (!isIpOverL2capApiSupported()) {
      throw NetworkException.OperationFailed("L2CAP API not supported")
    }
    val channel = Channel<NetworkEventFfi>(Channel.UNLIMITED)
    val token = nextNetworkConnectionToken.getAndIncrement()
    val reservedDeferred = CompletableDeferred<NetworkCapabilitiesFfi>()

    val headerCompression =
      if (options.headerCompression) {
        L2capNetworkSpecifier.HEADER_COMPRESSION_6LOWPAN
      } else {
        L2capNetworkSpecifier.HEADER_COMPRESSION_NONE
      }

    val l2capNetworkSpecifier =
      L2capNetworkSpecifier.Builder()
        .setRole(L2capNetworkSpecifier.ROLE_SERVER)
        .setHeaderCompression(headerCompression)
        .build()

    val networkRequest =
      NetworkRequest.Builder()
        .addTransportType(NetworkCapabilities.TRANSPORT_BLUETOOTH)
        .setNetworkSpecifier(l2capNetworkSpecifier)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_TRUSTED)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_BANDWIDTH_CONSTRAINED)
        .build()

    val networkCallback =
      object : PlatformNetworkCallback {
        override fun onReserved(capabilities: NetworkCapabilities) {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onReserved: Session not found for token $token")
                reservedDeferred.completeExceptionally(
                  NetworkException.OperationFailed("Session not found for token $token")
                )
                return
              }
          val specifier = capabilities.networkSpecifier as L2capNetworkSpecifier
          val psm = specifier.psm
          Log.i(TAG, "Network reserved with PSM: $psm for token $token")
          session.capabilities = capabilities
          session.updateState(NetworkState.RESERVED, token)
          val networkCapabilitiesFfi = NetworkCapabilitiesFfi(psm = psm.toUShort())
          reservedDeferred.complete(networkCapabilitiesFfi)
        }

        override fun onAvailable(network: PlatformNetwork) {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onAvailable (server): Session not found for token $token")
                return
              }
          Log.i(TAG, "Network available: $network for token $token")
          session.network = network
          session.linkProperties = networkManager.getLinkProperties(network)
          session.updateState(NetworkState.AVAILABLE, token)
          channel.trySend(NetworkEventFfi.OnAvailable(createNetworkInfoFfi(session)))
        }

        override fun onUnavailable() {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onUnavailable (server): Session not found for token $token")
                return
              }
          Log.e(TAG, "L2CAP network reservation unavailable for token $token.")
          session.updateState(NetworkState.UNAVAILABLE, token)
          channel.trySend(NetworkEventFfi.OnUnavailable)
          if (reservedDeferred.isActive) {
            reservedDeferred.completeExceptionally(
              NetworkException.OperationFailed(
                "L2CAP network reservation unavailable for token $token"
              )
            )
          }
          cleanupNetworkSession(token)
        }

        override fun onLost(network: PlatformNetwork) {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onLost (server): Session not found for token $token")
                return
              }
          Log.e(TAG, "L2CAP network lost: $network for token $token")
          session.updateState(NetworkState.WAITING_FOR_NETWORK, token)
          channel.trySend(NetworkEventFfi.OnLost(createNetworkInfoFfi(session)))
        }
      }
    networkSessions[token] = NetworkSession(networkCallback, networkRequest)
    Log.i(TAG, "Requesting network (server) for token $token...")
    networkSessions[token]?.updateState(NetworkState.WAITING_FOR_NETWORK, token)
    networkManager.reserveNetwork(networkRequest, networkCallback)

    val networkCapabilitiesFfi =
      withTimeoutOrNull(RESERVE_NETWORK_TIMEOUT_MS) {
        reservedDeferred.await() // Wait here until onReserved is called
      }
    if (networkCapabilitiesFfi == null) {
      cleanupNetworkSession(token)
      throw NetworkException.OperationFailed("Timeout waiting for network reservation")
    }

    return CoreNetworkEventReceiver(
      this,
      channel,
      token,
      { cleanupNetworkSession(token) },
      NetworkStateFfi.Waiting(capabilities = networkCapabilitiesFfi),
    )
  }

  @SuppressWarnings("NewApi")
  private fun requestL2capClientNetwork(
    options: BluetoothL2capClientOptionsFfi
  ): NetworkEventReceiverFfi {
    if (!isIpOverL2capApiSupported()) {
      throw NetworkException.OperationFailed("L2CAP API not supported")
    }
    Log.i(TAG, "Requesting L2CAP client network: $options")
    val channel = Channel<NetworkEventFfi>(Channel.UNLIMITED)
    val token = nextNetworkConnectionToken.getAndIncrement()
    val psm = options.psm
    val remoteAddress = options.remoteAddress
    val availableDeferred = CompletableDeferred<NetworkInfoFfi>()

    val headerCompression =
      if (options.headerCompression) {
        L2capNetworkSpecifier.HEADER_COMPRESSION_6LOWPAN
      } else {
        L2capNetworkSpecifier.HEADER_COMPRESSION_NONE
      }

    val remoteMacAddress = MacAddress.fromString(remoteAddress)
    val l2capNetworkSpecifier =
      L2capNetworkSpecifier.Builder()
        .setRole(L2capNetworkSpecifier.ROLE_CLIENT)
        .setRemoteAddress(remoteMacAddress)
        .setPsm(psm.toInt())
        .setHeaderCompression(headerCompression)
        .build()

    val networkRequest =
      NetworkRequest.Builder()
        .addTransportType(NetworkCapabilities.TRANSPORT_BLUETOOTH)
        .setNetworkSpecifier(l2capNetworkSpecifier)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_TRUSTED)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED)
        .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_BANDWIDTH_CONSTRAINED)
        .build()

    val networkCallback =
      object : PlatformNetworkCallback {
        override fun onAvailable(network: PlatformNetwork) {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onAvailable (client): Session not found for token $token")
                availableDeferred.completeExceptionally(
                  NetworkException.OperationFailed("Session not found for token $token")
                )
                return
              }
          Log.i(TAG, "Client Network available: $network for token $token")
          session.network = network
          session.linkProperties = networkManager.getLinkProperties(network)
          session.updateState(NetworkState.AVAILABLE, token)
          availableDeferred.complete(createNetworkInfoFfi(session))
        }

        override fun onReserved(capabilities: NetworkCapabilities) {}

        override fun onUnavailable() {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onUnavailable (client): Session not found for token $token")
                availableDeferred.completeExceptionally(
                  NetworkException.OperationFailed("Session not found for token $token")
                )
                return
              }
          Log.e(TAG, "L2CAP client network unavailable for token $token.")
          session.updateState(NetworkState.UNAVAILABLE, token)
          if (availableDeferred.isActive) {
            availableDeferred.completeExceptionally(
              NetworkException.OperationFailed("L2CAP client network unavailable for token $token")
            )
          }
          channel.trySend(NetworkEventFfi.OnUnavailable)
          cleanupNetworkSession(token)
        }

        override fun onLost(network: PlatformNetwork) {
          val session =
            networkSessions[token]
              ?: run {
                Log.w(TAG, "onLost (client): Session not found for token $token")
                return
              }
          Log.e(TAG, "L2CAP client network lost: $network for token $token")
          session.updateState(NetworkState.WAITING_FOR_NETWORK, token)
          channel.trySend(NetworkEventFfi.OnLost(createNetworkInfoFfi(session)))
        }
      }
    networkSessions[token] = NetworkSession(networkCallback, networkRequest)
    Log.i(TAG, "Requesting network (client) for token $token...")
    networkSessions[token]?.updateState(NetworkState.WAITING_FOR_NETWORK, token)
    networkManager.requestNetwork(networkRequest, networkCallback)

    val networkInfoFfi = runBlocking {
      withTimeoutOrNull(AVAILABLE_NETWORK_TIMEOUT_MS) { availableDeferred.await() }
    }

    if (networkInfoFfi == null) {
      cleanupNetworkSession(token)
      throw NetworkException.OperationFailed(
        "Timeout waiting for client network to become available"
      )
    }

    return CoreNetworkEventReceiver(
      this,
      channel,
      token,
      { cleanupNetworkSession(token) },
      NetworkStateFfi.Available(network = networkInfoFfi),
    )
  }

  private fun createNetworkInfoFfi(session: NetworkSession): NetworkInfoFfi {
    return NetworkInfoFfi(
      handle = session.network?.getNetworkHandle()?.toULong() ?: 0UL,
      interfaceName = session.linkProperties?.interfaceName ?: "",
      addresses =
        session.linkProperties?.linkAddresses?.map { it.address?.hostAddress ?: "" } ?: emptyList(),
    )
  }

  private fun cleanupNetworkSession(token: Long) {
    Log.i(TAG, "Cleaning up network session for token $token")
    val state = networkSessions.remove(token)
    if (state != null) {
      try {
        networkManager.unregisterNetworkCallback(state.callback)
      } catch (e: IllegalArgumentException) {
        Log.w(TAG, "Failed to unregister network callback for token $token, already unregistered?")
      }
    } else {
      Log.w(TAG, "cleanupNetworkSession: Token $token not found in networkSessions")
    }
  }

  companion object {
    internal const val TAG = "BETO_CORE_NETWORK_FFI"
    private const val RESERVE_NETWORK_TIMEOUT_MS = 5000L
    private const val AVAILABLE_NETWORK_TIMEOUT_MS = 10000L
  }
}

private class CoreNetworkEventReceiver(
  private val coreNetwork: CoreNetwork,
  private val channel: Channel<NetworkEventFfi>,
  private val token: Long,
  private val stopCallback: () -> Unit,
  private val initialState: NetworkStateFfi,
) : NetworkEventReceiverFfi {
  override suspend fun event(): NetworkEventFfi? {
    return try {
      channel.receive()
    } catch (_: ClosedReceiveChannelException) {
      null
    }
  }

  override fun stop() {
    Log.i(CoreNetwork.TAG, "Stopping network event receiver for token $token")
    stopCallback()
    channel.close()
  }

  override fun getInitialState(): NetworkStateFfi {
    return initialState
  }

  override fun bindSocket(fd: Int) {
    Log.i(CoreNetwork.TAG, "bindSocket called for token $token, fd $fd")
    val session =
      coreNetwork.networkSessions[token]
        ?: throw NetworkErrorFfi.OperationFailed("Session not found for token $token")

    val network =
      session.network
        ?: throw NetworkErrorFfi.OperationFailed("Network not available for token $token")

    if (session.state != NetworkState.AVAILABLE) {
      throw NetworkErrorFfi.OperationFailed("Network not in AVAILABLE state for token $token")
    }

    try {
      val pfd = ParcelFileDescriptor.adoptFd(fd)
      pfd.use { coreNetwork.networkManager.bindSocket(network, it.fileDescriptor) }
      Log.i(CoreNetwork.TAG, "Successfully bound socket for token $token, fd $fd")
    } catch (e: Exception) {
      Log.e(CoreNetwork.TAG, "Failed to bind socket for token $token, fd $fd", e)
      throw NetworkErrorFfi.OperationFailed("Failed to bind socket: ${e.message}")
    }
  }
}

sealed class NetworkException(message: String, cause: Throwable? = null) :
  RuntimeException(message, cause) {
  abstract fun toFfiException(): NetworkErrorFfi

  class InvalidRequest(message: String, cause: Throwable? = null) :
    NetworkException(message, cause) {
    override fun toFfiException(): NetworkErrorFfi {
      return NetworkErrorFfi.InvalidRequest(message ?: "Invalid network request")
    }
  }

  class OperationFailed(message: String, cause: Throwable? = null) :
    NetworkException(message, cause) {
    override fun toFfiException(): NetworkErrorFfi {
      return NetworkErrorFfi.OperationFailed(message ?: "Network operation failed")
    }
  }
}
