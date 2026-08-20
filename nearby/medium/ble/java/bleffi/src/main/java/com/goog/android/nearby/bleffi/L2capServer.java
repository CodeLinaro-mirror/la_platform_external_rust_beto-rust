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

package com.goog.android.nearby.bleffi;

import android.Manifest.permission;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothServerSocket;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.RequiresPermission;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothServerSocketInterface;
import com.goog.android.nearby.bleffi.BleFfi.L2capServerInterface;
import java.io.IOException;

/** Implementation of {@link L2capServerInterface} to bridge with Android Bluetooth API. */
@Keep
public class L2capServer implements L2capServerInterface {

  private static final String TAG = "L2capServer";

  void update(BluetoothAdapter adapter) {
    this.mAdapter = adapter;
  }

  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_CONNECT)
  public BluetoothServerSocketInterface startL2capServer() {
    try {
      BluetoothServerSocket serverSocket = mAdapter.listenUsingInsecureL2capChannel();
      Log.i(
          TAG,
          "[L2CAP-DBG] startL2capServer: successfully listening on PSM = " + serverSocket.getPsm());
      return new BluetoothServerSocketImpl(serverSocket);
    } catch (IOException e) {
      Log.e(TAG, "Fail to start L2CAP server", e);
      return null;
    }
  }

  private BluetoothAdapter mAdapter;
}
