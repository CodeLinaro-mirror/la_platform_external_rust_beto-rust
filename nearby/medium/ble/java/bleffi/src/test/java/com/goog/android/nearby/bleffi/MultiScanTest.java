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

import static android.os.Looper.getMainLooper;
import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanRecord;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.shadows.ShadowBluetoothLeScanner;
import org.robolectric.shadows.ShadowBluetoothLeScanner.ScanParams;
import org.robolectric.util.ReflectionHelpers;

@RunWith(AndroidJUnit4.class)
public class MultiScanTest {

  private static final String TEST_UUID_1 = "0000fcf1-0000-1000-8000-00805f9b34fb";
  private static final String TEST_UUID_2 = "0000fcff-0000-1000-8000-00805f9b34fb";

  @Test
  public void startScanSucceed() {
    assertTrue(BleTest.initOnce(mContext));
    BleTest bleTestOne = BleTest.create();
    assertNotNull(bleTestOne);
    BleTest bleTestTwo = BleTest.create();
    assertNotNull(bleTestTwo);

    FfiScanRequest requestOne = FfiScanRequest.newBuilder().setUuid(TEST_UUID_1).build();
    long handleOne = bleTestOne.startScan(requestOne);
    FfiScanRequest requestTwo = FfiScanRequest.newBuilder().setUuid(TEST_UUID_2).build();
    long handleTwo = bleTestTwo.startScan(requestTwo);

    // ++++++++ Verify scan requests. ++++++++
    shadowOf(getMainLooper()).idle();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(mAdapter.getBluetoothLeScanner());
    List<ScanParams> activeScans = shadowBluetoothLeScanner.getActiveScans();
    assertEquals(
        Set.of(TEST_UUID_1, TEST_UUID_2), new HashSet<>(getUuidOfActiveScans(activeScans)));

    // ++++++++ Verify scan results. ++++++++
    // Format: length (type + data), type, data.
    byte[] scanRecordBytesOne =
        new byte[] {
          0x02,
          0x01,
          0x06, // Flags
          0x03,
          0x03,
          (byte) 0xf1,
          (byte) 0xfc, // first UUID
          0x05,
          0x16,
          (byte) 0xf1,
          (byte) 0xfc,
          0x01,
          0x02 // Service Data [3, 4] by first UUID
        };
    ScanResult scanResultOne = fromScanRecordBytes(scanRecordBytesOne);
    byte[] scanRecordBytesTwo =
        new byte[] {
          0x02,
          0x01,
          0x06, // Flags
          0x03,
          0x03,
          (byte) 0xff,
          (byte) 0xfc, // second UUIDs (0xfcff)
          0x05,
          0x16,
          (byte) 0xff,
          (byte) 0xfc,
          0x03,
          0x04 // Service Data by second UUID
        };
    ScanResult scanResultTwo = fromScanRecordBytes(scanRecordBytesTwo);

    Set<ScanCallback> callbacks = shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(2, callbacks.size());
    for (ScanCallback callback : callbacks) {
      // The results will be filtered in "com.goog.android.nearby.bleffi.Ble$ScanCallback".
      callback.onScanResult(ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResultOne);
      callback.onScanResult(ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResultTwo);
    }

    shadowOf(getMainLooper()).idle();
    List<FfiScanResult> results = bleTestOne.getScanResult();
    assertEquals(1, results.size());
    assertArrayEquals(new byte[] {1, 2}, results.getFirst().getData().toByteArray());
    results = bleTestTwo.getScanResult();
    assertEquals(1, results.size());
    assertArrayEquals(new byte[] {3, 4}, results.getFirst().getData().toByteArray());

    // ++++++++ Verify stop scans. ++++++++
    bleTestOne.stopScan(handleOne);
    bleTestTwo.stopScan(handleTwo);
    shadowOf(getMainLooper()).idle();
    activeScans = shadowBluetoothLeScanner.getActiveScans();
    assertTrue(activeScans.isEmpty());
  }

  private List<String> getUuidOfActiveScans(List<ScanParams> activeScans) {
    ArrayList<String> uuids = new ArrayList<String>();
    for (ScanParams params : activeScans) {
      assertEquals(1, params.scanFilters().size());
      ScanFilter filter = params.scanFilters().getFirst();
      assertNotNull(filter.getServiceUuid());
      uuids.add(filter.getServiceUuid().toString());
    }
    return uuids;
  }

  private ScanResult fromScanRecordBytes(byte[] scanRecordBytes) {
    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = mAdapter.getRemoteDevice(bleAddress);
    // Format: length (type + data), type, data.
    ScanRecord record =
        ReflectionHelpers.callStaticMethod(
            ScanRecord.class,
            "parseFromBytes",
            ReflectionHelpers.ClassParameter.from(byte[].class, scanRecordBytes));
    return new ScanResult(device, record, -50, 0);
  }

  private final Context mContext = ApplicationProvider.getApplicationContext();
  private final BluetoothAdapter mAdapter =
      mContext.getSystemService(BluetoothManager.class).getAdapter();
}
