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

import android.bluetooth.BluetoothSocket;
import android.util.Log;
import androidx.annotation.Keep;
import com.goog.android.nearby.bleffi.BleFfi.BluetoothSocketInterface;
import java.io.IOException;
import java.nio.ByteBuffer;

@Keep
class BluetoothSocketImpl implements BluetoothSocketInterface {
  private static final String TAG = "BluetoothSocketImpl";
  final BluetoothSocket mSocket;

  BluetoothSocketImpl(BluetoothSocket socket) throws IOException {
    this.mSocket = socket;
  }

  @Keep
  @Override
  public boolean connect() {
    try {
      Log.i(
          TAG,
          "[L2CAP-DBG] connect: initiating connection to "
              + mSocket.getRemoteDevice().getAddress());
      mSocket.connect();
      Log.i(TAG, "[L2CAP-DBG] connect: successfully connected!");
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
      Log.i(TAG, "[L2CAP-DBG] closing L2CAP socket");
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

  @Keep
  @Override
  public boolean flush() {
    return true;
  }
}
