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

import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor

class AndroidGattCallbackWrapper(private val platformCallback: PlatformGattCallback) :
  BluetoothGattCallback() {
  override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, newState: Int) {
    platformCallback.onConnectionStateChange(status, newState)
  }

  override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) {
    platformCallback.onServicesDiscovered(status)
  }

  override fun onCharacteristicRead(
    gatt: BluetoothGatt,
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray,
    status: Int,
  ) {
    platformCallback.onCharacteristicRead(characteristic, value, status)
  }

  @Deprecated(
    "Deprecated in Java",
    ReplaceWith("onCharacteristicRead(gatt, characteristic, value, status)"),
  )
  @Suppress("DEPRECATION")
  override fun onCharacteristicRead(
    gatt: BluetoothGatt,
    characteristic: BluetoothGattCharacteristic,
    status: Int,
  ) {
    platformCallback.onCharacteristicRead(characteristic, characteristic.value, status)
  }

  override fun onCharacteristicWrite(
    gatt: BluetoothGatt,
    characteristic: BluetoothGattCharacteristic,
    status: Int,
  ) {
    platformCallback.onCharacteristicWrite(characteristic, status)
  }

  override fun onCharacteristicChanged(
    gatt: BluetoothGatt,
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray,
  ) {
    platformCallback.onCharacteristicChanged(characteristic, value)
  }

  @Deprecated(
    "Deprecated in Java",
    ReplaceWith("onCharacteristicChanged(gatt, characteristic, value)"),
  )
  @Suppress("DEPRECATION")
  override fun onCharacteristicChanged(
    gatt: BluetoothGatt,
    characteristic: BluetoothGattCharacteristic,
  ) {
    platformCallback.onCharacteristicChanged(characteristic, characteristic.value)
  }

  override fun onDescriptorRead(
    gatt: BluetoothGatt,
    descriptor: BluetoothGattDescriptor,
    status: Int,
    value: ByteArray,
  ) {
    platformCallback.onDescriptorRead(descriptor, value, status)
  }

  @Deprecated(
    "Deprecated in Java",
    ReplaceWith("onDescriptorRead(gatt, descriptor, status, value)"),
  )
  @Suppress("DEPRECATION")
  override fun onDescriptorRead(
    gatt: BluetoothGatt,
    descriptor: BluetoothGattDescriptor,
    status: Int,
  ) {
    platformCallback.onDescriptorRead(descriptor, descriptor.value, status)
  }

  override fun onDescriptorWrite(
    gatt: BluetoothGatt,
    descriptor: BluetoothGattDescriptor,
    status: Int,
  ) {
    platformCallback.onDescriptorWrite(descriptor, status)
  }

  override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) {
    platformCallback.onMtuChanged(mtu, status)
  }
}
