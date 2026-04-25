/*
 * Copyright 2023 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package com.google.ambient.bluetooth_advertiser_tool;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertisingSet;
import android.bluetooth.le.AdvertisingSetCallback;
import android.bluetooth.le.AdvertisingSetParameters;
import android.bluetooth.le.BluetoothLeAdvertiser;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanRecord;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.os.ParcelUuid;
import android.util.Log;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.rule.GrantPermissionRule;
import com.google.android.mobly.snippet.Snippet;
import com.google.android.mobly.snippet.rpc.Rpc;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;
import org.junit.Rule;

/**
 * The Mobly snippet working behind-the-scenes to fulfill all of your bluetooth advertising demands.
 */
public class BluetoothSnippet implements Snippet {
  private static final String TAG = "BluetoothSnippet";

  @Rule
  public GrantPermissionRule grantLocation =
      GrantPermissionRule.grant(android.Manifest.permission.ACCESS_FINE_LOCATION);

  @Rpc(
      description =
          "Scans for advertisements with the given service UUID. If successful"
              + " returns just their base-64-encoded payloads under 'payloads'. If unsuccessful, "
              + " returns a 'failure_reason' mapping to a singleton list with an error message ")
  public Map<String, List<String>> scanForAdvertisements(
      String parcelUUIDString, int timeoutMillis) {
    BluetoothAdapter adapter = getBluetoothAdapter();

    ParcelUuid parcelUUID = ParcelUuid.fromString(parcelUUIDString);

    BluetoothLeScanner bluetoothScanner = adapter.getBluetoothLeScanner();

    ScanSettings scanSettings =
        new ScanSettings.Builder()
            .setCallbackType(ScanSettings.CALLBACK_TYPE_ALL_MATCHES)
            .setLegacy(false)
            .setNumOfMatches(ScanSettings.MATCH_NUM_ONE_ADVERTISEMENT)
            .setMatchMode(ScanSettings.MATCH_MODE_AGGRESSIVE)
            .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
            .setPhy(ScanSettings.PHY_LE_ALL_SUPPORTED)
            .setReportDelay(0)
            .build();

    ScanFilter scanFilter =
        new ScanFilter.Builder()
            // Init empty data/mask arrays to match any Service Data with this UUID
            .setServiceData(parcelUUID, new byte[0], new byte[0])
            .build();
    List<ScanFilter> scanFilterList = new ArrayList<>();
    scanFilterList.add(scanFilter);

    // Fine that this isn't concurrency-safe, since we should
    // only have one scan failure coming our way
    List<String> maybeFailureReason = new ArrayList<>();

    List<String> payloads = Collections.synchronizedList(new ArrayList<>());

    ScanCallback scanCallback =
        new ScanCallback() {
          @Override
          public void onScanResult(int callbackType, ScanResult scanResult) {
            super.onScanResult(callbackType, scanResult);

            if (callbackType != ScanSettings.CALLBACK_TYPE_ALL_MATCHES) {
              return;
            }

            ScanRecord scanRecord = scanResult.getScanRecord();

            if (scanRecord == null) {
              Log.d(TAG, "scanRecord is null");
              return;
            }

            byte[] serviceData = scanRecord.getServiceData(parcelUUID);

            if (serviceData == null) {
              Log.d(TAG, "serviceData is null");
              return;
            }

            byte[] base64EncodedBytes = Base64.getEncoder().encode(serviceData);
            String base64EncodedServiceData =
                new String(base64EncodedBytes, StandardCharsets.UTF_8);
            payloads.add(base64EncodedServiceData);
          }

          @Override
          public void onScanFailed(int errorCode) {
            super.onScanFailed(errorCode);
            String failureReason = null;
            switch (errorCode) {
              case ScanCallback.SCAN_FAILED_ALREADY_STARTED:
                failureReason = "Scan with the same settings already initiated";
                break;
              case ScanCallback.SCAN_FAILED_INTERNAL_ERROR:
                failureReason = "Scan failed due to an internal error";
                break;
              default:
                failureReason = "Scan failed for an unknown reason, error code: " + errorCode;
                break;
            }
            maybeFailureReason.add(failureReason);
          }
        };
    // Start scanning
    bluetoothScanner.startScan(scanFilterList, scanSettings, scanCallback);

    // Block for the specified time-out, waiting for results to come in
    try {
      Thread.sleep(timeoutMillis);
    } catch (Exception e) {
      maybeFailureReason.clear();
      maybeFailureReason.add(e.getMessage());
    }

    // Stop scanning
    bluetoothScanner.stopScan(scanCallback);

    // Collate our results
    HashMap<String, List<String>> result = new HashMap<>();
    if (maybeFailureReason.isEmpty()) {
      result.put("payloads", payloads);
    } else {
      result.put("failure_reason", maybeFailureReason);
    }
    return result;
  }

