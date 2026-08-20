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
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.os.ParcelUuid;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.util.List;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.shadows.ShadowBluetoothLeScanner;
import org.robolectric.shadows.ShadowBluetoothLeScanner.ScanParams;

@RunWith(AndroidJUnit4.class)
public class ScanApiTest {
  private Context mContext;
  private Api mApi;

  @Before
  public void setUp() {
    mContext = ApplicationProvider.getApplicationContext();
    mApi = Api.create(mContext);
  }

  @Test
  public void getJniBleSucceed() {
    assertNotNull(mApi);
    long jniBle = mApi.getJniBle();
    assertNotEquals(0, jniBle);
  }

  @Test
  public void startAndStopScanSucceed() {
    long jniBle = mApi.getJniBle();

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    shadowOf(getMainLooper()).idle();
    List<ScanParams> activeScans = shadowBluetoothLeScanner.getActiveScans();
    assertFalse(activeScans.isEmpty());
    ScanParams firstScanParam = activeScans.get(0);
    assertEquals(2, firstScanParam.scanFilters().size());
    ParcelUuid uuid = ParcelUuid.fromString(uuidStr);
    ScanFilter filter0 = firstScanParam.scanFilters().get(0);
    assertEquals(uuid, filter0.getServiceDataUuid());
    ScanFilter filter1 = firstScanParam.scanFilters().get(1);
    assertEquals(uuid, filter1.getServiceUuid());
    assertNotNull(firstScanParam.scanSettings());
    assertEquals(ScanSettings.SCAN_MODE_BALANCED, firstScanParam.scanSettings().getScanMode());

    mApi.stopScan(scanHandle);
    shadowOf(getMainLooper()).idle();
    assertTrue(shadowBluetoothLeScanner.getActiveScans().isEmpty());
  }

  @Test
  public void verifyScanResult() {
    long jniBle = mApi.getJniBle();

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    shadowOf(getMainLooper()).idle();

    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = adapter.getRemoteDevice(bleAddress);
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
    android.bluetooth.le.ScanRecord record =
        org.robolectric.util.ReflectionHelpers.callStaticMethod(
            android.bluetooth.le.ScanRecord.class,
            "parseFromBytes",
            org.robolectric.util.ReflectionHelpers.ClassParameter.from(
                byte[].class, scanRecordBytes));
    android.bluetooth.le.ScanResult scanResult =
        new android.bluetooth.le.ScanResult(device, record, -50, 0);
    java.util.Set<android.bluetooth.le.ScanCallback> callbacks =
        shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(1, callbacks.size());
    callbacks
        .iterator()
        .next()
        .onScanResult(android.bluetooth.le.ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResult);

    shadowOf(getMainLooper()).idle();

    FfiScanResult result = mApi.pullScanResult(scanHandle);
    assertNotNull(result);
    assertEquals(bleAddress, result.getBleAddress());
    assertEquals(-50, result.getRssi());
    org.junit.Assert.assertArrayEquals(new byte[] {1, 2}, result.getData().toByteArray());

    mApi.stopScan(scanHandle);
  }

  @Test
  public void verifyScanResultFallbackLocalName() {
    long jniBle = mApi.getJniBle();

    String uuidStr = "0000fc3e-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    shadowOf(getMainLooper()).idle();

    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = adapter.getRemoteDevice(bleAddress);
    // Advertisement with Service UUID (0xfcf1) but NO Service Data.
    // Complete Local Name (0x09) contains Base64 encoded payload: "AQI=" (decodes to [1, 2])
    byte[] scanRecordBytes =
        new byte[] {
          0x02,
          0x01,
          0x06, // Flags
          0x03,
          0x03,
          (byte) 0x3e,
          (byte) 0xfc,
          // Complete List of 16-bit Service Class UUIDs (0xfc3e)
          0x05, // Length of AD: 1 byte type + 4 bytes name = 5
          0x09, // Complete Local Name
          'A',
          'Q',
          'I',
          '='
        };
    android.bluetooth.le.ScanRecord record =
        org.robolectric.util.ReflectionHelpers.callStaticMethod(
            android.bluetooth.le.ScanRecord.class,
            "parseFromBytes",
            org.robolectric.util.ReflectionHelpers.ClassParameter.from(
                byte[].class, scanRecordBytes));
    android.bluetooth.le.ScanResult scanResult =
        new android.bluetooth.le.ScanResult(device, record, -50, 0);
    java.util.Set<android.bluetooth.le.ScanCallback> callbacks =
        shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(1, callbacks.size());
    callbacks
        .iterator()
        .next()
        .onScanResult(android.bluetooth.le.ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResult);

    shadowOf(getMainLooper()).idle();

    FfiScanResult result = mApi.pullScanResult(scanHandle);
    assertNotNull(result);
    assertEquals(bleAddress, result.getBleAddress());
    assertEquals(-50, result.getRssi());
    // Decoded data should be [1, 2]
    org.junit.Assert.assertArrayEquals(new byte[] {1, 2}, result.getData().toByteArray());

    mApi.stopScan(scanHandle);
  }

