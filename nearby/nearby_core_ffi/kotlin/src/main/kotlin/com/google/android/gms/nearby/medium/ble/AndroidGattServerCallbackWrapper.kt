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
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService

class AndroidGattServerCallbackWrapper(private val platformCallback: PlatformGattServerCallback) :
  BluetoothGattServerCallback() {

  override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
    platformCallback.onConnectionStateChange(device, status, newState)
  }

  override fun onCharacteristicReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    characteristic: BluetoothGattCharacteristic,
  ) {
    platformCallback.onCharacteristicReadRequest(device, requestId, offset, characteristic)
  }

  override fun onCharacteristicWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    characteristic: BluetoothGattCharacteristic,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  ) {
    platformCallback.onCharacteristicWriteRequest(
      device,
      requestId,
      characteristic,
      preparedWrite,
      responseNeeded,
      offset,
      value,
    )
  }

  override fun onDescriptorReadRequest(
    device: BluetoothDevice,
    requestId: Int,
    offset: Int,
    descriptor: BluetoothGattDescriptor,
  ) {
    platformCallback.onDescriptorReadRequest(device, requestId, offset, descriptor)
  }

  override fun onDescriptorWriteRequest(
    device: BluetoothDevice,
    requestId: Int,
    descriptor: BluetoothGattDescriptor,
    preparedWrite: Boolean,
    responseNeeded: Boolean,
    offset: Int,
    value: ByteArray?,
  ) {
    platformCallback.onDescriptorWriteRequest(
      device,
      requestId,
      descriptor,
      preparedWrite,
      responseNeeded,
      offset,
      value,
    )
  }

  override fun onNotificationSent(device: BluetoothDevice, status: Int) {
    platformCallback.onNotificationSent(device, status)
  }

  override fun onExecuteWrite(device: BluetoothDevice, requestId: Int, execute: Boolean) {
    platformCallback.onExecuteWrite(device, requestId, execute)
  }

  override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
    platformCallback.onMtuChanged(device, mtu)
  }

  override fun onPhyRead(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) {
    platformCallback.onPhyRead(device, txPhy, rxPhy, status)
  }

  override fun onPhyUpdate(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) {
    platformCallback.onPhyUpdate(device, txPhy, rxPhy, status)
  }

  override fun onServiceAdded(status: Int, service: BluetoothGattService) {
    platformCallback.onServiceAdded(status, service)
  }
}
