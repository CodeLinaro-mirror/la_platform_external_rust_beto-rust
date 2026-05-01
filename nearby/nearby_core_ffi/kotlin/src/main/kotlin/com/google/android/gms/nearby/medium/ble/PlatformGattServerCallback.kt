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
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattService

interface PlatformGattServerCallback {
  fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int)

  fun onCharacteristicReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    characteristic: BluetoothGattCharacteristic,
  )

  fun onCharacteristicWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    characteristic: BluetoothGattCharacteristic,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  )

  fun onDescriptorReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    descriptor: BluetoothGattDescriptor,
  )

  fun onDescriptorWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    descriptor: BluetoothGattDescriptor,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  )

  fun onNotificationSent(device: BluetoothDevice, status: Int)

  fun onExecuteWrite(device: BluetoothDevice, requestId: Int, execute: Boolean)

  fun onMtuChanged(device: BluetoothDevice, mtu: Int)

  fun onPhyRead(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int)

  fun onPhyUpdate(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int)

  fun onServiceAdded(status: Int, service: BluetoothGattService)
}
