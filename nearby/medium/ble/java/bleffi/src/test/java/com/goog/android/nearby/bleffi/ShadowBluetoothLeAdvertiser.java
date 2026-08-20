/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 *
 * you may not use this file except in compliance with the License.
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

import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertisingSetCallback;
import android.bluetooth.le.AdvertisingSetParameters;
import android.bluetooth.le.BluetoothLeAdvertiser;
import android.bluetooth.le.PeriodicAdvertisingParameters;
import java.util.HashSet;
import java.util.Set;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;

@Implements(BluetoothLeAdvertiser.class)
public class ShadowBluetoothLeAdvertiser {
  private final Set<AdvertisingSetCallback> callbacks = new HashSet<>();
  private AdvertiseData advertiseData;

  @Implementation
  protected synchronized void startAdvertisingSet(
      AdvertisingSetParameters parameters,
      AdvertiseData advertiseData,
      AdvertiseData scanResponse,
      PeriodicAdvertisingParameters periodicParameters,
      AdvertiseData periodicData,
      AdvertisingSetCallback callback) {
    this.advertiseData = advertiseData;
    callbacks.add(callback);
    notifyAll();
  }

  @Implementation
  protected synchronized void stopAdvertisingSet(AdvertisingSetCallback callback) {
    callbacks.remove(callback);
  }

  // Return true if startAdvertising is called within 5 seconds. Otherwise, return false.
  public synchronized boolean waitForAdvertiseStarted() throws InterruptedException {
    if (this.advertiseData != null) {
      return true;
    }
    wait(5000);
    return this.advertiseData != null;
  }

  public synchronized Set<AdvertisingSetCallback> getCallbacks() {
    return callbacks;
  }

  public synchronized AdvertiseData getAdvertiseData() {
    return advertiseData;
  }
}
