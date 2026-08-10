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
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.robolectric.Shadows.shadowOf;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertisingSet;
import android.bluetooth.le.AdvertisingSetCallback;
import android.content.Context;
import android.os.ParcelUuid;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import com.google.protobuf.ByteString;
import java.util.concurrent.atomic.AtomicLong;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.shadow.api.Shadow;

@RunWith(AndroidJUnit4.class)
@Config(shadows = {ShadowBluetoothLeAdvertiser.class})
public class AdvertiseApiTest {
  private Context mContext;
  private Api mApi;

  @Before
  public void setUp() {
    mContext = ApplicationProvider.getApplicationContext();
    mApi = Api.create(mContext);
  }

  @Test
  public void startAndStopAdvertiseSucceed() throws Exception {
    long jniBle = mApi.getJniBle();
    assertNotEquals(0, jniBle);

    String uuidStr = "0000fcf1-0000-1000-8000-00805f9b34fb";
    byte[] data = new byte[] {1, 2, 3};
    FfiAdvertiseRequest request =
        FfiAdvertiseRequest.newBuilder()
            .setUuid(uuidStr)
            .setData(ByteString.copyFrom(data))
            .setPriority(FfiAdvertiseRequest.Priority.BALANCED)
            .setIsConnectable(true)
            .build();

    AtomicLong advertiseHandleStore = new AtomicLong(0);
    // This emulates the real use case of startAdvertise() API, which is called from the native Rust
    // thread. The advertising callback will be called from Java system thread.
    Thread native_thread =
        new Thread(
            () -> {
              advertiseHandleStore.set(mApi.startAdvertise(jniBle, request));
            });
    native_thread.start();

    BluetoothAdapter adapter = mContext.getSystemService(BluetoothManager.class).getAdapter();
    ShadowBluetoothLeAdvertiser shadowAdvertiser =
        Shadow.extract(adapter.getBluetoothLeAdvertiser());
    assertTrue(shadowAdvertiser.waitForAdvertiseStarted());

    // Verify advertising data
    AdvertiseData capturedData = shadowAdvertiser.getAdvertiseData();
    assertNotNull(capturedData);
    ParcelUuid parcelUuid = ParcelUuid.fromString(uuidStr);
    byte[] actualData = capturedData.getServiceData().get(parcelUuid);
    assertArrayEquals(data, actualData);

    // Trigger success callback to unblock startAdvertise thread.
    assertFalse(shadowAdvertiser.getCallbacks().isEmpty());
    AdvertisingSetCallback callback = shadowAdvertiser.getCallbacks().iterator().next();
    AdvertisingSet fakeSet = Shadow.newInstanceOf(AdvertisingSet.class);
    callback.onAdvertisingSetStarted(fakeSet, 0, AdvertisingSetCallback.ADVERTISE_SUCCESS);

    native_thread.join(5000);
    long advertiseHandle = advertiseHandleStore.get();
    assertNotEquals(0, advertiseHandle);

    mApi.stopAdvertise(advertiseHandle);
    shadowOf(getMainLooper()).idle();
    assertTrue(shadowAdvertiser.getCallbacks().isEmpty());
  }
}
