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

import java.nio.ByteBuffer;

// Defines FFI interfaces to Rust test codes, which calls Rust BLE API.
// To generate the header:
//   javac -h . BleFfiTest.java
// To get method signatures:
//   javac BleFfiTest.java && javap -s BleFfiTest.class
public class BleFfiTest {

  // This can only be called once.
  public static void initOnce() {
    // This will load the native ble lib as well, which is dependence of ble_est.
    System.loadLibrary("ble_test");
  }

  public interface BleFfiTestCallback {

    void onScanResult(byte[] result);

    void onAdvertiseResult(byte[] result);
  }

  public BleFfiTest(BleFfiTestCallback callback) {
    mCallback = callback;
  }

  public native long startScan(byte[] request);

  public native void stopScan(long handle);

  public native long startAdvertise(byte[] request);

  public native void stopAdvertise(long handle);

  public native long startL2capServer();

  public native void stopL2capServer(long handle);

  public native long createL2capClientSocket(String macAddress, int psm);

  public native boolean connect(long socketHandle);

  public native Object getServerSocket(long serverHandle);

  public native Object getSocket(long socketHandle);

  public native long accept(long serverHandle);

  // Read data from socket into dataBuffer.
  // Return the number of bytes read.
  // Return -1 for reaching the end of data.
  // Return -2 for error.
  public native int L2capRead(long socketHandle, ByteBuffer dataBuffer);

  public native void write(long socketHandle, byte[] data);

  public native void closeSocket(long socketHandle);

  //  descriptor: ([B)V
  public void onScanResult(byte[] result) {
    mCallback.onScanResult(result);
  }

  //  descriptor: ([B)V
  public void onAdvertiseResult(byte[] result) {
    mCallback.onAdvertiseResult(result);
  }

  private final BleFfiTestCallback mCallback;
}
