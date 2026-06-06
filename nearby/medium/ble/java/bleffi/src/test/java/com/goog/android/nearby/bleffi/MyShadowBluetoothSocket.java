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

import android.bluetooth.BluetoothSocket;
import java.io.IOException;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;

@Implements(BluetoothSocket.class)
public class MyShadowBluetoothSocket extends org.robolectric.shadows.ShadowBluetoothSocket {
  public static IOException exceptionToThrow;

  @Implementation
  protected void connect() throws IOException {
    System.out.println("MyShadowBluetoothSocket.connect() called");
    if (exceptionToThrow != null) {
      System.out.println("Throwing exception: " + exceptionToThrow);
      throw exceptionToThrow;
    }
    super.connect();
  }
}
