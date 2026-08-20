/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * you may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.medium.wifiutilities

/** Observer interface for Wi-Fi infrastructure information changes. */
interface WifiInfoObserver {
  /**
   * Called when the Wi-Fi infrastructure information (SSID, frequency, and local IP address)
   * changes.
   *
   * @param ssid The SSID of the connected access point, or null if not connected.
   * @param frequency The frequency of the connected access point, or null if not connected.
   * @param localAddress The local IP address of the connected network, or null if not connected.
   */
  fun onWifiInfoChanged(ssid: String?, frequency: UInt?, localAddress: String?)
}

/**
 * Platform-specific interface for Wi-Fi utility operations.
 *
 * This interface defines operations related to Wi-Fi state, P2P, and Aware (NAN) capabilities, as
 * well as retrieving channel information.
 */
interface PlatformWifi {
  /** Returns true if Wi-Fi is enabled. */
  fun isWifiEnabled(): Boolean

  /** Returns true if Wi-Fi Direct (P2P) is supported and available. */
  fun isP2pSupported(): Boolean

  /**
   * Returns true if Wi-Fi Aware (NAN) is supported and available. According to the specification,
   * this refers to whether R4 is supported.
   */
  fun isAwareSupported(): Boolean

  /**
   * Returns a list of usable frequencies for the given operation mode. Throws [NotAvailable] if the
   * operation is not supported.
   */
  fun getUsableChannels(wifiManagerOpMode: Int): List<UInt>

  /** Returns the frequency of the currently connected access point, or null if not connected. */
  fun getConnectedApFrequency(): UInt?

  /** Returns the SSID of the currently connected access point, or null if not connected. */
  fun getConnectedApSsid(): String?

  /** Subscribes to changes in the connected Wi-Fi infrastructure information. */
  fun subscribeWifiInfraInfo(callback: WifiInfoObserver)

  /** Unsubscribes from changes in the connected Wi-Fi infrastructure information. */
  fun unsubscribeWifiInfraInfo(callback: WifiInfoObserver)

  /**
   * Retrieves the frequencies found in the most recent Wi-Fi scan, represented as a map of
   * <frequency, number of APs operating on that frequency>. Throws [NotAvailable] if the operation
   * is not supported.
   */
  fun getScanFrequencies(): Map<UInt, UInt>
}
