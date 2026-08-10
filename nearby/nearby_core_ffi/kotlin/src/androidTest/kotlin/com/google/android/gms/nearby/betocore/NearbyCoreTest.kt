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

package com.google.android.gms.nearby.betocore

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkRequest
import android.net.wifi.aware.DiscoverySessionCallback
import android.net.wifi.aware.PeerHandle
import android.net.wifi.aware.PublishDiscoverySession
import android.net.wifi.aware.WifiAwareManager
import android.net.wifi.aware.WifiAwareSession
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.google.android.gms.nearby.medium.wifiaware.AndroidPlatformWifiAware
import com.google.android.gms.nearby.medium.wifiaware.WifiAwarePairingConfig
import com.google.android.gms.nearby.medium.wifiaware.WifiAwarePublishConfig
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Test
import org.junit.runner.RunWith
import org.mockito.kotlin.any
import org.mockito.kotlin.anyOrNull
import org.mockito.kotlin.doAnswer
import org.mockito.kotlin.mock
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever

@RunWith(AndroidJUnit4::class)
class NearbyCoreTest {

  @Test
  fun publisher_data_path_invokes_request_network() = runBlocking {
    val context = androidx.test.core.app.ApplicationProvider.getApplicationContext<Context>()
    val wifiAwareManager = mock<WifiAwareManager>()
    val connectivityManager = mock<ConnectivityManager>()

    whenever(wifiAwareManager.isAvailable).thenReturn(true)

    val awareSession = mock<WifiAwareSession>()
    whenever(wifiAwareManager.attach(any(), anyOrNull())).doAnswer {
      val cb: android.net.wifi.aware.AttachCallback = it.getArgument(0)
      cb.onAttached(awareSession)
      null
    }

    whenever(
        connectivityManager.requestNetwork(
          any<NetworkRequest>(),
          any<ConnectivityManager.NetworkCallback>(),
          any<Int>(),
        )
      )
      .doAnswer { throw RuntimeException("NDP_REQUESTED") }

    val platform = AndroidPlatformWifiAware(context, wifiAwareManager, connectivityManager)

    val publishSession = mock<PublishDiscoverySession>()
    var discoveryCb: DiscoverySessionCallback? = null
    whenever(awareSession.publish(any(), any(), anyOrNull())).doAnswer {
      discoveryCb = it.getArgument(1)
      discoveryCb?.onPublishStarted(publishSession)
      null
    }

    whenever(publishSession.acceptPairingRequest(any(), any(), any(), any(), any())).doAnswer {
      val ph: PeerHandle = it.getArgument(1)
      discoveryCb?.onPairingSetupSucceeded(ph, "test_alias")
      null
    }

    // 1. Start publishing
    println("TEST: Calling startPublishing")
    platform.startPublishing(
      WifiAwarePublishConfig(
        serviceName = "TestService",
        serviceInfo = ByteArray(0),
        port = 1234,
        password = "test_password",
        pairingConfig =
          WifiAwarePairingConfig(
            isPairingEnabled = true,
            isPairingMatchFilterSupported = false,
            peerDeviceAlias = null,
          ),
      )
    )
    println("TEST: startPublishing completed")

    // 2. Trigger incoming connection (via pairing setup request)
    val peerHandle = mock<PeerHandle>()
    println("TEST: Calling onPairingSetupRequestReceived")
    discoveryCb?.onPairingSetupRequestReceived(peerHandle, 1)
    println("TEST: onPairingSetupRequestReceived completed")

    println("TEST: Calling incomingConnections.first")
    val phId = platform.incomingConnections().first()
    println("TEST: incomingConnections.first completed, phId=$phId")

    try {
      println("TEST: Calling establishNanDataPath")
      val unused = platform.establishNanDataPath(phId)
      println("TEST: establishNanDataPath completed unexpectedly")
    } catch (e: Exception) {
      println("TEST: Caught exception: ${e.message}")
      com.google.common.truth.Truth.assertThat(e.message).isEqualTo("NDP_REQUESTED")
    }

    verify(connectivityManager)
      .requestNetwork(any<NetworkRequest>(), any<ConnectivityManager.NetworkCallback>(), any<Int>())
  }

  @Test
  fun testIdentityManagerClientV2() = runBlocking {
    val context = androidx.test.core.app.ApplicationProvider.getApplicationContext<Context>()

    try {
      val d2dClient = NearbyCore.createD2dClient(context)
      com.google.common.truth.Truth.assertThat(d2dClient).isNotNull()

      val identityManager = d2dClient.getIdentityManagerClient()
      com.google.common.truth.Truth.assertThat(identityManager).isNotNull()

      val settings =
        com.google.android.gms.nearby.betocore.ffi.SettingsFfi(
          deviceName = "kotlin_device",
          deviceProfileUri = "",
          maxBackgroundVisibility =
            com.google.android.gms.nearby.betocore.ffi.VisibilityScopeFfi.SELF_SCOPE,
          isSavedDevicesEnabled = false,
          isBackgroundVisibilityEnabled = false,
        )
      identityManager.setSettings(settings)
    } catch (e: IllegalStateException) {
      if (e.message?.contains("already initialized") == true) {
        println("TEST: NearbyCore already initialized with V1, skipping V2 test.")
      } else {
        throw e
      }
    }
  }
}
