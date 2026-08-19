/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package com.google.android.nearby.wifidirectffi;

import androidx.annotation.Keep;
import androidx.annotation.Nullable;

/** WifiDirectFfi bridges the JNI interface between Rust and Java for Wi-Fi Direct. */
@Keep
class WifiDirectFfi {
  private final WifiDirectInterface mWifiDirect;

  WifiDirectFfi(WifiDirectInterface wifiDirect) {
    this.mWifiDirect = wifiDirect;
  }

  @Keep
  interface WifiDirectInterface {
    /**
     * Creates a new Wi-Fi Direct group. If frequencyMhz is set to -1, the frequency will be
     * auto-selected by WifiP2pManager. Returns serialized `FfiWifiDirectGroupCreateResult` proto
     * bytes, or null on failure.
     */
    @Nullable
    byte[] createGroup(String ssid, String passphrase, int frequencyMhz);

    /**
     * Connects to an existing Wi-Fi Direct group. Returns serialized
     * `FfiWifiDirectClientNetworkInfo` proto bytes, or null on failure.
     */
    @Nullable
    byte[] connectToGroup(String ssid, String passphrase, int frequencyMhz);

    /**
     * Removes an active Wi-Fi Direct group identified by the groupToken. Returns true if the group
     * was removed successfully, false otherwise.
     */
    boolean removeGroup(int groupToken);

    /** Cleans up the ongoing connection attempt. */
    void cleanupConnectionAttempt();
  }

  // Called by Java to register the JNI objects with Rust.
  @Keep
  native boolean initRust();

  // Called by Rust
  @Nullable
  public byte[] createGroup(String ssid, String passphrase, int frequencyMhz) {
    return mWifiDirect.createGroup(ssid, passphrase, frequencyMhz);
  }

  @Nullable
  public byte[] connectToGroup(String ssid, String passphrase, int frequencyMhz) {
    return mWifiDirect.connectToGroup(ssid, passphrase, frequencyMhz);
  }

  public boolean removeGroup(int groupToken) {
    return mWifiDirect.removeGroup(groupToken);
  }

  public void cleanupConnectionAttempt() {
    mWifiDirect.cleanupConnectionAttempt();
  }
}
