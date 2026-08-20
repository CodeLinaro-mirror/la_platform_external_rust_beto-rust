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

public class Api {
  public static synchronized Api create(Context context) {
    Api api = new Api(new ApiFfi());
    Ble.initOnce(context);
    return api;
  }

  public long getJniBle() {
    return mApiFfi.getJniBle();
  }

  public long startScan(long jniBle, FfiScanRequest request) {
    return mApiFfi.startScan(jniBle, request.toByteArray());
  }

  public FfiScanResult pullScanResult(long scanHandle) {
    byte[] bytes = mApiFfi.pullScanResult(scanHandle);
    if (bytes == null || bytes.length == 0) {
      return null;
    }
    try {
      return FfiScanResult.parseFrom(bytes);
    } catch (Exception e) {
      return null;
    }
  }

  public void stopScan(long scanHandle) {
    mApiFfi.stopScan(scanHandle);
  }

  public long startAdvertise(long jniBle, FfiAdvertiseRequest request) {
    return mApiFfi.startAdvertise(jniBle, request.toByteArray());
  }

  public void stopAdvertise(long advertiseHandle) {
    mApiFfi.stopAdvertise(advertiseHandle);
  }

  public long startL2capListening(long jniBle) {
    return mApiFfi.startL2capListening(jniBle);
  }

  public void stopL2capListening(long serverHandle) {
    mApiFfi.stopL2capListening(serverHandle);
  }

  public long pullIncomingConnection(long serverHandle) {
    return mApiFfi.pullIncomingConnection(serverHandle);
  }

  public Object getServerSocket(long serverHandle) {
    return mApiFfi.getServerSocket(serverHandle);
  }

  public byte[] readConnection(long connHandle, int len) {
    return mApiFfi.readConnection(connHandle, len);
  }

  public boolean writeConnection(long connHandle, byte[] data) {
    return mApiFfi.writeConnection(connHandle, data);
  }

  public void closeConnection(long connHandle) {
    mApiFfi.closeConnection(connHandle);
  }

  public int getServerPsm(long serverHandle) {
    return mApiFfi.getServerPsm(serverHandle);
  }

  public long connectToBleL2capServer(long jniBle, String macAddress, int psm) {
    return mApiFfi.connectToBleL2capServer(jniBle, macAddress, psm);
  }

  public Object getConnectionSocket(long connHandle) {
    return mApiFfi.getConnectionSocket(connHandle);
  }

  private Api(ApiFfi apiFfi) {
    mApiFfi = apiFfi;
  }

  private final ApiFfi mApiFfi;
}
