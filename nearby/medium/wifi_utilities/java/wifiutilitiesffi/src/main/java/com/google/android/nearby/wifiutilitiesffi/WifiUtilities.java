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

import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.ScanResult;
import android.net.wifi.WifiAvailableChannel;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.net.wifi.aware.WifiAwareManager;
import android.os.Build;
import android.os.UserManager;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.Nullable;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Singleton to bridge WifiUtilitiesFfi with the Android Wi-Fi APIs. */
@Keep
public class WifiUtilities implements WifiUtilitiesFfi.WifiUtilitiesInterface {
  private static final String TAG = "WifiUtilitiesFfi";

  private final Context mContext;
  @Nullable private final WifiManager mWifiManager;
  @Nullable private final WifiAwareManager mWifiAwareManager;
  @Nullable private final UserManager mUserManager;
  private WifiUtilitiesFfi mWifiUtilitiesFfi;
  private static WifiUtilities sInstance;

  private volatile String mCurrentSsid = null;
  private volatile int mCurrentFrequency = -1;

  private WifiUtilities(Context context) {
    mContext = context.getApplicationContext();
    mWifiManager = mContext.getSystemService(WifiManager.class);
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      mWifiAwareManager = mContext.getSystemService(WifiAwareManager.class);
    } else {
      mWifiAwareManager = null;
    }
    mUserManager = mContext.getSystemService(UserManager.class);

