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

import static java.util.concurrent.TimeUnit.MILLISECONDS;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.NetworkInfo;
import android.net.wifi.p2p.WifiP2pConfig;
import android.net.wifi.p2p.WifiP2pGroup;
import android.net.wifi.p2p.WifiP2pInfo;
import android.net.wifi.p2p.WifiP2pManager;
import android.os.Build;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.Nullable;
import androidx.annotation.RequiresApi;
import com.google.common.base.Splitter;
import com.google.common.collect.Iterables;
import com.google.errorprone.annotations.CanIgnoreReturnValue;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.Enumeration;
import java.util.Objects;
import java.util.concurrent.CountDownLatch;

/** Singleton to bridge WifiDirectFfi with the Android Wi-Fi P2P APIs. */
@SuppressWarnings("NonFinalStaticField")
@Keep
public class WifiDirect implements WifiDirectFfi.WifiDirectInterface {
  private static final String TAG = "WifiDirectFfi";
  private static final long TIMEOUT_MS = 6000;

  private final Context mContext;
  private final WifiP2pManager mWifiP2pManager;
  private WifiP2pManager.Channel mWifiP2pChannel;
  private WifiDirectFfi mWifiDirectFfi;
  private static WifiDirect sInstance;

  private boolean mIsGroupActive = false;
  private int mActiveGroupHash = 0;

  /**
   * Functional interface representing a Wi-Fi P2P async operation that accepts an ActionListener.
   */
  @FunctionalInterface
  private interface WifiP2pAction {
    void execute(WifiP2pManager.ActionListener listener);
  }

  /** Information returned by awaitConnectionState. */
  private static class ConnectionStateResult {
    // Whether the connection state changed to the expected state.
    final boolean reachedExpectedState;
    // Group and P2P info are only retrieved when the connection state is CONNECTED. These will be
    // null otherwise.
    final WifiP2pGroup p2pGroup;
    final WifiP2pInfo p2pInfo;

    ConnectionStateResult(
        boolean reachedExpectedState, WifiP2pGroup p2pGroup, WifiP2pInfo p2pInfo) {
      this.reachedExpectedState = reachedExpectedState;
      this.p2pGroup = p2pGroup;
      this.p2pInfo = p2pInfo;
    }
  }

  private WifiDirect(Context context) {
    mContext = context.getApplicationContext();
    mWifiP2pManager = (WifiP2pManager) mContext.getSystemService(Context.WIFI_P2P_SERVICE);
  }

  /** Initialize Wi-Fi Direct with the provided context. */
  @Keep
  public static synchronized boolean initOnce(Context context) {
    if (sInstance != null) {
      Log.e(TAG, "initOnce should only be called once");
      return true;
    }
    WifiDirect wifiDirect = new WifiDirect(context);
    wifiDirect.mWifiDirectFfi = new WifiDirectFfi(wifiDirect);
    sInstance = wifiDirect;
    return wifiDirect.mWifiDirectFfi.initRust();
  }

  private boolean initializeP2pChannel() {
    if (mWifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available");
      return false;
    }
    if (mWifiP2pChannel != null) {
      return true;
    }
    mWifiP2pChannel = mWifiP2pManager.initialize(mContext, mContext.getMainLooper(), null);
    if (mWifiP2pChannel == null) {
      Log.e(TAG, "Unable to retrieve channel");
      return false;
    }
    return true;
  }

