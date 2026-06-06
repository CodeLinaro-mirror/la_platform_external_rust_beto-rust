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

import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor

/** Platform-agnostic GATT callback interface. */
interface PlatformGattCallback {
  fun onConnectionStateChange(status: Int, newState: Int)

  fun onServicesDiscovered(status: Int)

  fun onCharacteristicRead(
    characteristic: BluetoothGattCharacteristic,
    value: ByteArray?,
    status: Int,
  )

  fun onCharacteristicWrite(characteristic: BluetoothGattCharacteristic, status: Int)

  fun onCharacteristicChanged(characteristic: BluetoothGattCharacteristic, value: ByteArray)

  fun onDescriptorRead(descriptor: BluetoothGattDescriptor, value: ByteArray?, status: Int)

  fun onDescriptorWrite(descriptor: BluetoothGattDescriptor, status: Int)

  fun onMtuChanged(mtu: Int, status: Int)
}
