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

import android.content.Context;
import com.google.protobuf.InvalidProtocolBufferException;
import java.util.ArrayList;
import java.util.List;

public class BleTest implements BleFfiTest.BleFfiTestCallback {

  // Used by AOSP tests.
  public static boolean initOnce(Context context) {
    BleFfiTest.initOnce();
    return Ble.initOnce(context);
  }

  // Used by AOSP tests.
  public static BleTest create() {
    BleTest bleTest = new BleTest();
    bleTest.mBleFfiTest = new BleFfiTest(bleTest);
    return bleTest;
  }

  // Used by Google3 tests.
  public static BleTest create(Context context) {
    Ble.initOnce(context);
    BleTest bleTest = new BleTest();
    bleTest.mBleFfiTest = new BleFfiTest(bleTest);
    return bleTest;
  }

  private BleTest() {}

  @Override
  public void onScanResult(byte[] result) {
    try {
      mResults.add(FfiScanResult.parseFrom(result));
    } catch (InvalidProtocolBufferException e) {
      throw new RuntimeException(e);
    }
  }

  @Override
  public void onAdvertiseResult(byte[] result) {
    try {
      FfiAdvertiseResult ffiAdvertiseResult = FfiAdvertiseResult.parseFrom(result);
      mIsAdvertiseSucceeded =
          ffiAdvertiseResult.getErrorCode() == FfiAdvertiseResult.ErrorCode.ADVERTISE_OK;
      mAdvertiseErrorCode = ffiAdvertiseResult.getErrorCodeValue();
    } catch (InvalidProtocolBufferException e) {
      throw new RuntimeException(e);
    }
  }

  public long startScan(FfiScanRequest request) {
    return mBleFfiTest.startScan(request.toByteArray());
  }

  public void stopScan(long handle) {
    mBleFfiTest.stopScan(handle);
  }

  public long startAdvertise(FfiAdvertiseRequest request) {
    return mBleFfiTest.startAdvertise(request.toByteArray());
  }

  public long startL2capServer() {
    return mBleFfiTest.startL2capServer();
  }

  public void stopL2capServer(long handle) {
    mBleFfiTest.stopL2capServer(handle);
  }

  public void stopAdvertise(long handle) {
    mBleFfiTest.stopAdvertise(handle);
  }

  public List<FfiScanResult> getScanResult() {
    return mResults;
  }

  public boolean isAdvertiseSucceeded() {
    return mIsAdvertiseSucceeded;
  }

  public int getAdvertiseErrorCode() {
    return mAdvertiseErrorCode;
  }

  private BleFfiTest mBleFfiTest;
  private final ArrayList<FfiScanResult> mResults = new ArrayList<>();
  private boolean mIsAdvertiseSucceeded = false;
  private int mAdvertiseErrorCode = 0;
}
