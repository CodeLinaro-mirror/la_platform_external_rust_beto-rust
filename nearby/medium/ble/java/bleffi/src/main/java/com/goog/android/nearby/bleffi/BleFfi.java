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

// BLE FFI interface.
// BleFfi works together with Ble to bridge JNI interface between Rust and Java.
// This class can only be initialized by Ble.initOnce().
// <p>
// To generate JNI header, run
//    javac -h . BleFfi.java
// To get method signatures:
//    javac BleFfi.java && javap -s BleFfi.class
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
    ScanHandleInterface startScan(byte[] request, long callback);

    // Defines how a BLE advertisement can be started.
    AdvertiseHandleInterface startAdvertise(byte[] request, long callback);
  }

  BleFfi(BleInterface ble) {
    this.mBle = ble;
  }

  // ============  FFI functions implemented by Rust. ==============//
  // These functions are provided by Rust BLE library ble::platofrm::asop.
  // The Rust library will be linked to its caller and loaded by Java together with the caller.
  // In the test case, BleFfiTest will load all Rust libraries including the BLE.
  native boolean initRust();

  // Notify Rust with a scan result.
  native void onScanResult(byte[] result, long callback);

  // Notify Rust with an advertise result.
  native void onAdvertiseResult(byte[] result, long callback);

  // =========== FFI functions called by Rust =================//
  // Called by Rust to start a BLE scan.
  public synchronized ScanHandleInterface startScan(byte[] request, long callback) {
    return mBle.startScan(request, callback);
  }

  // Called by Rust to start a BLE advertisement.
  public synchronized AdvertiseHandleInterface startAdvertise(byte[] request, long callback) {
    return mBle.startAdvertise(request, callback);
  }

  private final BleInterface mBle;
}
