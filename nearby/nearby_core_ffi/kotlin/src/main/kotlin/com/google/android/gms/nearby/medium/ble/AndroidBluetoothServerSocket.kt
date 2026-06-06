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
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.medium.ble

import android.bluetooth.BluetoothServerSocket
import android.os.Build
import androidx.annotation.RequiresApi

/** PlatformBluetoothServerSocket implementation for Android. */
class AndroidBluetoothServerSocket(private val bluetoothServerSocket: BluetoothServerSocket) :
  PlatformBluetoothServerSocket {
  override fun accept(): PlatformBluetoothSocket {
    return AndroidBluetoothSocket(bluetoothServerSocket.accept())
  }

  override fun close() {
    bluetoothServerSocket.close()
  }

  @RequiresApi(Build.VERSION_CODES.Q)
  override fun getPsm(): Int {
    return bluetoothServerSocket.psm
  }
}
