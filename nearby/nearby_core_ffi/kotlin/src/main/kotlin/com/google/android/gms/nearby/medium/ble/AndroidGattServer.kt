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

import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothStatusCodes
import android.os.Build

class AndroidGattServer(private val gattServer: BluetoothGattServer) : PlatformGattServer {
  private val TAG = "AndroidGattServer"

  override fun addService(service: BluetoothGattService): Boolean {
    return gattServer.addService(service)
  }

  override fun sendResponse(
    device: BluetoothDevice,
    requestId: Int,
    status: Int,
    offset: Int,
    value: ByteArray?,
  ): Boolean {
    return gattServer.sendResponse(device, requestId, status, offset, value)
  }

  @Suppress("DEPRECATION")
  override fun notifyCharacteristicChanged(
    device: BluetoothDevice,
    characteristic: BluetoothGattCharacteristic,
    confirm: Boolean,
    value: ByteArray,
  ): Boolean {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      return gattServer.notifyCharacteristicChanged(device, characteristic, confirm, value) ==
        BluetoothStatusCodes.SUCCESS
    } else {
      return gattServer.notifyCharacteristicChanged(device, characteristic, confirm)
    }
  }

  override fun close() {
    gattServer.close()
  }
}