  @Rpc(
      description =
          "Broadcasts the base-64-encoded bytes represented by the string base64ServiceData over"
              + " bluetooth for timeoutMillis milliseconds under the service UUID parcelUUIDString."
              + " The advertisement will be an extended advertisement if 'extended' is set, or"
              + " otherwise a legacy adv. If the operation was successful, this method will return"
              + " the empty string, and will otherwise contain a failure message")
  public String broadcastAdvertisement(
      boolean extended, String parcelUUIDString, String base64ServiceData, int timeoutMillis) {
    byte[] serviceDataBase64Bytes = base64ServiceData.getBytes(StandardCharsets.UTF_8);
    byte[] serviceData = null;
    try {
      serviceData = Base64.getDecoder().decode(serviceDataBase64Bytes);
    } catch (IllegalArgumentException e) {
      return e.getMessage();
    }

    BluetoothAdapter adapter = getBluetoothAdapter();

    ParcelUuid parcelUUID = ParcelUuid.fromString(parcelUUIDString);
    AdvertiseData advertiseData =
        new AdvertiseData.Builder()
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .addServiceData(parcelUUID, serviceData)
            .build();

    BluetoothLeAdvertiser advertiser = adapter.getBluetoothLeAdvertiser();

    AdvertisingSetParameters.Builder advertisingSetParametersBuilder =
        new AdvertisingSetParameters.Builder()
            .setInterval(AdvertisingSetParameters.INTERVAL_LOW)
            .setTxPowerLevel(AdvertisingSetParameters.TX_POWER_HIGH)
            .setConnectable(false);
    if (!extended) {
      advertisingSetParametersBuilder.setLegacyMode(true).setScannable(true);
    }
    AdvertisingSetParameters advertisingSetParameters = advertisingSetParametersBuilder.build();

    List<String> errors = Collections.synchronizedList(new ArrayList<>());

    Consumer<Integer> statusConsumer =
        (status) -> {
          String error = null;
          switch (status) {
            case AdvertisingSetCallback.ADVERTISE_FAILED_ALREADY_STARTED:
              error = "Failed to start advertising, since advertising is already started";
              break;
            case AdvertisingSetCallback.ADVERTISE_FAILED_DATA_TOO_LARGE:
              error = "Failed to start advertising - payload is too large";
              break;
            case AdvertisingSetCallback.ADVERTISE_FAILED_FEATURE_UNSUPPORTED:
              error = "Failed to start advertising - a requested feature is unavailable";
              break;
            case AdvertisingSetCallback.ADVERTISE_FAILED_TOO_MANY_ADVERTISERS:
              error = "Failed to start advertising - no more advertising slots!";
              break;
            case AdvertisingSetCallback.ADVERTISE_SUCCESS:
              break;
            default:
              error = "Failed to start advertising - an unknown error has occurred";
              break;
          }
          if (error != null) {
            errors.add(error);
          }
        };

    AdvertisingSetCallback advertisingSetCallback =
        new AdvertisingSetCallback() {
          @Override
          public void onAdvertisingEnabled(
              AdvertisingSet advertisingSet, boolean enable, int status) {
            statusConsumer.accept(status);
          }

          @Override
          public void onAdvertisingSetStarted(
              AdvertisingSet advertisingSet, int txPower, int status) {
            statusConsumer.accept(status);
          }
        };

    advertiser.startAdvertisingSet(
        advertisingSetParameters, advertiseData, null, null, null, advertisingSetCallback);

    // Block while we advertise until the given time-out
    try {
      Thread.sleep(timeoutMillis);
    } catch (Exception e) {
      return e.getMessage();
    }

    advertiser.stopAdvertisingSet(advertisingSetCallback);

    if (errors.isEmpty()) {
      return "";
    } else {
      return errors.get(0);
    }
  }

  private BluetoothAdapter getBluetoothAdapter() {
    Context context = ApplicationProvider.getApplicationContext();
    BluetoothManager manager =
        (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
    return manager.getAdapter();
  }

  @Override
  public void shutdown() {}
}
