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
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothStatusCodes
import android.os.Build

class AndroidGattClient(private val bluetoothGatt: BluetoothGatt) : PlatformGattClient {
  private val TAG = "AndroidGattClient"

  override fun discoverServices(): Boolean = bluetoothGatt.discoverServices()

  override fun disconnect() {
    bluetoothGatt.disconnect()
  }

  override fun close() {
    bluetoothGatt.close()
  }

  override fun getServices(): List<BluetoothGattService> = bluetoothGatt.services ?: emptyList()

  override fun readCharacteristic(characteristic: BluetoothGattCharacteristic): Boolean {
    return bluetoothGatt.readCharacteristic(characteristic)
  }

  @Suppress("DEPRECATION")
  override fun writeCharacteristic(
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray,
    writeType: Int,
  ): Boolean {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      return bluetoothGatt.writeCharacteristic(characteristic, value, writeType) ==
        BluetoothStatusCodes.SUCCESS
    } else {
      characteristic.value = value
      return bluetoothGatt.writeCharacteristic(characteristic)
    }
  }

  override fun setCharacteristicNotification(
    characteristic: BluetoothGattCharacteristic,
    enable: Boolean,
  ): Boolean {
    return bluetoothGatt.setCharacteristicNotification(characteristic, enable)
  }

  override fun readDescriptor(descriptor: BluetoothGattDescriptor): Boolean {
    return bluetoothGatt.readDescriptor(descriptor)
  }

  @Suppress("DEPRECATION")
  override fun writeDescriptor(descriptor: BluetoothGattDescriptor, value: ByteArray): Boolean {
    descriptor.value = value
    return bluetoothGatt.writeDescriptor(descriptor)
  }

  override fun requestMtu(mtu: Int): Boolean {
    return bluetoothGatt.requestMtu(mtu)
  }
}
