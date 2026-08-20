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

/** A platform-specific keystore interface. */
interface PlatformKeyStore {
  /** Encrypts a plaintext byte payload. */
  fun encrypt(plaintext: ByteArray): ByteArray

  /** Decrypts a ciphertext byte payload. */
  fun decrypt(ciphertext: ByteArray): ByteArray

  /** Deletes the default key. */
  fun deleteKey()
}