  @Test
  public void verifyScanResultPrecedenceServiceData() {
    long jniBle = mApi.getJniBle();

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    shadowOf(getMainLooper()).idle();

    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = adapter.getRemoteDevice(bleAddress);
    // Advertisement with BOTH Service Data ([0x03, 0x04]) and Local Name ("AQI=" -> [0x01, 0x02])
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
          0x03,
          0x04,
          // Service Data - 16-bit UUID (0xfcf1), data [0x03, 0x04]
          0x05, // Length of AD: 1 byte type + 4 bytes name = 5
          0x09, // Complete Local Name
          'A',
          'Q',
          'I',
          '='
        };
    android.bluetooth.le.ScanRecord record =
        org.robolectric.util.ReflectionHelpers.callStaticMethod(
            android.bluetooth.le.ScanRecord.class,
            "parseFromBytes",
            org.robolectric.util.ReflectionHelpers.ClassParameter.from(
                byte[].class, scanRecordBytes));
    android.bluetooth.le.ScanResult scanResult =
        new android.bluetooth.le.ScanResult(device, record, -50, 0);
    java.util.Set<android.bluetooth.le.ScanCallback> callbacks =
        shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(1, callbacks.size());
    callbacks
        .iterator()
        .next()
        .onScanResult(android.bluetooth.le.ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResult);

    shadowOf(getMainLooper()).idle();

    FfiScanResult result = mApi.pullScanResult(scanHandle);
    assertNotNull(result);
    assertEquals(bleAddress, result.getBleAddress());
    assertEquals(-50, result.getRssi());
    // Should return Service Data [0x03, 0x04], NOT Local Name [0x01, 0x02]
    org.junit.Assert.assertArrayEquals(new byte[] {0x03, 0x04}, result.getData().toByteArray());

    mApi.stopScan(scanHandle);
  }

  @Test
  public void verifyScanResultPresentButEmptyFails() {
    long jniBle = mApi.getJniBle();

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeScanner shadowBluetoothLeScanner = shadowOf(adapter.getBluetoothLeScanner());
    shadowOf(getMainLooper()).idle();

    String bleAddress = "00:11:22:33:44:55";
    BluetoothDevice device = adapter.getRemoteDevice(bleAddress);
    // Advertisement with EMPTY Service Data (length 3, 1 byte type + 2 bytes UUID = 3)
    // and Local Name ("AQI" -> [0x01, 0x02])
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
          0x03,
          0x16,
          (byte) 0xf1,
          (byte) 0xfc,
          // Empty Service Data
          0x05, // Length of AD: 1 byte type + 4 bytes name = 5
          0x09, // Complete Local Name
          'A',
          'Q',
          'I',
          '='
        };
    android.bluetooth.le.ScanRecord record =
        org.robolectric.util.ReflectionHelpers.callStaticMethod(
            android.bluetooth.le.ScanRecord.class,
            "parseFromBytes",
            org.robolectric.util.ReflectionHelpers.ClassParameter.from(
                byte[].class, scanRecordBytes));
    android.bluetooth.le.ScanResult scanResult =
        new android.bluetooth.le.ScanResult(device, record, -50, 0);
    java.util.Set<android.bluetooth.le.ScanCallback> callbacks =
        shadowBluetoothLeScanner.getScanCallbacks();
    assertEquals(1, callbacks.size());
    callbacks
        .iterator()
        .next()
        .onScanResult(android.bluetooth.le.ScanSettings.CALLBACK_TYPE_ALL_MATCHES, scanResult);

    shadowOf(getMainLooper()).idle();

    FfiScanResult result = mApi.pullScanResult(scanHandle);
    assertNotNull(result);
    assertEquals(bleAddress, result.getBleAddress());
    assertEquals(-50, result.getRssi());
    // Should return EMPTY data, does NOT fallback to Local Name
    org.junit.Assert.assertArrayEquals(new byte[] {}, result.getData().toByteArray());

    mApi.stopScan(scanHandle);
  }

  @Test
  public void startScanFailure() {
    long jniBle = mApi.getJniBle();
    // Remove the BLE scanner to cause scan failure.
    Ble.initOnce(null);

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    FfiScanRequest request =
        FfiScanRequest.newBuilder()
            .setUuid(uuidStr)
            .setPriority(FfiScanRequest.Priority.BALANCED)
            .build();
    long scanHandle = mApi.startScan(jniBle, request);
    assertNotEquals(0, scanHandle);
  }
}
