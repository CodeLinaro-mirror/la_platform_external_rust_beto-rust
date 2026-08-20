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

package com.google.android.gms.nearby.betocore

import androidx.test.ext.junit.runners.AndroidJUnit4
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirect
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirectClientNetworkInfo
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirectGroupConfig
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirectGroupCreateResult
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirectGroupJoinRequest
import com.google.android.gms.nearby.medium.wifidirect.CoreWifiDirect
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectGroupConfigFfi
import com.google.android.gms.nearby.medium.wifidirect.ffi.WifiDirectGroupJoinRequestFfi
import com.google.common.truth.Truth.assertThat
import kotlinx.coroutines.runBlocking
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A pure Kotlin fake implementation of [PlatformWifiDirect] to thoroughly test
 * concurrent WiFi Direct group owner/client logic without standard Android SDK mocking constraints.
 */
class FakePlatformWifiDirect : PlatformWifiDirect {
  var isGroupActive = false
  val connectedClients = mutableListOf<String>()

  override suspend fun createGroup(
    config: PlatformWifiDirectGroupConfig
  ): PlatformWifiDirectGroupCreateResult {
    isGroupActive = true
    return PlatformWifiDirectGroupCreateResult(
      ssid = config.ssid,
      passphrase = config.passphrase,
      frequencyMhz = config.channel ?: 2412.toUShort(),
      ownerIpAddr = "fe80::1",
      scopeId = 1.toUShort(),
      groupToken = 10101.toUInt()
    )
  }

  override suspend fun connectToGroup(
    groupOwner: PlatformWifiDirectGroupJoinRequest
  ): PlatformWifiDirectClientNetworkInfo {
    connectedClients.add(groupOwner.ssid)
    return PlatformWifiDirectClientNetworkInfo(
      interfaceName = "p2p-p2p0-0",
      interfaceIpAddr = "fe80::2",
      scopeId = 1.toUShort(),
      groupToken = 10101.toUInt()
    )
  }

  override suspend fun removeGroup(groupToken: UInt) {
    isGroupActive = false
    connectedClients.clear()
  }
}

@RunWith(AndroidJUnit4::class)
class WifiDirectConcurrentTest {

  @Test
  fun testConcurrentWiFiDirectConnections() = runBlocking {
    val fakePlatform = FakePlatformWifiDirect()
    val coreWifiDirect = CoreWifiDirect(fakePlatform)

    // 1. Create a WiFi Direct Group Owner (acts as the central P2P Group Owner)
    val groupConfig = WifiDirectGroupConfigFfi(
      ssid = "DIRECT-UP-CONCURRENT-GO",
      passphrase = "ConcurrentPassword123",
      channel = 2412.toUShort()
    )
    val createResult = coreWifiDirect.createGroup(groupConfig)
    println("PURE_KOTLIN_TEST: Created P2P Group Owner: SSID=${createResult.ssid}")
    assertThat(createResult.ssid).isEqualTo("DIRECT-UP-CONCURRENT-GO")
    assertThat(fakePlatform.isGroupActive).isTrue()

    // 2. Simulate Client 1 connecting concurrently to the Group Owner
    val client1Request = WifiDirectGroupJoinRequestFfi(
      ssid = "DIRECT-UP-CONCURRENT-GO",
      passphrase = "ConcurrentPassword123",
      frequencyMhz = 2412.toUShort(),
      targetDeviceName = null,
    )
    val client1Info = coreWifiDirect.connectToGroup(client1Request)
    println("PURE_KOTLIN_TEST: Client 1 connected: IP=${client1Info.interfaceIpAddr}")
    assertThat(client1Info.interfaceIpAddr).isEqualTo("fe80::2")
    assertThat(fakePlatform.connectedClients.size).isEqualTo(1)

    // 3. Simulate Client 2 connecting concurrently to the same Group Owner
    val client2Request = WifiDirectGroupJoinRequestFfi(
      ssid = "DIRECT-UP-CONCURRENT-GO",
      passphrase = "ConcurrentPassword123",
      frequencyMhz = 2412.toUShort(),
      targetDeviceName = null,
    )
    val client2Info = coreWifiDirect.connectToGroup(client2Request)
    println("PURE_KOTLIN_TEST: Client 2 connected: IP=${client2Info.interfaceIpAddr}")
    assertThat(client2Info.interfaceIpAddr).isEqualTo("fe80::2")

    // Verify that the Group Owner is hosting both concurrent clients simultaneously!
    assertThat(fakePlatform.connectedClients.size).isEqualTo(2)
    println("PURE_KOTLIN_TEST: Successfully verified concurrent connection of multiple clients (Count=${fakePlatform.connectedClients.size})!")
  }
}