    ConnectivityManager connectivityManager = mContext.getSystemService(ConnectivityManager.class);
    if (connectivityManager != null) {
      NetworkRequest request =
          new NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build();
      try {
        connectivityManager.registerNetworkCallback(
            request,
            new ConnectivityManager.NetworkCallback() {
              @Override
              public void onCapabilitiesChanged(
                  Network network, NetworkCapabilities networkCapabilities) {
                Object transportInfo = networkCapabilities.getTransportInfo();
                if (transportInfo instanceof WifiInfo) {
                  WifiInfo wifiInfo = (WifiInfo) transportInfo;
                  String rawSsid = wifiInfo.getSSID();
                  String ssid = null;
                  if (rawSsid != null && !rawSsid.equals(WifiManager.UNKNOWN_SSID)) {
                    ssid = rawSsid.replace("\"", "");
                  }
                  int frequency = wifiInfo.getFrequency();
                  if (frequency <= 0) {
                    frequency = -1;
                  }

                  ConnectivityManager connectivityManager =
                      mContext.getSystemService(ConnectivityManager.class);
                  String localAddress = null;
                  if (connectivityManager != null) {
                    android.net.LinkProperties linkProperties =
                        connectivityManager.getLinkProperties(network);
                    if (linkProperties != null) {
                      for (android.net.LinkAddress linkAddress :
                          linkProperties.getLinkAddresses()) {
                        java.net.InetAddress inetAddress = linkAddress.getAddress();
                        if (!inetAddress.isLoopbackAddress() && !inetAddress.isMulticastAddress()) {
                          String host = inetAddress.getHostAddress();
                          localAddress = host != null ? host.split("%")[0] : null;
                          break;
                        }
                      }
                    }
                  }
                  if (localAddress == null && mWifiManager != null) {
                    int ipInt = mWifiManager.getConnectionInfo().getIpAddress();
                    if (ipInt != 0) {
                      localAddress =
                          String.format(
                              java.util.Locale.US,
                              "%d.%d.%d.%d",
                              ipInt & 0xff,
                              ipInt >> 8 & 0xff,
                              ipInt >> 16 & 0xff,
                              ipInt >> 24 & 0xff);
                    }
                  }

                  mCurrentSsid = ssid;
                  mCurrentFrequency = frequency;
                  WifiUtilitiesFfi.onWifiInfraInfoChanged(
                      ssid != null && localAddress != null, ssid, frequency, localAddress);
                }
              }

              @Override
              public void onLost(Network network) {
                mCurrentSsid = null;
                mCurrentFrequency = -1;
                WifiUtilitiesFfi.onWifiInfraInfoChanged(false, null, -1, null);
              }
            });
      } catch (Exception e) {
        Log.e(TAG, "Failed to register network callback", e);
      }
    }
  }

  // Initialize Wi-Fi with the provided context in both Java and Rust.
  @Keep
  public static synchronized boolean initOnce(Context context) {
    if (sInstance != null) {
      Log.e(TAG, "initOnce should only be called once");
      return true;
    }
    WifiUtilities wifiUtilities = new WifiUtilities(context);
    wifiUtilities.mWifiUtilitiesFfi = new WifiUtilitiesFfi(wifiUtilities);
    sInstance = wifiUtilities;
    return wifiUtilities.mWifiUtilitiesFfi.initRust();
  }

  @Override
  public boolean isWifiEnabled() {
    if (mWifiManager == null) {
      return false;
    }
    return mWifiManager.isWifiEnabled();
  }

  @Override
  public boolean isP2pSupported() {
    if (mWifiManager == null) {
      return false;
    }
    if (!mWifiManager.isP2pSupported()) {
      return false;
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      if (mUserManager != null) {
        if (mUserManager
            .getUserRestrictions()
            .getBoolean(UserManager.DISALLOW_WIFI_DIRECT, false)) {
          return false;
        }
      }
    }
    return true;
  }

  @Override
  public boolean isAwareSupported() {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
      return false;
    }
    if (!mContext.getPackageManager().hasSystemFeature(PackageManager.FEATURE_WIFI_AWARE)) {
      return false;
    }
    if (mWifiAwareManager == null) {
      return false;
    }
    return mWifiAwareManager.isAvailable();
  }

  @Override
  public int[] getUsableChannels(int wifiManagerOpMode) {
    if (mWifiManager == null) {
      return new int[0];
    }
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
      return new int[0];
    }
    try {
      // Use WIFI_BAND_UNSPECIFIED to retrieve information for all Wi-Fi bands.
      List<WifiAvailableChannel> channels =
          mWifiManager.getUsableChannels(0 /* WIFI_BAND_UNSPECIFIED */, wifiManagerOpMode);
      if (channels == null) {
        return new int[0];
      }
      int[] frequencies = new int[channels.size()];
      for (int i = 0; i < channels.size(); i++) {
        frequencies[i] = channels.get(i).getFrequencyMhz();
      }
      return frequencies;
    } catch (IllegalArgumentException | SecurityException | UnsupportedOperationException e) {
      Log.e(TAG, "getUsableChannels encountered an error", e);
      return new int[0];
    }
  }

  @Override
  public int getConnectedApFrequency() {
    if (mCurrentFrequency != -1) {
      return mCurrentFrequency;
    }
    if (mWifiManager == null) {
      return -1;
    }
    try {
      // getConnectedInfo() is deprecated, but it is the simplest way to get the frequency of the
      // connected AP.
      @SuppressWarnings("deprecation")
      WifiInfo wifiInfo = mWifiManager.getConnectionInfo();
      if (wifiInfo == null) {
        return -1;
      }
      int frequency = wifiInfo.getFrequency();
      return frequency <= 0 ? -1 : frequency;
    } catch (SecurityException e) {
      Log.e(TAG, "getConnectedApFrequency encountered an error", e);
      return -1;
    }
  }

  @Override
  public String getConnectedApSsid() {
    if (mCurrentSsid != null) {
      return mCurrentSsid;
    }
    if (mWifiManager == null) {
      return null;
    }
    try {
      @SuppressWarnings("deprecation")
      WifiInfo wifiInfo = mWifiManager.getConnectionInfo();
      if (wifiInfo == null) {
        return null;
      }
      String rawSsid = wifiInfo.getSSID();
      if (rawSsid == null || rawSsid.equals(WifiManager.UNKNOWN_SSID)) {
        return null;
      }
      return rawSsid.replace("\"", "");
    } catch (SecurityException e) {
      Log.e(TAG, "getConnectedApSsid encountered an error", e);
      return null;
    }
  }

  @Override
  public int[] getScanFrequencies() {
    if (mWifiManager == null) {
      return new int[0];
    }
    try {
      List<ScanResult> scanResults = mWifiManager.getScanResults();
      if (scanResults == null) {
        return new int[0];
      }

      // Count the number of times each frequency appears in the scan results
      Map<Integer, Integer> freqCounts = new HashMap<>();
      for (ScanResult result : scanResults) {
        int frequency = result.frequency;
        int currentCount = freqCounts.getOrDefault(frequency, 0);
        freqCounts.put(frequency, currentCount + 1);
      }

      // Flatten the map into a 1D array in the form
      // [freq1, count1, freq2, count2, ...]
      int[] flattened = new int[freqCounts.size() * 2];
      int i = 0;
      for (Map.Entry<Integer, Integer> entry : freqCounts.entrySet()) {
        flattened[i++] = entry.getKey();
        flattened[i++] = entry.getValue();
      }
      return flattened;
    } catch (SecurityException e) {
      Log.e(TAG, "getScanFrequencies encountered an error", e);
      return new int[0];
    }
  }
}
