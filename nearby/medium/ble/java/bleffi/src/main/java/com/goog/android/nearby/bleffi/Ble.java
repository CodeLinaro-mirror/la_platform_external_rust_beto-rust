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

import android.Manifest.permission;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertiseSettings;
import android.bluetooth.le.BluetoothLeAdvertiser;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanRecord;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.os.ParcelUuid;
import android.util.Log;
import androidx.annotation.Keep;
import androidx.annotation.RequiresPermission;
import com.goog.android.nearby.bleffi.BleFfi.AdvertiseHandleInterface;
import com.goog.android.nearby.bleffi.BleFfi.BleInterface;
import com.goog.android.nearby.bleffi.BleFfi.ScanHandleInterface;
import com.goog.android.nearby.bleffi.FfiScanResult.ErrorCode;
import com.goog.android.nearby.bleffi.FfiScanResult.ScanDataType;
import com.google.protobuf.ByteString;
import com.google.protobuf.InvalidProtocolBufferException;
import java.util.ArrayList;
import java.util.List;

// Singleton to bridge JNI interface BleFfi with Android BLE system API.
public class Ble implements BleInterface {

  // Initialize BLE with Context in both Java (Ble itself) and Rust.
  // The Ble object is owned by its Rust counterpart.
  // This function can only be called once from the global initialization in Java to create
  // singletons in both sides.
  // TODO(b/501131025): handle unhappy paths.
  public static synchronized boolean initOnce(Context context) {
    if (sInstance != null) {
      Log.e(BleFfi.TAG, "Ble.initOnce() should only be called once.");
      return false;
    }
    BluetoothManager manager = context.getSystemService(BluetoothManager.class);
    BluetoothAdapter bluetoothAdapter = manager.getAdapter();
    if (bluetoothAdapter == null) {
      Log.e(BleFfi.TAG, "BluetoothAdapter is null on this device.");
      return false;
    }

    Ble ble = new Ble(bluetoothAdapter);
    ble.mBleFfi =
        new BleFfi(ble, new L2capServer(bluetoothAdapter), new L2capClient(bluetoothAdapter));
    sInstance = ble;
    return ble.mBleFfi.initRust();
  }

