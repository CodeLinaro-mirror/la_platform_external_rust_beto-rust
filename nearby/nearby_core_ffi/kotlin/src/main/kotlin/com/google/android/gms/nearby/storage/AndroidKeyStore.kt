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
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Local implementation of [PlatformKeyStore] that uses Android's KeyStore provider directly. */
class AndroidKeyStore(private val context: Context) : PlatformKeyStore {
  private val keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }

  @Volatile private var cachedKey: SecretKey? = null

  private fun getOrCreateKey(): SecretKey {
    var key = cachedKey
    if (key == null) {
      synchronized(this) {
        key = cachedKey
        if (key == null) {
          if (!keyStore.containsAlias(KEY_ALIAS)) {
            generateKey()
          }
          key = keyStore.getKey(KEY_ALIAS, null) as SecretKey
          cachedKey = key
        }
      }
    }
    return key!!
  }

  override fun encrypt(plaintext: ByteArray): ByteArray {
    val key = getOrCreateKey()
    val cipher = Cipher.getInstance(TRANSFORMATION)
    cipher.init(Cipher.ENCRYPT_MODE, key)
    val ciphertext = cipher.doFinal(plaintext)
    val iv = cipher.iv
    return iv + ciphertext
  }

  override fun decrypt(ciphertext: ByteArray): ByteArray {
    if (ciphertext.size < GCM_IV_LENGTH_BYTES) {
      throw IllegalArgumentException("Ciphertext too short")
    }
    val key = getOrCreateKey()
    val iv = ciphertext.sliceArray(0 until GCM_IV_LENGTH_BYTES)
    val encryptedData = ciphertext.sliceArray(GCM_IV_LENGTH_BYTES until ciphertext.size)

    val cipher = Cipher.getInstance(TRANSFORMATION)
    val spec = GCMParameterSpec(GCM_TAG_LENGTH_BITS, iv)
    cipher.init(Cipher.DECRYPT_MODE, key, spec)
    return cipher.doFinal(encryptedData)
  }

  override fun deleteKey() {
    synchronized(this) {
      if (keyStore.containsAlias(KEY_ALIAS)) {
        keyStore.deleteEntry(KEY_ALIAS)
      }
      cachedKey = null
    }
  }

  private fun generateKey() {
    val keyGenerator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
    val spec =
      KeyGenParameterSpec.Builder(
          KEY_ALIAS,
          KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(KEY_SIZE_BITS)
        .build()
    keyGenerator.init(spec)
    keyGenerator.generateKey()
  }

  companion object {
    private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
    private const val KEY_ALIAS = "DTD_PRIVATE_KEY_ENCRYPTION_ALIAS"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val KEY_SIZE_BITS = 256
    private const val GCM_IV_LENGTH_BYTES = 12
    private const val GCM_TAG_LENGTH_BITS = 128
  }
}
