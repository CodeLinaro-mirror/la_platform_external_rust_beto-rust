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

import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothSocket;
import java.io.IOException;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.annotation.RealObject;
import org.robolectric.util.ReflectionHelpers;

@Implements(BluetoothDevice.class)
public class ShadowBluetoothDevice extends org.robolectric.shadows.ShadowBluetoothDevice {

  @RealObject private BluetoothDevice realBluetoothDevice;

  @Implementation
  protected BluetoothSocket createInsecureL2capChannel(int psm) throws IOException {
    System.out.println("ShadowBluetoothDevice.createInsecureL2capChannel called");
    return ReflectionHelpers.callStaticMethod(
        org.robolectric.shadows.ShadowBluetoothSocket.class,
        "create",
        ReflectionHelpers.ClassParameter.from(BluetoothDevice.class, realBluetoothDevice));
  }
}
