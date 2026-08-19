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
package com.google.android.nearby.wifiutilitiesffi;

import androidx.annotation.Keep;

// Wi-Fi Utilities FFI interface.
// WifiUtilitiesFfi bridges the JNI interface between Rust and Java.
@Keep
class WifiUtilitiesFfi {
  private final WifiUtilitiesInterface mWifiUtilities;

  WifiUtilitiesFfi(WifiUtilitiesInterface wifiUtilities) {
    this.mWifiUtilities = wifiUtilities;
  }

  @Keep
  interface WifiUtilitiesInterface {
    /** Retrieves whether Wi-Fi is enabled. */
    boolean isWifiEnabled();

    /** Retrieves whether P2P is supported. */
    boolean isP2pSupported();

    /** Retrieves whether Wi-Fi Aware is supported. */
    boolean isAwareSupported();

    /** Retrieves the list of available frequencies for the specified Wi-Fi operation mode. */
    int[] getUsableChannels(int wifiManagerOpMode);

    /**
     * Get the frequency of the currently connected Wi-Fi access point. Returns the frequency in
     * MHz, or -1 if not connected.
     */
    int getConnectedApFrequency();

    /** Get the SSID of the currently connected Wi-Fi access point, or null if not connected. */
    String getConnectedApSsid();

    /**
     * Retrieves the frequencies found in the most recent Wi-Fi scan. Returns a flattened array of
     * key-value pairs: [freq1, count1, freq2, count2, ...] where even indices are frequencies and
     * odd indices are the number APs operating on that frequency.
     */
    int[] getScanFrequencies();
  }

  // ============  FFI functions implemented by Rust. ==============//
  // Called by Java to register the JNI objects with Rust.
  @Keep
  native boolean initRust();

  @Keep
  static native void onWifiInfraInfoChanged(
      boolean connected, String ssid, int frequency, String localAddress);

  // ============  FFI functions implemented by Java. ==============//
  public boolean isWifiEnabled() {
    return mWifiUtilities.isWifiEnabled();
  }

  public boolean isP2pSupported() {
    return mWifiUtilities.isP2pSupported();
  }

  public boolean isAwareSupported() {
    return mWifiUtilities.isAwareSupported();
  }

  public int[] getUsableChannels(int wifiManagerOpMode) {
    return mWifiUtilities.getUsableChannels(wifiManagerOpMode);
  }

  public int getConnectedApFrequency() {
    return mWifiUtilities.getConnectedApFrequency();
  }

  public String getConnectedApSsid() {
    return mWifiUtilities.getConnectedApSsid();
  }

  public int[] getScanFrequencies() {
    return mWifiUtilities.getScanFrequencies();
  }
}