  // Start BLE scan. This is only called by BleFfi, which forwards BLE scan request from Rust.
  // Returns an implementation of  ScanHandleInterface when succeeded. Otherwise, returns null.
  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_SCAN)
  public Object startScan(byte[] request, long rustCallback) {
    BluetoothLeScanner scanner = mAdapter.getBluetoothLeScanner();
    if (scanner == null) {
      Log.e(BleFfi.TAG, "BluetoothLeScanner is null (Bluetooth adapter off or missing permissions).");
      return null;
    }
    try {
      FfiScanRequest scanRequest = FfiScanRequest.parseFrom(request);
      List<ScanFilter> scanFilterList = new ArrayList<>();
      String uuid = scanRequest.getUuid();
      ParcelUuid parcelUuid = parseUuid(uuid);

      scanFilterList.add(
          new ScanFilter.Builder()
              .setServiceUuid(parcelUuid)
              .setServiceData(parcelUuid, new byte[] {0}, new byte[] {0})
              .build());
      ScanSettings scanSettings =
          new ScanSettings.Builder().setScanMode(getScanMode(scanRequest.getPriority())).build();
      ScanCallback scanCallback = new ScanCallback(parcelUuid, rustCallback);
      scanner.startScan(scanFilterList, scanSettings, scanCallback);
      Log.i(BleFfi.TAG, "Successfully started BLE scan for UUID: " + uuid);
      return new ScanHandle(scanner, scanCallback);
    } catch (InvalidProtocolBufferException e) {
      Log.e(BleFfi.TAG, "Fail to parse scan request from a byte array serialized by proto.");
      return null;
    } catch (Throwable e) {
      Log.e(BleFfi.TAG, "Uncaught Throwable during startScan: ", e);
      return null;
    }
  }

  // Start BLE advertisement. This is only called by BleFfi, which forwards BLE advertise request
  // from Rust.
  // Returns an implementation of  AdvertiseHandleInterface when succeeded. Otherwise, returns null.
  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_ADVERTISE)
  public Object startAdvertise(byte[] request, long rustCallback) {
    BluetoothLeAdvertiser advertiser = mAdapter.getBluetoothLeAdvertiser();
    if (advertiser == null) {
      Log.e(BleFfi.TAG, "BluetoothLeAdvertiser is null (Bluetooth adapter off or missing permissions).");
      return null;
    }
    try {
      FfiAdvertiseRequest advertiseRequest = FfiAdvertiseRequest.parseFrom(request);
      ParcelUuid parcelUuid = parseUuid(advertiseRequest.getUuid());

      AdvertiseSettings settings =
          new AdvertiseSettings.Builder()
              .setAdvertiseMode(getAdvertiseMode(advertiseRequest.getPriority()))
              .setConnectable(advertiseRequest.getIsConnectable())
              .build();

      AdvertiseData data =
          new AdvertiseData.Builder()
              .addServiceData(parcelUuid, advertiseRequest.getData().toByteArray())
              .build();

      AdvertiseCallback callback = new AdvertiseCallback(rustCallback);
      Log.i(BleFfi.TAG, "Requested BLE advertisement start for UUID: " + advertiseRequest.getUuid());
      advertiser.startAdvertising(settings, data, callback);
      Log.i(BleFfi.TAG, "Successfully dispatched BLE advertisement start for UUID: " + advertiseRequest.getUuid());
      return new AdvertiseHandle(advertiser, callback);
    } catch (InvalidProtocolBufferException e) {
      Log.e(BleFfi.TAG, "Fail to parse advertise request from a byte array serialized by proto.");
      return null;
    } catch (Throwable e) {
      Log.e(BleFfi.TAG, "Uncaught Throwable during startAdvertise: ", e);
      return null;
    }
  }

  private Ble(BluetoothAdapter adapter) {
    mAdapter = adapter;
  }

  private ParcelUuid parseUuid(String uuidStr) {
    if (uuidStr == null) {
      throw new IllegalArgumentException("UUID string cannot be null");
    }
    String cleanUuid = uuidStr.trim();
    if (cleanUuid.length() == 4) {
      // 16-bit UUID expansion to standard base Bluetooth UUID
      cleanUuid = "0000" + cleanUuid + "-0000-1000-8000-00805F9B34FB";
    } else if (cleanUuid.length() == 8) {
      // 32-bit UUID expansion to standard base Bluetooth UUID
      cleanUuid = cleanUuid + "-0000-1000-8000-00805F9B34FB";
    }
    return ParcelUuid.fromString(cleanUuid);
  }

  private int getScanMode(FfiScanRequest.Priority priority) {
    switch (priority) {
      case LOW_LATENCY:
        return ScanSettings.SCAN_MODE_LOW_LATENCY;
      case BALANCED:
        return ScanSettings.SCAN_MODE_BALANCED;
      case LOW_POWER:
        return ScanSettings.SCAN_MODE_LOW_POWER;
      case PASSIVE:
        return ScanSettings.SCAN_MODE_OPPORTUNISTIC;
    }
    return ScanSettings.SCAN_MODE_LOW_POWER;
  }

  private int getAdvertiseMode(FfiAdvertiseRequest.Priority priority) {
    switch (priority) {
      case LOW_LATENCY:
        return AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY;
      case BALANCED:
        return AdvertiseSettings.ADVERTISE_MODE_BALANCED;
      case LOW_POWER:
        return AdvertiseSettings.ADVERTISE_MODE_LOW_POWER;
    }
    return AdvertiseSettings.ADVERTISE_MODE_LOW_POWER;
  }

  private class ScanCallback extends android.bluetooth.le.ScanCallback {

    public ScanCallback(ParcelUuid uuid, long rustCallback) {
      mUuid = uuid;
      mRustCallback = rustCallback;
    }

    @Override
    public void onScanResult(int callbackType, ScanResult scanResult) {
      ScanRecord record = scanResult.getScanRecord();
      if (record == null) {
        return;
      }
      byte[] serviceData = record.getServiceData(mUuid);
      if (serviceData != null) {
        FfiScanResult ffiScanResult =
            FfiScanResult.newBuilder()
                .setErrorCode(ErrorCode.SCAN_OK)
                .setBleAddress(scanResult.getDevice().getAddress())
                .setRssi(scanResult.getRssi())
                .setScanDataType(ScanDataType.SERVICE_DATA)
                .setData(ByteString.copyFrom(serviceData))
                .build();
        mBleFfi.onScanResult(ffiScanResult.toByteArray(), mRustCallback);
      }
    }

    @Override
    public void onScanFailed(int errorCode) {
      FfiScanResult ffiScanResult =
          FfiScanResult.newBuilder().setErrorCode(ErrorCode.forNumber(errorCode)).build();
      mBleFfi.onScanResult(ffiScanResult.toByteArray(), mRustCallback);
    }

    private final ParcelUuid mUuid;
    private final long mRustCallback;
  }

  private class ScanHandle implements ScanHandleInterface {
    private final BluetoothLeScanner mActiveScanner;
    private final ScanCallback mCallback;

    public ScanHandle(BluetoothLeScanner scanner, ScanCallback callback) {
      mActiveScanner = scanner;
      mCallback = callback;
    }

    @Override
    @RequiresPermission(permission.BLUETOOTH_SCAN)
    public void stopScan() {
      try {
        mActiveScanner.stopScan(mCallback);
      } catch (Throwable t) {
        Log.w(BleFfi.TAG, "Failed to stop scan cleanly: ", t);
      }
    }
  }

  private class AdvertiseCallback extends android.bluetooth.le.AdvertiseCallback {

    public AdvertiseCallback(long rustCallback) {
      mRustCallback = rustCallback;
    }

    @Override
    public void onStartSuccess(AdvertiseSettings settingsInEffect) {
      Log.i(BleFfi.TAG, "BLE advertisement started successfully on radio hardware.");
      FfiAdvertiseResult result =
          FfiAdvertiseResult.newBuilder()
              .setErrorCode(FfiAdvertiseResult.ErrorCode.ADVERTISE_OK)
              .build();
      mBleFfi.onAdvertiseResult(result.toByteArray(), mRustCallback);
    }

    @Override
    public void onStartFailure(int errorCode) {
      Log.e(BleFfi.TAG, "BLE advertisement start failed on radio hardware with error code: " + errorCode);
      if (errorCode == ADVERTISE_FAILED_DATA_TOO_LARGE) {
        Log.e(BleFfi.TAG, "Payload size exceeds legacy LE advertising limit (31 bytes total including flags). Configure short Server Info or dynamic non-connectable flags.");
      }
      FfiAdvertiseResult result =
          FfiAdvertiseResult.newBuilder()
              .setErrorCode(FfiAdvertiseResult.ErrorCode.forNumber(errorCode))
              .build();
      mBleFfi.onAdvertiseResult(result.toByteArray(), mRustCallback);
    }

    private final long mRustCallback;
  }

  private class AdvertiseHandle implements AdvertiseHandleInterface {
    private final BluetoothLeAdvertiser mActiveAdvertiser;
    private final AdvertiseCallback mCallback;

    public AdvertiseHandle(BluetoothLeAdvertiser advertiser, AdvertiseCallback callback) {
      mActiveAdvertiser = advertiser;
      mCallback = callback;
    }

    @Override
    @RequiresPermission(permission.BLUETOOTH_ADVERTISE)
    public void stopAdvertise() {
      try {
        mActiveAdvertiser.stopAdvertising(mCallback);
      } catch (Throwable t) {
        Log.w(BleFfi.TAG, "Failed to stop advertise cleanly: ", t);
      }
    }
  }

  private BleFfi mBleFfi;
  private final BluetoothAdapter mAdapter;
  private static Ble sInstance;
}
