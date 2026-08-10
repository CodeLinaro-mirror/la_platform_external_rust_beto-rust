/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package com.google.android.gms.nearby.storage

import android.content.Context
import com.google.android.gms.nearby.betocore.ffi.DeviceToDeviceErrorFfi
import com.google.android.gms.nearby.betocore.ffi.KeyStoreFfi

/** Implementation of [KeyStoreFfi] that uses a [PlatformKeyStore]. */
class CoreKeyStore(private val platformKeyStore: PlatformKeyStore) : KeyStoreFfi {

  constructor(context: Context) : this(AndroidKeyStore(context))

  override fun encrypt(plaintext: ByteArray): ByteArray {
    try {
      return platformKeyStore.encrypt(plaintext)
    } catch (e: Exception) {
      throw DeviceToDeviceErrorFfi.IdentityFailure("encrypt failed: ${e.message}")
    }
  }

  override fun decrypt(ciphertext: ByteArray): ByteArray {
    try {
      return platformKeyStore.decrypt(ciphertext)
    } catch (e: Exception) {
      throw DeviceToDeviceErrorFfi.IdentityFailure("decrypt failed: ${e.message}")
    }
  }

  override fun deleteKey() {
    try {
      platformKeyStore.deleteKey()
    } catch (e: Exception) {
      throw DeviceToDeviceErrorFfi.IdentityFailure("deleteKey failed: ${e.message}")
    }
  }
}
