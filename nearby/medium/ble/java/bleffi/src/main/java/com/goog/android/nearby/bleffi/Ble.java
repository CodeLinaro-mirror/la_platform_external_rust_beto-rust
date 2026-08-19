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
import android.bluetooth.le.AdvertisingSet;
import android.bluetooth.le.AdvertisingSetCallback;
import android.bluetooth.le.AdvertisingSetParameters;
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
import androidx.annotation.Nullable;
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
  // Initialize BleFfi and its counterpart BLE_ENV in Rust.
  // The BleFfi is owned by BLE_ENV. Both are static global objects.
  // This function needs to be called after the Rust library is loaded, and only once to create the
  // singletons in both sides.
  private Ble(BluetoothAdapter adapter) {
    this.mAdapter = adapter;
  }

  // Consolidated initialization.
  public static synchronized boolean initOnce(Context context) {
    BluetoothAdapter bluetoothAdapter = null;
    if (context != null) {
      BluetoothManager manager = context.getSystemService(BluetoothManager.class);
      if (manager != null) {
        bluetoothAdapter = manager.getAdapter();
      }
    }
    if (mBleFfi == null) {
      L2capServer l2capServer = new L2capServer();
      l2capServer.update(bluetoothAdapter);
      L2capClient l2capClient = new L2capClient();
      l2capClient.update(bluetoothAdapter);
      mBleFfi = new BleFfi(new Ble(bluetoothAdapter), l2capServer, l2capClient);
      if (!mBleFfi.initRust()) {
        return false;
      }
    } else {
      ((Ble) mBleFfi.mBle).setAdapter(bluetoothAdapter);
      ((L2capServer) mBleFfi.mL2capServer).update(bluetoothAdapter);
      ((L2capClient) mBleFfi.mL2capClient).update(bluetoothAdapter);
    }
    return true;
  }

  public synchronized void setAdapter(BluetoothAdapter adapter) {
    this.mAdapter = adapter;
  }

  // Start BLE scan. This is only called by BleFfi, which forwards BLE scan request from Rust.
  // Returns an implementation of  ScanHandleInterface when succeeded. Otherwise, returns null.
  @Keep
  @Override
  @RequiresPermission(permission.BLUETOOTH_SCAN)
  public ScanHandleInterface startScan(byte[] request, long rustCallback) {
    if (mAdapter == null) {
      Log.e(BleFfi.TAG, "BluetoothAdapter is null.");
      return null;
    }
    BluetoothLeScanner scanner = mAdapter.getBluetoothLeScanner();
    if (scanner == null) {
      Log.e(BleFfi.TAG, "BluetoothLeScanner is null.");
      return null;
    }
    try {
      FfiScanRequest scanRequest = FfiScanRequest.parseFrom(request);
      List<ScanFilter> scanFilterList = new ArrayList<>();
      String uuid = scanRequest.getUuid();
      ParcelUuid parcelUuid = parseUuid(uuid);
      List<ByteString> serviceDataList = scanRequest.getServiceDataList();
      ByteString serviceDataMask = scanRequest.getServiceDataMask();

      if (!serviceDataList.isEmpty() && !serviceDataMask.isEmpty()) {
        byte[] mask = serviceDataMask.toByteArray();
        for (ByteString serviceData : serviceDataList) {
          scanFilterList.add(
              new ScanFilter.Builder()
                  .setServiceData(parcelUuid, serviceData.toByteArray(), mask)
                  .build());
        }
      } else {
        // We create two filters to handle different advertising patterns that are common in BLE:
        // 1. Devices advertising with the service UUID in the dedicated service UUID field. This is
        // the
        //    standard way to announce a service.
        // 2. Devices advertising with service data, which also implicitly includes the service
        // UUID.
        //    This is often used to broadcast a small amount of data related to the service.
        scanFilterList.add(
            new ScanFilter.Builder().setServiceData(parcelUuid, new byte[0], new byte[0]).build());
        scanFilterList.add(new ScanFilter.Builder().setServiceUuid(parcelUuid).build());
      }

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
  public AdvertiseHandleInterface startAdvertise(byte[] request, long rustCallback) {
    if (mAdapter == null) {
      Log.e(BleFfi.TAG, "BluetoothAdapter is null.");
      return null;
    }
    BluetoothLeAdvertiser advertiser = mAdapter.getBluetoothLeAdvertiser();
    if (advertiser == null) {
      Log.e(BleFfi.TAG, "BluetoothLeAdvertiser is null.");
      return null;
    }
    try {
      FfiAdvertiseRequest advertiseRequest = FfiAdvertiseRequest.parseFrom(request);
      ParcelUuid parcelUuid = parseUuid(advertiseRequest.getUuid());

      AdvertiseData data =
          new AdvertiseData.Builder()
              .addServiceData(parcelUuid, advertiseRequest.getData().toByteArray())
              .build();

      boolean isLegacy = !advertiseRequest.getIsExtended();
      AdvertisingSetParameters parameters =
          new AdvertisingSetParameters.Builder()
              .setLegacyMode(isLegacy)
              .setConnectable(advertiseRequest.getIsConnectable())
              .setScannable(isLegacy)
              .setInterval(getExtendedInterval(advertiseRequest.getPriority()))
              .setTxPowerLevel(getTxPowerLevel(advertiseRequest.getPriority()))
              .build();

      AdvertiseCallback callback = new AdvertiseCallback(rustCallback);
      Log.i(
          BleFfi.TAG,
          "Requested BLE advertising set for UUID: "
              + advertiseRequest.getUuid()
              + ", legacy: "
              + isLegacy);
      advertiser.startAdvertisingSet(parameters, data, null, null, null, callback);
      Log.i(
          BleFfi.TAG,
          "Successfully dispatched BLE advertising set for UUID: " + advertiseRequest.getUuid());
      return new AdvertiseHandle(advertiser, callback);
    } catch (InvalidProtocolBufferException e) {
      Log.e(BleFfi.TAG, "Fail to parse advertise request from a byte array serialized by proto.");
      return null;
    } catch (Throwable e) {
      Log.e(BleFfi.TAG, "Uncaught Throwable during startAdvertise: ", e);
      return null;
    }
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

  private int getExtendedInterval(FfiAdvertiseRequest.Priority priority) {
    switch (priority) {
      case LOW_LATENCY:
        return AdvertisingSetParameters.INTERVAL_LOW;
      case BALANCED:
        return AdvertisingSetParameters.INTERVAL_MEDIUM;
      case LOW_POWER:
        return AdvertisingSetParameters.INTERVAL_HIGH;
    }
    return AdvertisingSetParameters.INTERVAL_HIGH;
  }

  private int getTxPowerLevel(FfiAdvertiseRequest.Priority priority) {
    switch (priority) {
      case LOW_LATENCY:
        return AdvertisingSetParameters.TX_POWER_HIGH;
      case BALANCED:
        return AdvertisingSetParameters.TX_POWER_MEDIUM;
      case LOW_POWER:
        return AdvertisingSetParameters.TX_POWER_LOW;
    }
    return AdvertisingSetParameters.TX_POWER_LOW;
  }

  private class ScanCallback extends android.bluetooth.le.ScanCallback {

    public ScanCallback(ParcelUuid uuid, long rustCallback) {
      mUuid = uuid;
      mRustCallback = rustCallback;
    }

    private FfiScanResult buildScanResult(
        ScanResult scanResult, ScanDataType dataType, byte[] data) {
      return FfiScanResult.newBuilder()
          .setErrorCode(ErrorCode.SCAN_OK)
          .setBleAddress(scanResult.getDevice().getAddress())
          .setRssi(scanResult.getRssi())
          .setScanDataType(dataType)
          .setData(ByteString.copyFrom(data))
          .build();
    }

    private FfiScanResult convertScanResult(ScanResult scanResult, ParcelUuid uuid) {
      ScanRecord record = scanResult.getScanRecord();
      if (record == null) {
        return null;
      }
      byte[] serviceData = record.getServiceData(uuid);
      if (serviceData != null) {
        int txPower = record.getTxPowerLevel() == Integer.MIN_VALUE ? 0 : record.getTxPowerLevel();
        return FfiScanResult.newBuilder()
            .setErrorCode(ErrorCode.SCAN_OK)
            .setBleAddress(scanResult.getDevice().getAddress())
            .setRssi(scanResult.getRssi())
            .setTxPowerLevel(txPower)
            .setScanDataType(ScanDataType.SERVICE_DATA)
            .setData(ByteString.copyFrom(serviceData))
            .build();
      }

      List<ParcelUuid> serviceUuids = record.getServiceUuids();
      if (serviceUuids == null || !serviceUuids.contains(uuid)) {
        return null;
      }

      String deviceName = record.getDeviceName();
      if (deviceName == null || deviceName.isEmpty()) {
        return null;
      }

      byte[] deviceNameBytes = deviceName.getBytes(java.nio.charset.StandardCharsets.UTF_8);
      int txPower = record.getTxPowerLevel() == Integer.MIN_VALUE ? 0 : record.getTxPowerLevel();
      return FfiScanResult.newBuilder()
          .setErrorCode(ErrorCode.SCAN_OK)
          .setBleAddress(scanResult.getDevice().getAddress())
          .setRssi(scanResult.getRssi())
          .setTxPowerLevel(txPower)
          .setScanDataType(ScanDataType.DEVICE_NAME)
          .setData(ByteString.copyFrom(deviceNameBytes))
          .build();
    }

    @Override
    public void onScanResult(int callbackType, ScanResult scanResult) {
      FfiScanResult ffiScanResult = convertScanResult(scanResult, mUuid);
      if (ffiScanResult != null) {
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

  @Keep
  private class ScanHandle implements ScanHandleInterface {
    private final BluetoothLeScanner mActiveScanner;
    private final ScanCallback mCallback;

    public ScanHandle(BluetoothLeScanner scanner, ScanCallback callback) {
      mActiveScanner = scanner;
      mCallback = callback;
    }

    @Keep
    @Override
    @RequiresPermission(permission.BLUETOOTH_SCAN)
    public void stopScan() {
      Log.i(
          BleFfi.TAG,
          "Ble$ScanHandle.stopScan() invoked from native FFI. Stopping Android BLE scanner.");
      try {
        mActiveScanner.stopScan(mCallback);
        Log.i(BleFfi.TAG, "Successfully stopped Android BLE scanner.");
      } catch (Throwable t) {
        Log.w(BleFfi.TAG, "Failed to stop scan cleanly: ", t);
      }
    }
  }

  private class AdvertiseCallback extends AdvertisingSetCallback {
    public AdvertiseCallback(long rustCallback) {
      mRustCallback = rustCallback;
    }

    @Override
    public void onAdvertisingSetStarted(AdvertisingSet advertisingSet, int txPower, int status) {
      if (status == AdvertisingSetCallback.ADVERTISE_SUCCESS) {
        Log.i(BleFfi.TAG, "BLE advertising set started successfully on radio hardware.");
        mActiveSet = advertisingSet;
        FfiAdvertiseResult result =
            FfiAdvertiseResult.newBuilder()
                .setErrorCode(FfiAdvertiseResult.ErrorCode.ADVERTISE_OK)
                .build();
        mBleFfi.onAdvertiseResult(result.toByteArray(), mRustCallback);
      } else {
        Log.e(
            BleFfi.TAG,
            "BLE advertising set start failed on radio hardware with status code: " + status);
        FfiAdvertiseResult.ErrorCode errorCode =
            FfiAdvertiseResult.ErrorCode.ADVERTISE_FAILED_INTERNAL_ERROR;
        switch (status) {
          case AdvertisingSetCallback.ADVERTISE_FAILED_ALREADY_STARTED:
            errorCode = FfiAdvertiseResult.ErrorCode.ADVERTISE_FAILED_ALREADY_STARTED;
            break;
          case AdvertisingSetCallback.ADVERTISE_FAILED_DATA_TOO_LARGE:
            errorCode = FfiAdvertiseResult.ErrorCode.ADVERTISE_FAILED_DATA_TOO_LARGE;
            break;
          case AdvertisingSetCallback.ADVERTISE_FAILED_FEATURE_UNSUPPORTED:
            errorCode = FfiAdvertiseResult.ErrorCode.ADVERTISE_FAILED_FEATURE_UNSUPPORTED;
            break;
          case AdvertisingSetCallback.ADVERTISE_FAILED_TOO_MANY_ADVERTISERS:
            errorCode = FfiAdvertiseResult.ErrorCode.ADVERTISE_FAILED_TOO_MANY_ADVERTISERS;
            break;
        }
        FfiAdvertiseResult result = FfiAdvertiseResult.newBuilder().setErrorCode(errorCode).build();
        mBleFfi.onAdvertiseResult(result.toByteArray(), mRustCallback);
      }
    }

    @Override
    public void onAdvertisingSetStopped(AdvertisingSet advertisingSet) {
      Log.i(BleFfi.TAG, "BLE advertising set stopped successfully.");
    }

    private final long mRustCallback;
    private AdvertisingSet mActiveSet;
  }

  @Keep
  private class AdvertiseHandle implements AdvertiseHandleInterface {
    private final BluetoothLeAdvertiser mActiveAdvertiser;
    private final AdvertiseCallback mCallback;

    public AdvertiseHandle(BluetoothLeAdvertiser advertiser, AdvertiseCallback callback) {
      mActiveAdvertiser = advertiser;
      mCallback = callback;
    }

    @Keep
    @Override
    @RequiresPermission(permission.BLUETOOTH_ADVERTISE)
    public void stopAdvertise() {
      Log.i(
          BleFfi.TAG,
          "Ble$AdvertiseHandle.stopAdvertise() invoked from native FFI. Stopping Android BLE"
              + " advertising set.");
      try {
        if (mCallback.mActiveSet != null) {
          mActiveAdvertiser.stopAdvertisingSet(mCallback);
          Log.i(BleFfi.TAG, "Successfully stopped Android BLE advertising set.");
        }
      } catch (Throwable t) {
        Log.w(BleFfi.TAG, "Failed to stop advertise cleanly: ", t);
      }
    }
  }

  private static BleFfi mBleFfi;
  @Nullable private BluetoothAdapter mAdapter;
}
