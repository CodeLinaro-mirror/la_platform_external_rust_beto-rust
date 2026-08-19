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

import static org.junit.Assert.assertTrue;

public class ApiFfi {
  static {
    // This will load the Rust native ble lib as well, which is a dependence of ble_test.
    System.loadLibrary("ble_test");
    // Initialize both Rust and Java sides.
    // Each test case need to make sure Ble.initOnce() is called to set the Context.
    assertTrue(Ble.initOnce(null));
  }

  public native long getJniBle();

  public native long startScan(long jniBle, byte[] request);

  public native byte[] pullScanResult(long scanHandle);

  public native void stopScan(long scanHandle);

  public native long startAdvertise(long jniBle, byte[] request);

  public native void stopAdvertise(long advertiseHandle);

  public native long startL2capListening(long jniBle);

  public native void stopL2capListening(long serverHandle);

  public native long pullIncomingConnection(long serverHandle);

  public native Object getServerSocket(long serverHandle);

  public native byte[] readConnection(long connHandle, int len);

  public native boolean writeConnection(long connHandle, byte[] data);

  public native void closeConnection(long connHandle);

  public native int getServerPsm(long serverHandle);

  public native long connectToBleL2capServer(long jniBle, String macAddress, int psm);

  public native Object getConnectionSocket(long connHandle);
}
