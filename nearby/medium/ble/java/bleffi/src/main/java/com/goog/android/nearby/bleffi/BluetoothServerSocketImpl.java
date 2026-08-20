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

import android.bluetooth.BluetoothServerSocket;
import android.bluetooth.BluetoothSocket;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.VisibleForTesting;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothServerSocketInterface;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothSocketInterface;
import java.io.IOException;

@Keep
class BluetoothServerSocketImpl implements BluetoothServerSocketInterface {
  private static final String TAG = "BluetoothServerSocketImpl";
  @VisibleForTesting final BluetoothServerSocket mServerSocket;

  BluetoothServerSocketImpl(BluetoothServerSocket serverSocket) {
    this.mServerSocket = serverSocket;
  }

  @Keep
  @Override
  public BluetoothSocketInterface accept() {
    try {
      BluetoothSocket socket = mServerSocket.accept();
      Log.i(
          TAG,
          "[L2CAP-DBG] accept: received incoming L2CAP connection from "
              + socket.getRemoteDevice().getAddress());
      return new BluetoothSocketImpl(socket);
    } catch (IOException e) {
      Log.e(TAG, "Fail to accept a connection", e);
      return null;
    }
  }

  @Keep
  @Override
  public int getPsm() {
    return mServerSocket.getPsm();
  }

  @Keep
  @Override
  public void close() {
    try {
      Log.i(TAG, "[L2CAP-DBG] closing L2CAP server socket");
      mServerSocket.close();
    } catch (IOException e) {
      Log.e(TAG, "Fail to close L2CAP server socket", e);
    }
  }
}
