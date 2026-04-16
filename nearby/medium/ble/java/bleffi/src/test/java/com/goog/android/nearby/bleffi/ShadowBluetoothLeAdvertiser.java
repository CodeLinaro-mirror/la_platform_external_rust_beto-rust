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

import android.bluetooth.le.AdvertiseCallback;
import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertiseSettings;
import android.bluetooth.le.BluetoothLeAdvertiser;
import java.util.HashSet;
import java.util.Set;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;

@Implements(BluetoothLeAdvertiser.class)
public class ShadowBluetoothLeAdvertiser {
  private final Set<AdvertiseCallback> callbacks = new HashSet<>();
  private AdvertiseData advertiseData;

  @Implementation
  protected void startAdvertising(
      AdvertiseSettings settings, AdvertiseData advertiseData, AdvertiseCallback callback) {
    this.advertiseData = advertiseData;
    callbacks.add(callback);
  }

  @Implementation
  protected void stopAdvertising(AdvertiseCallback callback) {
    callbacks.remove(callback);
  }

  public Set<AdvertiseCallback> getCallbacks() {
    return callbacks;
  }

  public AdvertiseData getAdvertiseData() {
    return advertiseData;
  }
}
