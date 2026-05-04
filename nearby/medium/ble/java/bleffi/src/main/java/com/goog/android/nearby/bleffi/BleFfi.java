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

import androidx.annotation.Keep;
import java.nio.ByteBuffer;

// BLE FFI interface.
// BleFfi works together with Ble to bridge JNI interface between Rust and Java.
// This class can only be initialized by Ble.initOnce().
// <p>
// To generate JNI header, run
//    javac -h . BleFfi.java
// To get method signatures:
//    javac BleFfi.java && javap -s BleFfi.class
@Keep
class BleFfi {

  public static final String TAG = "BleFfi";

  // Defines how a BLE scan can be stopped.
  public interface ScanHandleInterface {

    // =========== FFI functions called by Rust =================//
    void stopScan();
  }

  // Defines how a BLE advertisement can be stopped.
  public interface AdvertiseHandleInterface {

    // =========== FFI functions called by Rust =================//
    void stopAdvertise();
  }

  interface BleInterface {

    // Defines how a BLE scan can be started.
    Object startScan(byte[] request, long callback);

    // Defines how a BLE advertisement can be started.
    Object startAdvertise(byte[] request, long callback);
  }

  // Define the Bluetooth socket interface to read from and write to data to the remote peer.
  public interface BluetoothSocketInterface {
    // Connect to the server. Return true when success. Otherwise, return false.
    // Only used by the client.
    boolean connect();

    void close();

    // Reads data from socket into the dataBuffer.
    // Return the number of read bytes. Return -1 for the end. Return -2 for error.
    int read(ByteBuffer dataBuffer);

    boolean write(byte[] data);
  }

  // Defines how a BLE L2CAP server to accept a connection and stop the server.
  // Both will be called from the Rust side.
  public interface BluetoothServerSocketInterface {
    // =========== FFI functions called by Rust =================//
    BluetoothSocketInterface accept();

    void close();
  }

  public interface L2capServerInterface {
    BluetoothServerSocketInterface startL2capServer();
  }

  public interface L2capClientInterface {
    BluetoothSocketInterface createL2capClientSocket(String macAddress, int psm);
  }

  BleFfi(BleInterface ble, L2capServerInterface l2capServer, L2capClientInterface l2capClient) {
    this.mBle = ble;
    this.mL2capServer = l2capServer;
    this.mL2capClient = l2capClient;
  }

  // ============  FFI functions implemented by Rust. ==============//
  // These functions are provided by Rust BLE library ble::platofrm::asop.
  // The Rust library will be linked to its caller and loaded by Java together with the caller.
  // In the test case, BleFfiTest will load all Rust libraries including the BLE.
  @Keep
  native boolean initRust();

  // Notify Rust with a scan result.
  @Keep
  native void onScanResult(byte[] result, long callback);

  // Notify Rust with an advertise result.
  @Keep
  native void onAdvertiseResult(byte[] result, long callback);

  // =========== FFI functions called by Rust =================//
  // NOTE: These methods explicitly return java.lang.Object polymorphically instead of specific
  // Handle interfaces (ScanHandleInterface / AdvertiseHandleInterface).
  // This is critical to bypass Android ART Mainline ClassLoader visibility boundaries. When native
  // OS worker threads attached to the JVM via JNI execute call_method(), Android assigns them the base
  // System ClassLoader context. If the method descriptor signature string encodes custom APEX types
  // unknown to the base system path, method ID lookups throw NoClassDefFoundError crashes.
  // Returning Object allows safe method resolution while preserving underlying handle lifecycles.

  // Called by Rust to start a BLE scan.
  @Keep
  public synchronized Object startScan(byte[] request, long callback) {
    return mBle.startScan(request, callback);
  }

  // Called by Rust to start a BLE advertisement.
  @Keep
  public synchronized Object startAdvertise(byte[] request, long callback) {
    return mBle.startAdvertise(request, callback);
  }

  // called by Rust to start a L2CAP server.
  @Keep
  public synchronized BluetoothServerSocketInterface startL2capServer() {
    return mL2capServer.startL2capServer();
  }

  @Keep
  public synchronized BluetoothSocketInterface createL2capClientSocket(String macAddress, int psm) {
    return mL2capClient.createL2capClientSocket(macAddress, psm);
  }

  private final BleInterface mBle;
  private final L2capServerInterface mL2capServer;
  private final L2capClientInterface mL2capClient;
}
