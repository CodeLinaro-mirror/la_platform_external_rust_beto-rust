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
import android.bluetooth.BluetoothServerSocket;
import android.bluetooth.BluetoothSocket;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.RequiresPermission;
import androidx.annotation.VisibleForTesting;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothServerSocketInterface;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothSocketInterface;
import com.goog.android.nearby.bleffi.BleFfi.L2capServerInterface;
import java.io.IOException;
import java.nio.ByteBuffer;

/** Implementation of {@link L2capServerInterface} to bridge with Android Bluetooth API. */
@Keep
public class L2capServer implements L2capServerInterface {

  private static final String TAG = "L2capServer";

  public L2capServer(BluetoothAdapter adapter) {
    this.mAdapter = adapter;
  }

  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_CONNECT)
  public BluetoothServerSocketInterface startL2capServer() {
    try {
      BluetoothServerSocket serverSocket = mAdapter.listenUsingInsecureL2capChannel();
      return new BluetoothServerSocketImpl(serverSocket);
    } catch (IOException e) {
      Log.e(TAG, "Fail to start L2CAP server", e);
      return null;
    }
  }

  @Keep
  static class BluetoothServerSocketImpl implements BluetoothServerSocketInterface {
    @VisibleForTesting final BluetoothServerSocket mServerSocket;

    BluetoothServerSocketImpl(BluetoothServerSocket serverSocket) {
      this.mServerSocket = serverSocket;
    }

    @Keep
    @Override
    public BluetoothSocketInterface accept() {
      try {
        BluetoothSocket socket = mServerSocket.accept();
        return new BluetoothSocketImpl(socket);
      } catch (IOException e) {
        Log.e(TAG, "Fail to accept a connection", e);
        return null;
      }
    }

    @Keep
    @Override
    public void close() {
      try {
        mServerSocket.close();
      } catch (IOException e) {
        Log.e(TAG, "Fail to close L2CAP server socket", e);
      }
    }
  }

  @Keep
  static class BluetoothSocketImpl implements BluetoothSocketInterface {
    final BluetoothSocket mSocket;

    BluetoothSocketImpl(BluetoothSocket socket) throws IOException {
      this.mSocket = socket;
    }

    @Keep
    @Override
    public boolean connect() {
      try {
        mSocket.connect();
        return true;
      } catch (IOException e) {
        Log.e(TAG, "Fail to connect socket", e);
        return false;
      }
    }

    @Keep
    @Override
    public void close() {
      try {
        mSocket.close();
      } catch (IOException e) {
        Log.e(TAG, "Fail to close socket", e);
      }
    }

    @Keep
    @Override
    public int read(ByteBuffer dataBuffer) {
      try {
        byte[] buffer = new byte[dataBuffer.remaining()];
        int bytes = mSocket.getInputStream().read(buffer);
        if (bytes > 0) {
          dataBuffer.put(buffer, 0, bytes);
        }
        return bytes;
      } catch (IOException e) {
        Log.e(TAG, "Fail to read from socket", e);
        return -2;
      }
    }

    @Keep
    @Override
    public boolean write(byte[] data) {
      try {
        mSocket.getOutputStream().write(data);
        return true;
      } catch (IOException e) {
        Log.e(TAG, "Fail to write to socket", e);
        return false;
      }
    }
  }

  private final BluetoothAdapter mAdapter;
}
