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
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.AdvertiseCallback;
import android.bluetooth.le.BluetoothLeAdvertiser;
import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import com.google.protobuf.ByteString;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.shadow.api.Shadow;

@RunWith(AndroidJUnit4.class)
@Config(shadows = {ShadowBluetoothLeAdvertiser.class})
public class AdvertiseFailTest {
  private static final String TEST_UUID = "0000fcf1-0000-1000-8000-00805f9b34fb";

  @Test
  public void startAdvertiseFailed() {
    Context context = ApplicationProvider.getApplicationContext();
    BluetoothAdapter adapter = context.getSystemService(BluetoothManager.class).getAdapter();
    shadowOf(adapter).setEnabled(true);
    BluetoothLeAdvertiser advertiser = adapter.getBluetoothLeAdvertiser();
    ShadowBluetoothLeAdvertiser shadow = Shadow.extract(advertiser);

    assertTrue(BleTest.initOnce(context));
    BleTest bleTest = BleTest.create();

    FfiAdvertiseRequest request =
        FfiAdvertiseRequest.newBuilder()
            .setUuid(TEST_UUID)
            .setData(ByteString.copyFrom(new byte[] {0x01}))
            .build();
    long handle = bleTest.startAdvertise(request);

    shadowOf(getMainLooper()).idle();

    AdvertiseCallback callback = shadow.getCallbacks().iterator().next();
    int errorCode = AdvertiseCallback.ADVERTISE_FAILED_DATA_TOO_LARGE;
    callback.onStartFailure(errorCode);

    shadowOf(getMainLooper()).idle();
    assertFalse(bleTest.isAdvertiseSucceeded());
    assertEquals(errorCode, bleTest.getAdvertiseErrorCode());

    bleTest.stopAdvertise(handle);
  }
}
