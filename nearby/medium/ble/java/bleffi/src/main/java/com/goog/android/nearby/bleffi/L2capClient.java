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
package com.goog.android.nearby.bleffi;

import android.Manifest.permission;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothSocket;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.RequiresPermission;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothSocketInterface;
import com.goog.android.nearby.bleffi.BleFfi.L2capClientInterface;
import java.io.IOException;

/** Implementation of {@link L2capClientInterface} to bridge with Android Bluetooth API. */
@Keep
public class L2capClient implements L2capClientInterface {
  private static final String TAG = "L2capClient";

  void update(BluetoothAdapter adapter) {
    this.mAdapter = adapter;
  }

  private BluetoothAdapter mAdapter;

  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_CONNECT)
  public BluetoothSocketInterface createL2capClientSocket(String macAddress, int psm) {
    try {
      Log.i(TAG, "[L2CAP-DBG] createL2capClientSocket: MAC = " + macAddress + ", PSM = " + psm);
      BluetoothSocket socket = mAdapter.getRemoteDevice(macAddress).createInsecureL2capChannel(psm);
      Log.i(TAG, "[L2CAP-DBG] createL2capClientSocket: successfully created socket!");
      return new BluetoothSocketImpl(socket);
    } catch (IllegalArgumentException e) {
      Log.e(TAG, "Invalid MAC address: " + macAddress, e);
      return null;
    } catch (IOException e) {
      Log.e(TAG, "Fail to create a L2CAP Bluetooth socket ", e);
      return null;
    }
  }
}
