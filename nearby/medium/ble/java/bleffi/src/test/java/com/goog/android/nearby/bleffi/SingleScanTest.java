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
import static org.junit.Assert.assertFalse;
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
import android.os.ParcelUuid;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import com.goog.android.nearby.bleffi.FfiScanRequest.Priority;
import java.util.List;
import java.util.Set;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.shadows.ShadowBluetoothLeScanner;
import org.robolectric.shadows.ShadowBluetoothLeScanner.ScanParams;
import org.robolectric.util.ReflectionHelpers;

@RunWith(AndroidJUnit4.class)
public class SingleScanTest {

  private static final String TEST_UUID = "0000fcf1-0000-1000-8000-00805f9b34fb";

  @Test
  public void startScanSucceed() {
    Context context = ApplicationProvider.getApplicationContext();
    BluetoothAdapter adapter = context.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    BleTest bleTest = BleTest.create(context);
    assertNotNull(bleTest);

    FfiScanRequest request =
        FfiScanRequest.newBuilder().setUuid(TEST_UUID).setPriority(Priority.LOW_LATENCY).build();
    long handle = bleTest.startScan(request);

    shadowOf(getMainLooper()).idle();
    List<ScanParams> activeScans = shadowBluetoothLeScanner.getActiveScans();
    assertFalse(activeScans.isEmpty());
    ScanParams firstScanParam = activeScans.get(0);
    assertEquals(2, firstScanParam.scanFilters().size());
    ParcelUuid uuid = ParcelUuid.fromString(TEST_UUID);
    ScanFilter filter0 = firstScanParam.scanFilters().get(0);
    assertEquals(uuid, filter0.getServiceDataUuid());
    ScanFilter filter1 = firstScanParam.scanFilters().get(1);
    assertEquals(uuid, filter1.getServiceUuid());
    assertNotNull(firstScanParam.scanSettings());
    assertEquals(ScanSettings.SCAN_MODE_LOW_LATENCY, firstScanParam.scanSettings().getScanMode());

    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = adapter.getRemoteDevice(bleAddress);
    // Format: length (type + data), type, data.
    byte[] scanRecordBytes =
        new byte[] {
          0x02,
          0x01,
          0x06, // Flags
          0x03,
          0x03,
          (byte) 0xf1,
          (byte) 0xfc,
          // Complete List of 16-bit Service Class UUIDs (0xfcf1)
          0x05,
          0x16,
          (byte) 0xf1,
          (byte) 0xfc,
          0x01,
          0x02
          // Service Data - 16-bit UUID (0xfcf1), data [0x01, 0x02]
        };
    ScanRecord record =
        ReflectionHelpers.callStaticMethod(
            ScanRecord.class,
            "parseFromBytes",
            ReflectionHelpers.ClassParameter.from(byte[].class, scanRecordBytes));
    ScanResult scanResult = new ScanResult(device, record, -50, 0);
    Set<ScanCallback> callbacks = shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(1, callbacks.size());
    List.copyOf(callbacks)
        .getFirst()
        .onScanResult(ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResult);
    shadowOf(getMainLooper()).idle();
    List<FfiScanResult> results = bleTest.getScanResult();
    assertEquals(1, results.size());
    assertEquals(bleAddress, results.getFirst().getBleAddress());
    assertEquals(-50, results.getFirst().getRssi());
    assertArrayEquals(new byte[] {1, 2}, results.getFirst().getData().toByteArray());

    bleTest.stopScan(handle);
    shadowOf(getMainLooper()).idle();
    activeScans = shadowBluetoothLeScanner.getActiveScans();
    assertTrue(activeScans.isEmpty());
  }
}
