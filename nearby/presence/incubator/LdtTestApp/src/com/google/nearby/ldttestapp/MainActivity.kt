/*
 * Copyright 2022 Google LLC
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

package com.google.nearby.ldttestapp

import android.app.Activity
import android.os.Bundle
import android.util.Log
import android.widget.Button
import android.widget.EditText
import android.widget.Toast
import com.google.android.gms.nearby.presence.hazmat.LdtDecryptionCipher
import com.google.android.gms.nearby.presence.hazmat.LdtEncryptionCipher
import com.google.android.gms.nearby.presence.hazmat.Salt


class MainActivity: Activity() {
    private lateinit var plainTextEdit: EditText
    private lateinit var ciperTextEditText: EditText
    private lateinit var keyEditText: EditText
    private lateinit var saltEditText: EditText
    private lateinit var hmacEditText: EditText
    private val salt: Salt
        get() = saltEditText.hexBytes.let {Salt(it[0], it[1]) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.main)

        plainTextEdit = findViewById(R.id.edittext)
        ciperTextEditText = findViewById(R.id.ciphertext)
        keyEditText = findViewById(R.id.key)
        saltEditText = findViewById(R.id.salt)
        hmacEditText = findViewById(R.id.metadata_hmac)
        findViewById<Button>(R.id.encrypt).apply {
            setOnClickListener { encrypt() }
        }
        findViewById<Button>(R.id.decrypt).apply {
            setOnClickListener { decrypt() }
        }
    }

    private fun encrypt() {
        try {
            val tmpByteArray = plainTextEdit.hexBytes
            newLdtEncrypter().use { it.encrypt(salt, tmpByteArray) }
            ciperTextEditText.setText(tmpByteArray.toHex())
        } catch (e: Exception) {
            Toast.makeText(this@MainActivity, "Exception: $e", Toast.LENGTH_LONG).show()
            Log.e(TAG, "Error during encryption", e)
        }
    }

    private fun decrypt() {
        try {
            val tmpByteArray = ciperTextEditText.hexBytes
            val unused = newLdtDecrypter().use { it.decryptAndVerify(salt, tmpByteArray) }
            plainTextEdit.setText(tmpByteArray.toHex())
        } catch (e: Exception) {
            Toast.makeText(this@MainActivity, "Exception: $e", Toast.LENGTH_LONG).show()
            Log.e(TAG, "Error during decryption", e)
        }
    }

    private val EditText.hexBytes: ByteArray
        get() = text.toString().decodeHex()

    private fun ByteArray.toHex(): String =
        joinToString(separator = "") { eachByte -> "%02x".format(eachByte) }

    private fun String.decodeHex(): ByteArray {
        check(length % 2 == 0)
        return chunked(2)
            .map { it.toInt(16).toByte() }
            .toByteArray()
    }

    private fun newLdtEncrypter() = LdtEncryptionCipher(
        keyEditText.text.toString().decodeHex(),
    )

    private fun newLdtDecrypter() = LdtDecryptionCipher(
        keyEditText.text.toString().decodeHex(),
        hmacEditText.text.toString().decodeHex(),
    )


    companion object {
        private const val TAG = "LdtTestApp"
    }
}