  @Nullable
  private static WifiP2pConfig createP2pConfig(
      String ssid, String passphrase, int frequencyMhz, int band) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
      Log.e(TAG, "WifiP2pConfig builder requires Android Q+");
      return null;
    }
    try {
      WifiP2pConfig.Builder builder =
          new WifiP2pConfig.Builder().setNetworkName(ssid).setPassphrase(passphrase);
      if (frequencyMhz > 0) {
        builder.setGroupOperatingFrequency(frequencyMhz);
      } else if (band > 0) {
        builder = builder.setGroupOperatingBand(band);
      }
      return builder.build();
    } catch (IllegalArgumentException | IllegalStateException e) {
      Log.e(TAG, "Failed to create WifiP2pConfig", e);
      return null;
    }
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  private static int getBandFromFrequency(int frequencyMhz) {
    if (frequencyMhz >= 2412 && frequencyMhz <= 2484) {
      return WifiP2pConfig.GROUP_OWNER_BAND_2GHZ;
    } else if (frequencyMhz >= 5180 && frequencyMhz <= 5885) {
      return WifiP2pConfig.GROUP_OWNER_BAND_5GHZ;
    }
    return -1;
  }

  @Override
  @Nullable
  public synchronized byte[] createGroup(String ssid, String passphrase, int frequencyMhz) {
    Log.i(TAG, "Request to create group on frequency " + frequencyMhz);

    if (mIsGroupActive) {
      Log.e(TAG, "Unable to create group, since a group is already active");
      return null;
    }

    if (!initializeP2pChannel()) {
      Log.e(TAG, "P2P channel could not be initialized");
      return null;
    }

    // If the caller provided a specific frequency, we should be able to retrieve the
    // corresponding band.
    boolean frequencyProvided = frequencyMhz > 0;
    int band = getBandFromFrequency(frequencyMhz);
    if (frequencyProvided && band <= 0) {
      Log.e(TAG, "Unable to retrieve band from frequency");
      return null;
    }

    if (frequencyProvided) {
      Log.i(TAG, "Attempting to create group using frequency " + frequencyMhz);
      WifiP2pConfig configWithFrequency = createP2pConfig(ssid, passphrase, frequencyMhz, 0);
      if (configWithFrequency == null) {
        return null;
      }
      byte[] result = tryCreateGroup(configWithFrequency);
      if (result != null) {
        return result;
      }
      Log.i(TAG, "Creation attempt with frequency failed, cancelling connection");
      cleanupConnectionAttempt();
    }

    if (frequencyProvided) {
      Log.i(TAG, "Attempting to create group using band " + band);
      WifiP2pConfig configWithBand = createP2pConfig(ssid, passphrase, 0, band);
      if (configWithBand == null) {
        return null;
      }
      byte[] result = tryCreateGroup(configWithBand);
      if (result != null) {
        return result;
      }
      Log.i(TAG, "Creation attempt with band failed, cancelling connection");
      cleanupConnectionAttempt();
    }

    Log.i(TAG, "Attempting to create group without frequency or band");
    WifiP2pConfig autoselectConfig = createP2pConfig(ssid, passphrase, 0, 0);
    if (autoselectConfig == null) {
      return null;
    }
    return tryCreateGroup(autoselectConfig);
  }

  private static class IpAddrAndScopeId {
    final String ip;
    final int scopeId;

    IpAddrAndScopeId(String ip, int scopeId) {
      this.ip = ip;
      this.scopeId = scopeId;
    }
  }

  @Nullable
  private Inet6Address getLinkLocalIpv6Addr(String ifaceName) {
    try {
      NetworkInterface networkInterface = NetworkInterface.getByName(ifaceName);
      if (networkInterface == null) {
        Log.e(TAG, "Unable to get network interface");
        return null;
      }
      Enumeration<InetAddress> addresses = networkInterface.getInetAddresses();
      while (addresses.hasMoreElements()) {
        InetAddress addr = addresses.nextElement();
        if (addr instanceof Inet6Address inet6Address && addr.isLinkLocalAddress()) {
          Log.i(TAG, "Successfully retrieved link-local IPv6 address for interface " + ifaceName);
          return inet6Address;
        }
      }
      Log.e(TAG, "Unable to get link-local IPv6 address");
    } catch (Exception e) {
      Log.e(TAG, "Exception getting network interface", e);
    }
    return null;
  }

  @Nullable
  private IpAddrAndScopeId getLinkLocalIpAddrAndScopeId(
      @Nullable String ifaceName, @Nullable InetAddress fallbackAddress) {
    try {
      Inet6Address ipv6Addr = null;
      if (ifaceName != null && !ifaceName.isEmpty()) {
        for (int i = 0; i < 5; i++) {
          Log.i(TAG, "Attempting to retrieve link-local IPv6 address, attempt " + i);
          ipv6Addr = getLinkLocalIpv6Addr(ifaceName);
          if (ipv6Addr != null) {
            break;
          }
          if (i < 4) {
            // Wait 200ms between attempts.
            // Skip after the last attempt to avoid unnecessary delay.
            try {
              Thread.sleep(200);
            } catch (InterruptedException e) {
              Thread.currentThread().interrupt();
              break;
            }
          }
        }
      }

      String ip = null;
      int scopeId = 0;
      if (ipv6Addr != null) {
        Log.i(TAG, "Using link-local IPv6 address");
        String host = ipv6Addr.getHostAddress();
        // Remove the scope ID/interface suffix from the IP address if present.
        ip = host != null ? Iterables.get(Splitter.on('%').split(host), 0) : null;
        scopeId = ipv6Addr.getScopeId();
      } else if (fallbackAddress != null) {
        Log.i(TAG, "Using fallback address, is IPv6: " + (fallbackAddress instanceof Inet6Address));
        String host = fallbackAddress.getHostAddress();
        // Remove the scope ID/interface suffix from the fallback address if present.
        ip = host != null ? Iterables.get(Splitter.on('%').split(host), 0) : null;
        if (fallbackAddress instanceof Inet6Address inet6Address) {
          scopeId = inet6Address.getScopeId();
        }
      } else {
        Log.i(TAG, "No IP address was found");
      }

      if (ip == null) {
        return null;
      }
      return new IpAddrAndScopeId(ip, scopeId);
    } catch (Exception e) {
      Log.e(TAG, "Error getting IP address", e);
    }
    return null;
  }

  @Nullable
  private byte[] tryCreateGroup(WifiP2pConfig config) {
    // Trigger createGroup and await the ActionListener callback.
    boolean operationStarted =
        awaitActionListener(
            listener -> mWifiP2pManager.createGroup(mWifiP2pChannel, config, listener));

    if (!operationStarted) {
      Log.e(TAG, "Failed to trigger P2P group creation");
      return null;
    }

    // Await the connection state change to CONNECTED. This will also return the group and P2P info
    // which are needed to construct the result proto.
    ConnectionStateResult result = awaitConnectionState(NetworkInfo.DetailedState.CONNECTED);
    if (!result.reachedExpectedState) {
      Log.e(TAG, "Failed to wait for connected state");
      return null;
    }

    if (result.p2pGroup == null || result.p2pInfo == null) {
      Log.e(TAG, "Group or P2P info are null");
      return null;
    }

    IpAddrAndScopeId ipAddrAndScopeId =
        getLinkLocalIpAddrAndScopeId(
            result.p2pGroup.getInterface(), result.p2pInfo.groupOwnerAddress);
    if (ipAddrAndScopeId == null) {
      Log.e(TAG, "Unable to retrieve IP address");
      return null;
    }

    mIsGroupActive = true;
    mActiveGroupHash =
        Objects.hash(result.p2pGroup.getNetworkName(), result.p2pGroup.getPassphrase());
    FfiWifiDirectGroupCreateResult resultProto =
        FfiWifiDirectGroupCreateResult.newBuilder()
            .setSsid(result.p2pGroup.getNetworkName())
            .setPassphrase(result.p2pGroup.getPassphrase())
            .setFrequencyMhz(result.p2pGroup.getFrequency())
            .setOwnerIpAddr(ipAddrAndScopeId.ip)
            .setScopeId(ipAddrAndScopeId.scopeId)
            .setGroupToken(mActiveGroupHash)
            .build();
    Log.i(TAG, "Group was created successfully");
    return resultProto.toByteArray();
  }

  @Override
  @Nullable
  public synchronized byte[] connectToGroup(String ssid, String passphrase, int frequencyMhz) {
    Log.i(TAG, "Request to connect to group on frequency " + frequencyMhz);

    if (mIsGroupActive) {
      Log.e(TAG, "Unable to connect to group, since a group is already active");
      return null;
    }

    if (!initializeP2pChannel()) {
      Log.e(TAG, "P2P channel could not be initialized");
      return null;
    }

    int band = getBandFromFrequency(frequencyMhz);
    if (band <= 0) {
      Log.e(TAG, "Unable to retrieve band from frequency");
      return null;
    }

    Log.i(TAG, "Attempting to connect to group using frequency " + frequencyMhz);
    WifiP2pConfig configWithFrequency = createP2pConfig(ssid, passphrase, frequencyMhz, 0);
    if (configWithFrequency == null) {
      return null;
    }
    byte[] result = tryConnectToGroup(configWithFrequency);
    if (result != null) {
      return result;
    }
    Log.i(TAG, "Creation attempt with frequency failed, cancelling connection");
    cleanupConnectionAttempt();

    Log.i(TAG, "Attempting to connect to group using band " + band);
    WifiP2pConfig configWithBand = createP2pConfig(ssid, passphrase, 0, band);
    if (configWithBand == null) {
      return null;
    }
    result = tryConnectToGroup(configWithBand);
    if (result != null) {
      return result;
    }
    Log.i(TAG, "Creation attempt with band failed, cancelling connection");
    cleanupConnectionAttempt();

    Log.i(TAG, "Attempting to connect to group without frequency or band");
    WifiP2pConfig autoselectConfig = createP2pConfig(ssid, passphrase, 0, 0);
    if (autoselectConfig == null) {
      return null;
    }
    return tryConnectToGroup(autoselectConfig);
  }

  @Nullable
  private byte[] tryConnectToGroup(WifiP2pConfig config) {
    // Trigger connect and await the ActionListener callback.
    boolean operationStarted =
        awaitActionListener(listener -> mWifiP2pManager.connect(mWifiP2pChannel, config, listener));

    if (!operationStarted) {
      Log.e(TAG, "Failed to trigger P2P connect");
      return null;
    }

    // Await the connection state change to CONNECTED. This will also return the group info.
    ConnectionStateResult result = awaitConnectionState(NetworkInfo.DetailedState.CONNECTED);
    if (!result.reachedExpectedState) {
      Log.e(TAG, "Failed to wait for connected state");
      return null;
    }
    if (result.p2pGroup == null) {
      Log.e(TAG, "Group is null");
      return null;
    }

    String ifaceName = result.p2pGroup.getInterface();
    if (ifaceName == null || ifaceName.isEmpty()) {
      Log.e(TAG, "Unable to retrieve interface name");
      return null;
    }

    IpAddrAndScopeId ipAddrAndScopeId = getLinkLocalIpAddrAndScopeId(ifaceName, null);
    if (ipAddrAndScopeId == null) {
      Log.e(TAG, "Unable to find link-local IPv6 address");
      return null;
    }

    mIsGroupActive = true;
    mActiveGroupHash =
        Objects.hash(result.p2pGroup.getNetworkName(), result.p2pGroup.getPassphrase());

    FfiWifiDirectClientNetworkInfo resultProto =
        FfiWifiDirectClientNetworkInfo.newBuilder()
            .setInterfaceName(ifaceName)
            .setInterfaceIpAddr(ipAddrAndScopeId.ip)
            .setScopeId(ipAddrAndScopeId.scopeId)
            .setGroupToken(mActiveGroupHash)
            .build();
    Log.i(TAG, "Group was joined successfully");
    return resultProto.toByteArray();
  }

  @Override
  public synchronized boolean removeGroup(int groupToken) {
    Log.i(TAG, "Request to remove group for groupToken: " + groupToken);

    if (mWifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available");
      return false;
    }

    if (mWifiP2pChannel == null) {
      Log.e(TAG, "WifiP2pManager channel is not active");
      return false;
    }

    if (!mIsGroupActive) {
      Log.e(TAG, "No group is currently active");
      return true;
    }

    if (groupToken != mActiveGroupHash) {
      Log.e(TAG, "Token does not belong to the active group");
      return false;
    }

    try {
      // Trigger removeGroup and await the ActionListener callback.
      boolean operationStarted =
          awaitActionListener(listener -> mWifiP2pManager.removeGroup(mWifiP2pChannel, listener));

      if (!operationStarted) {
        Log.e(TAG, "Failed to trigger P2P removeGroup");
        return false;
      }

      // Await the connection state change to DISCONNECTED.
      ConnectionStateResult result = awaitConnectionState(NetworkInfo.DetailedState.DISCONNECTED);
      if (!result.reachedExpectedState) {
        Log.e(TAG, "Failed to wait for disconnected state");
        return false;
      }

      Log.i(TAG, "Group was removed successfully");
      return true;
    } finally {
      // Always cleanup the P2P state, even if the removeGroup operation failed.
      cleanupP2pState();
    }
  }

  @Override
  public synchronized void cleanupConnectionAttempt() {
    Log.i(TAG, "Cleaning up the connection attempt");

    if (mWifiP2pManager == null) {
      Log.i(TAG, "WifiP2pManager is not available");
      return;
    }

    WifiP2pManager.Channel channel = mWifiP2pChannel;
    if (channel == null) {
      Log.e(TAG, "WifiP2pManager channel is not active");
      return;
    }

    // Note that cancelConnect may log a failure if the group was already set up.
    // This warning is safe to ignore.
    Log.i(TAG, "Calling cancelConnect");
    awaitActionListener(listener -> mWifiP2pManager.cancelConnect(channel, listener));

    Log.i(TAG, "Calling removeGroup");
    awaitActionListener(listener -> mWifiP2pManager.removeGroup(mWifiP2pChannel, listener));

    cleanupP2pState();
  }

  private void cleanupP2pState() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1 && mWifiP2pChannel != null) {
      mWifiP2pChannel.close();
    }
    mWifiP2pChannel = null;
    mIsGroupActive = false;
    mActiveGroupHash = 0;
    Log.i(TAG, "P2P state was cleaned up");
  }

  // Different types of exceptions can be thrown by the WifiP2pManager actions. We want to catch
  // them all to avoid crashing the app.
  @CanIgnoreReturnValue
  @SuppressWarnings("CatchingUnchecked")
  private boolean awaitActionListener(WifiP2pAction action) {
    final CountDownLatch latch = new CountDownLatch(1);
    final boolean[] success = new boolean[1];

    try {
      Log.i(TAG, "Executing WifiP2pManager action");
      action.execute(
          new WifiP2pManager.ActionListener() {
            @Override
            public void onSuccess() {
              Log.i(TAG, "ActionListener onSuccess");
              success[0] = true;
              latch.countDown();
            }

            @Override
            public void onFailure(int reason) {
              Log.e(TAG, "ActionListener onFailure: " + reason);
              success[0] = false;
              latch.countDown();
            }
          });
    } catch (Exception e) {
      Log.e(TAG, "Failed to execute ActionListener action", e);
      return false;
    }

    try {
      if (!latch.await(TIMEOUT_MS, MILLISECONDS)) {
        Log.e(TAG, "ActionListener timed out");
        return false;
      }
    } catch (InterruptedException e) {
      Log.e(TAG, "ActionListener interrupted", e);
      // Restore the interrupted status flag to preserve the cancellation signal.
      Thread.currentThread().interrupt();
      return false;
    }
    return success[0];
  }

  private ConnectionStateResult awaitConnectionState(NetworkInfo.DetailedState expectedState) {
    final CountDownLatch latch = new CountDownLatch(1);
    final boolean[] success = new boolean[1];
    final WifiP2pGroup[] p2pGroup = new WifiP2pGroup[1];
    final WifiP2pInfo[] p2pInfo = new WifiP2pInfo[1];

    BroadcastReceiver receiver =
        new BroadcastReceiver() {
          @Override
          public void onReceive(Context context, Intent intent) {
            if (intent.getAction() == null
                || !intent.getAction().equals(WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION)) {
              return;
            }
            NetworkInfo networkInfo = intent.getParcelableExtra(WifiP2pManager.EXTRA_NETWORK_INFO);
            if (networkInfo == null) {
              return;
            }
            Log.i(TAG, "Connection state changed to " + networkInfo.getDetailedState());
            if (networkInfo.getDetailedState() == expectedState) {
              success[0] = true;
              // Expecting to receive the group and P2P info when the connection state changes to
              // CONNECTED. These may be null for any other state changes.
              p2pGroup[0] = intent.getParcelableExtra(WifiP2pManager.EXTRA_WIFI_P2P_GROUP);
              p2pInfo[0] = intent.getParcelableExtra(WifiP2pManager.EXTRA_WIFI_P2P_INFO);
              latch.countDown();
            } else if (networkInfo.getDetailedState() == NetworkInfo.DetailedState.FAILED) {
              success[0] = false;
              latch.countDown();
            }
          }
        };

    IntentFilter filter = new IntentFilter(WifiP2pManager.WIFI_P2P_CONNECTION_CHANGED_ACTION);
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      mContext.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
    } else {
      // This is not expected to be called on older versions of Android.
      Log.e(TAG, "Unable to register receiver for older Android version");
      return new ConnectionStateResult(false, null, null);
    }

    try {
      Log.i(TAG, "Awaiting connection state change to " + expectedState);
      if (!latch.await(TIMEOUT_MS, MILLISECONDS)) {
        Log.e(TAG, "Timed out waiting for connection state");
        return new ConnectionStateResult(false, null, null);
      }
    } catch (InterruptedException e) {
      Log.e(TAG, "Interrupted waiting for connection state", e);
      // Restore the interrupted status flag to preserve the cancellation signal.
      Thread.currentThread().interrupt();
      return new ConnectionStateResult(false, null, null);
    } finally {
      try {
        mContext.unregisterReceiver(receiver);
      } catch (IllegalArgumentException e) {
        Log.e(TAG, "Receiver not registered", e);
      }
    }

    return new ConnectionStateResult(success[0], p2pGroup[0], p2pInfo[0]);
  }
}
