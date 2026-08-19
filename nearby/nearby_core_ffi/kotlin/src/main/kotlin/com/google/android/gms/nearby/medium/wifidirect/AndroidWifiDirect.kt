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

// Some deprecated classes like NetworkInfo are required for this implementation,
// so we need to suppress the deprecation warnings.
@file:Suppress("DEPRECATION")

package com.google.android.gms.nearby.medium.wifidirect

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.NetworkInfo
import android.net.wifi.p2p.WifiP2pConfig
import android.net.wifi.p2p.WifiP2pGroup
import android.net.wifi.p2p.WifiP2pInfo
import android.net.wifi.p2p.WifiP2pManager
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.annotation.RequiresPermission
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectErrorFfi
import java.net.Inet6Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.SocketException
import java.util.Objects
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.jvm.Volatile
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/** Android implementation of [PlatformWifiDirect] using system services. */
class AndroidWifiDirect(private val context: Context, coroutineScope: CoroutineScope) :
  BroadcastReceiver(), PlatformWifiDirect {
  private val wifiP2pManager: WifiP2pManager? =
    context.getSystemService(Context.WIFI_P2P_SERVICE) as? WifiP2pManager
  private var wifiP2pChannel: WifiP2pManager.Channel? = null
  private val wifiP2pMutex = Mutex()
  private val wifiP2pScope = coroutineScope + SupervisorJob()
  @Volatile private var isGroupActive: Boolean = false
  @Volatile private var activeGroupHash: UInt? = null

  /**
   * Broadcast receiver that listens for WIFI_P2P_CONNECTION_CHANGED_ACTION and completes the
   * provided CancellableContinuation in response.
   *
   * The continuation is completed when either the expected connection state, or the failed state,
   * is entered.
   */
  private inner class ConnectionStateReceiver(
    private val continuation: CancellableContinuation<Unit>,
    private val expectedState: NetworkInfo.DetailedState,
  ) : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      if (intent.action != WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION) {
        return
      }
      val connectionState = getDetailedConnectionState(intent)
      Log.i(
        TAG,
        "ConnectionStateReceiver onReceive: connectionState=$connectionState, expectedState=$expectedState",
      )
      if (connectionState == expectedState) {
        // Unregister this receiver since the expected state was entered,
        // then resume with success
        Log.i(TAG, "Expected connection state was entered: $expectedState")
        unregisterReceiver(this)
        continuation.resume(Unit)
      } else if (connectionState == NetworkInfo.DetailedState.FAILED) {
        Log.e(TAG, "Failed connection state was entered: $connectionState")
        unregisterReceiver(this)
        continuation.resumeWithException(WifiDirectErrorFfi.OperationFailed())
      }
    }
  }

  fun isP2pInitialized(): Boolean {
    // The channel will be non-null if P2P is initialized
    return wifiP2pChannel != null
  }

  private fun isSdkVersionAtLeast(version: Int): Boolean {
    return Build.VERSION.SDK_INT >= version
  }

  /** Register a receiver for broadcast intents related to Wifi Direct. */
  @SuppressLint("UnprotectedReceiver")
  private fun registerReceiver(receiver: BroadcastReceiver, intentFilter: IntentFilter) {
    if (isSdkVersionAtLeast(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)) {
      context.registerReceiver(receiver, intentFilter, Context.RECEIVER_NOT_EXPORTED)
    } else {
      context.registerReceiver(receiver, intentFilter)
    }
  }

  /** Unregister a previously registered receiver. */
  private fun unregisterReceiver(receiver: BroadcastReceiver) {
    try {
      context.unregisterReceiver(receiver)
    } catch (e: IllegalArgumentException) {
      Log.e(TAG, "Unable to unregister receiver", e)
    }
  }

  /**
   * Initialize the components required to communicate with WifiP2pManager.
   *
   * @return true if the initialization succeeded, or false otherwise
   */
  private fun initializeP2pChannel(): Boolean {
    if (wifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available")
      return false
    }

    if (isP2pInitialized()) {
      Log.i(TAG, "Medium has already been initialized")
      return true
    }

    wifiP2pChannel = wifiP2pManager.initialize(context, context.getMainLooper(), null)
    if (wifiP2pChannel == null) {
      Log.e(TAG, "Unable to retrieve channel")
      return false
    }

    val intentFilter = IntentFilter()
    intentFilter.addAction(WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION)
    registerReceiver(this, intentFilter)

    Log.i(TAG, "Medium has been initialized")
    return true
  }

  @RequiresApi(Build.VERSION_CODES.O_MR1)
  private fun cleanupP2pState() {
    unregisterReceiver(this)
    wifiP2pChannel?.close()
    wifiP2pChannel = null
    isGroupActive = false
    activeGroupHash = null
    Log.i(TAG, "P2P state was cleaned up")
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  private fun createP2pManagerConfig(
    ssid: String,
    passphrase: String,
    frequencyMhz: UShort?,
    band: Int?,
  ): WifiP2pConfig? {
    if (!isSdkVersionAtLeast(Build.VERSION_CODES.Q)) {
      return null
    }
    try {
      var builder = WifiP2pConfig.Builder().setNetworkName(ssid).setPassphrase(passphrase)
      if (frequencyMhz != null) {
        builder = builder.setGroupOperatingFrequency(frequencyMhz.toInt())
      } else if (band != null) {
        // Assume that the band had already been validated
        builder = builder.setGroupOperatingBand(band)
      }
      return builder.build()
    } catch (e: IllegalArgumentException) {
      Log.e(TAG, "Invalid argument provided to WifiP2pConfig builder", e)
    } catch (e: IllegalStateException) {
      Log.e(TAG, "WifiP2pConfig builder entered an invalid state", e)
    }
    return null
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  private fun getBandFromFrequency(frequencyMhz: UShort): Int {
    if (frequencyMhz.toInt() >= 2412 && frequencyMhz.toInt() <= 2484) {
      return WifiP2pConfig.GROUP_OWNER_BAND_2GHZ
    } else if (frequencyMhz.toInt() >= 5180 && frequencyMhz.toInt() <= 5885) {
      return WifiP2pConfig.GROUP_OWNER_BAND_5GHZ
    }
    return -1
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(
    anyOf = [Manifest.permission.NEARBY_WIFI_DEVICES, Manifest.permission.ACCESS_FINE_LOCATION]
  )
  override suspend fun createGroup(
    config: PlatformWifiDirectGroupConfig
  ): PlatformWifiDirectGroupCreateResult {
    Log.i(TAG, "Request to create group ${config.ssid} on frequency ${config.channel}")
    if (wifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available")
      throw WifiDirectErrorFfi.NotAvailable()
    }

    // Validate the frequency if one is provided
    val frequencyProvided = config.channel != null
    val operatingBand =
      if (frequencyProvided) {
        getBandFromFrequency(config.channel)
      } else {
        -1
      }
    if (frequencyProvided && operatingBand == -1) {
      Log.e(TAG, "Invalid frequency provided to createGroup")
      throw WifiDirectErrorFfi.InvalidArgument()
    }

    wifiP2pMutex.withLock {
      if (isGroupActive) {
        Log.e(TAG, "Unable to create group, since a group is already active")
        throw WifiDirectErrorFfi.NotAvailable()
      }

      if (!initializeP2pChannel()) {
        Log.e(TAG, "Medium could not be initialized")
        throw WifiDirectErrorFfi.NotAvailable()
      }

      // Proactively cancel any previous connection attempts or leftover group owners
      try {
        Log.i(TAG, "Proactively clearing previous group or connections before creating...")
        cancelConnect(false)
      } catch (e: Exception) {
        Log.w(TAG, "Exception during proactive cancelConnect: ${e.message}")
      }

      try {
        if (frequencyProvided) {
          Log.i(TAG, "Attempting to create group with frequency ${config.channel}")
          val configWithFrequency =
            createP2pManagerConfig(config.ssid, config.passphrase, config.channel, null)
          if (configWithFrequency == null) {
            Log.e(TAG, "Unable to create config with frequency")
            throw WifiDirectErrorFfi.InvalidArgument()
          }
          val groupInfo = tryCreateGroup(configWithFrequency)
          if (groupInfo != null) { // success
            return groupInfo
          }
          Log.i(TAG, "Initial creation attempt failed, cancelling connection")
          cancelConnect(false)
        }

        if (frequencyProvided) {
          Log.i(TAG, "Attempting to create group with band $operatingBand")
          val configWithBand =
            createP2pManagerConfig(config.ssid, config.passphrase, null, operatingBand)
          if (configWithBand == null) {
            Log.e(TAG, "Unable to create config with band")
            throw WifiDirectErrorFfi.InvalidArgument()
          }
          val groupInfo = tryCreateGroup(configWithBand)
          if (groupInfo != null) { // success
            return groupInfo
          }
          Log.i(TAG, "Second creation attempt failed, cancelling connection")
          cancelConnect(false)
        }

        Log.i(TAG, "Attempting to create group without frequency or band")
        val autoselectConfig = createP2pManagerConfig(config.ssid, config.passphrase, null, null)
        if (autoselectConfig == null) {
          Log.e(TAG, "Unable to create config without frequency or band")
          throw WifiDirectErrorFfi.InvalidArgument()
        }
        val groupInfo = tryCreateGroup(autoselectConfig)
        if (groupInfo != null) { // success
          return groupInfo
        }
        Log.e(TAG, "Unable to create group")
        throw WifiDirectErrorFfi.OperationFailed()
      } catch (e: WifiDirectErrorFfi.OperationFailed) {
        Log.e(TAG, "Encountered an error while creating the group", e)
        throw e
      } catch (e: TimeoutCancellationException) {
        Log.e(TAG, "Group creation timed out", e)
        throw WifiDirectErrorFfi.OperationFailed()
      } catch (e: CancellationException) {
        Log.i(TAG, "Group creation was cancelled")
        throw e
      } finally {
        if (!isGroupActive) {
          withContext(NonCancellable) { cancelConnect(true) }
        }
      }
    }
  }

  private data class IpAddrAndScopeId(val ip: String, val scopeId: UShort)

  private fun getLinkLocalIpv6Addr(ifaceName: String): Inet6Address? {
    val networkInterface =
      try {
        NetworkInterface.getByName(ifaceName)
      } catch (e: SocketException) {
        Log.e(TAG, "SocketException while getting network interface", e)
        null
      }
    if (networkInterface == null) {
      Log.e(TAG, "Unable to get network interface")
      return null
    }

    val addresses = networkInterface.inetAddresses
    while (addresses.hasMoreElements()) {
      val addr = addresses.nextElement()
      if (addr != null && addr is Inet6Address && addr.isLinkLocalAddress) {
        Log.i(TAG, "Successfully retrieved link-local IPv6 address")
        return addr
      }
    }

    Log.e(TAG, "Unable to get link-local IPv6 address")
    return null
  }

  private suspend fun getLinkLocalIpAddrAndScopeId(
    ifaceName: String?,
    fallbackAddress: InetAddress?,
  ): IpAddrAndScopeId? {
    var ipv6Addr: Inet6Address? = null
    if (!ifaceName.isNullOrBlank()) {
      for (i in 1..5) {
        Log.i(TAG, "Attempting to retrieve link-local IPv6 address, attempt $i")
        ipv6Addr = getLinkLocalIpv6Addr(ifaceName)
        if (ipv6Addr != null) {
          break
        }
        if (i < 5) {
          // Wait 200ms between attempts.
          // Skip after the last attempt to avoid unnecessary delay.
          delay(200L)
        }
      }
    }

    // Extract the IP address and scope ID. We prefer the IPv6 address from the interface,
    // and fall back to the group owner's address (fallbackAddress) if the interface list is empty.
    val ip: String?
    val scopeId: UShort
    if (ipv6Addr != null) {
      // Remove the scope ID/interface suffix from the IP address string if present
      // (e.g. split "fe80::1%p2p-p2p0-0" to get "fe80::1").
      Log.i(TAG, "Using link-local IPv6 address")
      ip = ipv6Addr.hostAddress?.split('%')?.get(0)
      scopeId = ipv6Addr.scopeId.toUShort()
    } else if (fallbackAddress != null) {
      // Remove the scope ID/interface suffix from the fallback address if present.
      Log.i(TAG, "Using fallback address, is IPv6: ${fallbackAddress is Inet6Address}")
      ip = fallbackAddress.hostAddress?.split('%')?.get(0)
      scopeId = (fallbackAddress as? Inet6Address)?.scopeId?.toUShort() ?: 0.toUShort()
    } else {
      Log.i(TAG, "No IP address was found")
      ip = null
      scopeId = 0.toUShort()
    }

    if (ip == null) {
      return null
    }
    return IpAddrAndScopeId(ip, scopeId)
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  private suspend fun tryCreateGroup(
    p2pManagerConfig: WifiP2pConfig
  ): PlatformWifiDirectGroupCreateResult? {
    try {
      // Call createGroup and await a response from the ActionListener
      awaitActionListener({ listener ->
        wifiP2pManager!!.createGroup(wifiP2pChannel!!, p2pManagerConfig, listener)
      })
      awaitConnectionStateChange(NetworkInfo.DetailedState.CONNECTED)

      // Group and connection info should be available once the group exists
      val groupInfo = awaitGroupInfo()
      if (groupInfo == null) {
        Log.e(TAG, "Unable to retrieve group info")
        return null
      }

      val connectionInfo = awaitConnectionInfo()
      if (connectionInfo == null) {
        Log.e(TAG, "Unable to retrieve connection info")
        return null
      }

      val ifaceName = groupInfo.`interface`
      val ipAddrAndScopeId =
        getLinkLocalIpAddrAndScopeId(ifaceName, connectionInfo.groupOwnerAddress)
      if (ipAddrAndScopeId == null) {
        Log.e(TAG, "Unable to retrieve IP address")
        return null
      }

      Log.i(TAG, "Group was created successfully")
      val groupHash = Objects.hash(groupInfo.networkName, groupInfo.passphrase).toUInt()
      activeGroupHash = groupHash
      isGroupActive = true

      return PlatformWifiDirectGroupCreateResult(
        groupInfo.networkName,
        groupInfo.passphrase,
        groupInfo.frequency.toUShort(),
        ipAddrAndScopeId.ip,
        ipAddrAndScopeId.scopeId,
        groupHash,
      )
    } catch (e: WifiDirectErrorFfi.OperationFailed) {
      // Ignore this exception, since it is thrown when the connection fails
      // Any other exception may indicate a real error and will be caught by the caller
      Log.e(TAG, "Encountered an error while creating the group", e)
      return null
    }
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  @RequiresPermission(
    anyOf = [Manifest.permission.NEARBY_WIFI_DEVICES, Manifest.permission.ACCESS_FINE_LOCATION]
  )
  override suspend fun connectToGroup(
    groupOwner: PlatformWifiDirectGroupJoinRequest
  ): PlatformWifiDirectClientNetworkInfo {
    Log.i(TAG, "Request to join group ${groupOwner.ssid} on frequency ${groupOwner.frequencyMhz}")
    if (wifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available")
      throw WifiDirectErrorFfi.NotAvailable()
    }

    val operatingBand = getBandFromFrequency(groupOwner.frequencyMhz)
    if (operatingBand == -1) {
      Log.e(TAG, "Invalid frequency provided to connectToGroup")
      throw WifiDirectErrorFfi.InvalidArgument()
    }

    wifiP2pMutex.withLock {
      if (isGroupActive) {
        Log.e(TAG, "Unable to connect to group, since a group is already active")
        throw WifiDirectErrorFfi.NotAvailable()
      }

      if (!initializeP2pChannel()) {
        Log.e(TAG, "Medium could not be initialized")
        throw WifiDirectErrorFfi.NotAvailable()
      }

      // Proactively cancel any previous connection attempts or leftover group owners
      try {
        Log.i(TAG, "Proactively clearing previous group or connections before joining...")
        cancelConnect(false)
      } catch (e: Exception) {
        Log.w(TAG, "Exception during proactive cancelConnect: ${e.message}")
      }

      // Discover peers before connecting to populate local P2P cache
      try {
        Log.i(TAG, "Discovering peers before connecting to ensure SSID resolution...")
        awaitActionListener({ listener ->
          wifiP2pManager.discoverPeers(wifiP2pChannel!!, listener)
        })
      } catch (e: Exception) {
        Log.w(TAG, "discoverPeers failed/ignored: ${e.message}")
      }

      try {
        Log.i(TAG, "Attempting to connect to group with frequency ${groupOwner.frequencyMhz}")
        val configWithFrequency =
          createP2pManagerConfig(
            groupOwner.ssid,
            groupOwner.passphrase,
            groupOwner.frequencyMhz,
            null,
          )
        if (configWithFrequency == null) {
          Log.e(TAG, "Unable to create config with frequency")
          throw WifiDirectErrorFfi.InvalidArgument()
        }
        var networkInfo = tryConnectToGroup(configWithFrequency)
        if (networkInfo != null) { // success
          return networkInfo
        }

        Log.i(TAG, "Initial connection attempt failed, cancelling connection")
        cancelConnect(false)

        Log.i(TAG, "Attempting to connect to group with band $operatingBand")
        val configWithBand =
          createP2pManagerConfig(groupOwner.ssid, groupOwner.passphrase, null, operatingBand)
        if (configWithBand == null) {
          Log.e(TAG, "Unable to create config with band")
          throw WifiDirectErrorFfi.InvalidArgument()
        }
        networkInfo = tryConnectToGroup(configWithBand)
        if (networkInfo != null) { // success
          return networkInfo
        }

        Log.i(TAG, "Second connection attempt failed, cancelling connection")
        cancelConnect(false)

        Log.i(TAG, "Attempting to connect to group without frequency or band")
        val autoselectConfig =
          createP2pManagerConfig(groupOwner.ssid, groupOwner.passphrase, null, null)
        if (autoselectConfig == null) {
          Log.e(TAG, "Unable to create config without frequency or band")
          throw WifiDirectErrorFfi.InvalidArgument()
        }
        networkInfo = tryConnectToGroup(autoselectConfig)
        if (networkInfo != null) { // success
          return networkInfo
        }

        Log.e(TAG, "Unable to connect to group")
        throw WifiDirectErrorFfi.OperationFailed()
      } catch (e: WifiDirectErrorFfi.OperationFailed) {
        Log.e(TAG, "Encountered an error while joining the group", e)
        throw e
      } catch (e: TimeoutCancellationException) {
        Log.e(TAG, "Group join timed out", e)
        throw WifiDirectErrorFfi.OperationFailed()
      } catch (e: CancellationException) {
        Log.i(TAG, "Group join was cancelled")
        throw e
      } finally {
        if (!isGroupActive) {
          withContext(NonCancellable) { cancelConnect(true) }
        }
      }
    }
  }

  private suspend fun tryConnectToGroup(
    p2pManagerConfig: WifiP2pConfig
  ): PlatformWifiDirectClientNetworkInfo? {
    try {
      // Call connect and await a response from the ActionListener
      awaitActionListener({ listener ->
        wifiP2pManager!!.connect(wifiP2pChannel!!, p2pManagerConfig, listener)
      })
      awaitConnectionStateChange(NetworkInfo.DetailedState.CONNECTED)

      val groupInfo = awaitGroupInfo()
      if (groupInfo == null) {
        Log.e(TAG, "Unable to retrieve group info")
        return null
      }

      val ifaceName = groupInfo.`interface`
      if (ifaceName.isNullOrBlank()) {
        Log.e(TAG, "Unable to retrieve interface name")
        return null
      }

      val ipAddrAndScopeId = getLinkLocalIpAddrAndScopeId(ifaceName, null)
      if (ipAddrAndScopeId == null) {
        Log.e(TAG, "Unable to find link-local IPv6 address")
        return null
      }

      Log.i(TAG, "Group was joined successfully")
      val groupHash = Objects.hash(groupInfo.networkName, groupInfo.passphrase).toUInt()
      activeGroupHash = groupHash
      isGroupActive = true

      return PlatformWifiDirectClientNetworkInfo(
        ifaceName,
        ipAddrAndScopeId.ip,
        ipAddrAndScopeId.scopeId,
        groupHash,
      )
    } catch (e: WifiDirectErrorFfi.OperationFailed) {
      // Ignore this exception, since it is thrown when the connection fails
      // Any other exception may indicate a real error and will be caught by the caller
      Log.e(TAG, "Encountered an error while joining the group", e)
      return null
    }
  }

  @RequiresApi(Build.VERSION_CODES.O_MR1)
  private suspend fun cancelConnect(shouldCleanupP2pState: Boolean) {
    Log.i(TAG, "Request to cancel the ongoing connection operation")
    if (wifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available")
      return
    }
    if (wifiP2pChannel == null) {
      Log.i(TAG, "Channel is not active")
      return
    }

    try {
      Log.i(TAG, "Attempting to cancel connection")
      awaitActionListener({ listener -> wifiP2pManager.cancelConnect(wifiP2pChannel!!, listener) })
    } catch (e: WifiDirectErrorFfi.OperationFailed) {
      // Ignore this exception, since we may receive it when we call cancelConnect
      // before a group exists
      Log.d(TAG, "Encountered an expected error while cancelling the connection")
    } catch (e: Exception) {
      // Any other exception may indicate an error
      Log.e(TAG, "Encountered an error while cancelling the connection", e)
    }

    try {
      Log.i(TAG, "Attempting to remove group")
      awaitActionListener({ listener -> wifiP2pManager.removeGroup(wifiP2pChannel!!, listener) })
    } catch (e: WifiDirectErrorFfi.OperationFailed) {
      // Ignore this exception, since we may receive it when we call removeGroup
      // before the group is fully formed
      Log.d(TAG, "Encountered an expected error while removing the group")
    } catch (e: Exception) {
      // Any other exception may indicate an error
      Log.e(TAG, "Encountered an error while removing the group", e)
    }

    if (shouldCleanupP2pState) {
      cleanupP2pState()
    }
  }

  @RequiresApi(Build.VERSION_CODES.O_MR1)
  override suspend fun removeGroup(groupToken: UInt) {
    Log.i(TAG, "Request to remove group with token $groupToken")
    if (wifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available")
      throw WifiDirectErrorFfi.NotAvailable()
    }

    wifiP2pMutex.withLock {
      if (wifiP2pChannel == null) {
        Log.e(TAG, "WifiP2pManager is not active")
        throw WifiDirectErrorFfi.NotAvailable()
      }
      if (!isGroupActive) {
        Log.e(TAG, "No group is currently active")
        return
      }
      if (groupToken != activeGroupHash) {
        Log.e(TAG, "Token does not belong to the active group")
        throw WifiDirectErrorFfi.OperationFailed()
      }

      try {
        // Call removeGroup and await a response from the ActionListener
        awaitActionListener({ listener -> wifiP2pManager.removeGroup(wifiP2pChannel!!, listener) })
        awaitConnectionStateChange(NetworkInfo.DetailedState.DISCONNECTED)
        Log.i(TAG, "Group was removed successfully")
      } catch (e: WifiDirectErrorFfi.OperationFailed) {
        Log.e(TAG, "Encountered an error while removing the group", e)
        throw e
      } catch (e: TimeoutCancellationException) {
        Log.e(TAG, "Group removal timed out", e)
        throw WifiDirectErrorFfi.OperationFailed()
      } finally {
        cleanupP2pState()
      }
    }
  }

  /**
   * Executes the provided lambda function and awaits the ActionListener. Method will return when
   * the ActionListener is either triggered or timed out.
   *
   * @param action Lambda function that accepts an ActionListener
   * @throws WifiDirectErrorFfi.OperationFailed if the ActionListener receives onFailure
   * @throws TimeoutCancellationException if the operation times out
   */
  private suspend fun awaitActionListener(action: (WifiP2pManager.ActionListener) -> Unit) {
    Log.i(TAG, "Awaiting the ActionListener")
    return withTimeout(TIMEOUT_MS) {
      suspendCancellableCoroutine { continuation ->
        val actionListener =
          object : WifiP2pManager.ActionListener {
            // Return the unit type (i.e. void) on success
            override fun onSuccess() {
              Log.i(TAG, "ActionListener returned onSuccess")
              continuation.resume(Unit)
            }

            // Throw an exception on error
            override fun onFailure(failureCode: Int) {
              Log.e(TAG, "ActionListener returned onFailure with code $failureCode")
              continuation.resumeWithException(WifiDirectErrorFfi.OperationFailed())
            }
          }

        // Run the lambda function, passing in the ActionListener object
        action(actionListener)
      }
    }
  }

  /**
   * Registers a ConnectionStateReceiver and awaits the transition to the expected connection state.
   * The receiver will always be unregistered at the end.
   *
   * @throws WifiDirectErrorFfi.OperationFailed if the connection enters the failed state
   * @throws TimeoutCancellationException if the operation times out
   */
  private suspend fun awaitConnectionStateChange(expectedState: NetworkInfo.DetailedState) {
    Log.i(TAG, "Awaiting connection state transition to $expectedState")
    withTimeout(TIMEOUT_MS) {
      suspendCancellableCoroutine<Unit> { continuation ->
        val receiver = ConnectionStateReceiver(continuation, expectedState)
        val intentFilter = IntentFilter()
        intentFilter.addAction(WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION)
        registerReceiver(receiver, intentFilter)

        // Wait for the receiver to resume the continuation.
        // On timeout, the following block is invoked.
        continuation.invokeOnCancellation { unregisterReceiver(receiver) }
      }
    }
  }

  private fun getDetailedConnectionState(intent: Intent): NetworkInfo.DetailedState? {
    val networkInfo =
      if (isSdkVersionAtLeast(Build.VERSION_CODES.TIRAMISU)) {
        intent.getParcelableExtra(WifiP2pManager.EXTRA_NETWORK_INFO, NetworkInfo::class.java)
      } else {
        // Use the deprecated method if the SDK is older than Android T
        intent.getParcelableExtra(WifiP2pManager.EXTRA_NETWORK_INFO)
      }
    if (networkInfo == null) {
      Log.e(TAG, "Connection state change event did not contain the NetworkInfo")
      return null
    }
    return networkInfo.detailedState
  }

  private fun isDisconnectedState(connectionState: NetworkInfo.DetailedState): Boolean {
    return connectionState == NetworkInfo.DetailedState.DISCONNECTED ||
      connectionState == NetworkInfo.DetailedState.FAILED ||
      connectionState == NetworkInfo.DetailedState.IDLE
  }

  /** Handle the WIFI_P2P_CONNECTION_CHANGED_ACTION event. */
  @RequiresApi(Build.VERSION_CODES.O_MR1)
  private fun handleP2pConnectionChanged(connectionState: NetworkInfo.DetailedState) {
    Log.i(TAG, "Connection state changed to $connectionState")
    if (isGroupActive && isDisconnectedState(connectionState)) {
      // Schedule the P2P state cleanup in a coroutine
      // to avoid blocking the broadcast receiver
      wifiP2pScope.launch(NonCancellable) {
        wifiP2pMutex.withLock {
          Log.i(TAG, "Entered the disconnected state $connectionState. Cleaning up...")
          cleanupP2pState()
        }
      }
    }
  }

  /** Receiver method for the requested broadcast intents. */
  @RequiresApi(Build.VERSION_CODES.O_MR1)
  override fun onReceive(context: Context, intent: Intent) {
    when (intent.action) {
      WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION -> {
        val connectionState = getDetailedConnectionState(intent)
        if (connectionState == null) return
        handleP2pConnectionChanged(connectionState)
      }
      else -> {}
    }
  }

  @RequiresPermission(
    anyOf = [Manifest.permission.NEARBY_WIFI_DEVICES, Manifest.permission.ACCESS_FINE_LOCATION]
  )
  private suspend fun awaitGroupInfo(): WifiP2pGroup? {
    Log.i(TAG, "Awaiting group information")
    if (wifiP2pManager == null) {
      Log.e(TAG, "WifiP2pManager cannot be null")
      return null
    }
    if (wifiP2pChannel == null) {
      Log.e(TAG, "P2P channel cannot be null")
      return null
    }

    return withTimeout(TIMEOUT_MS) {
      suspendCancellableCoroutine { continuation ->
        val groupInfoListener =
          object : WifiP2pManager.GroupInfoListener {
            override fun onGroupInfoAvailable(groupInfo: WifiP2pGroup?) {
              continuation.resume(groupInfo)
            }
          }
        wifiP2pManager.requestGroupInfo(wifiP2pChannel, groupInfoListener)
      }
    }
  }

  private suspend fun awaitConnectionInfo(): WifiP2pInfo? {
    Log.i(TAG, "Awaiting connection information")
    if (wifiP2pManager == null) {
      Log.e(TAG, "WifiP2pManager cannot be null")
      return null
    }
    if (wifiP2pChannel == null) {
      return null
    }

    return withTimeout(TIMEOUT_MS) {
      suspendCancellableCoroutine { continuation ->
        val connectionInfoListener =
          object : WifiP2pManager.ConnectionInfoListener {
            override fun onConnectionInfoAvailable(connectionInfo: WifiP2pInfo?) {
              continuation.resume(connectionInfo)
            }
          }
        wifiP2pManager.requestConnectionInfo(wifiP2pChannel, connectionInfoListener)
      }
    }
  }

  companion object {
    internal const val TAG = "AndroidWifiDirect"
    internal val TIMEOUT_MS: Duration = 6000.milliseconds
  }
}
