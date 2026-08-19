/*
 * Copyright 2025 Google LLC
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
 *
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.core

import android.content.Context
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.core.net.toUri
import java.io.File

/** Android implementation of [PlatformFileSystem]. */
class AndroidFileSystem(private val context: Context) : PlatformFileSystem {
  override fun open(filePath: String, mode: Int): ParcelFileDescriptor? {
    try {
      val file = File(filePath)
      if (!file.exists() && (mode and ParcelFileDescriptor.MODE_CREATE) == 0) {
        Log.w(TAG, "File does not exist and MODE_CREATE is not set: $filePath")
        return null
      }
      return ParcelFileDescriptor.open(file, mode)
    } catch (e: Exception) {
      Log.w(TAG, "Failed to open file: $filePath", e)
      return null
    }
  }

  @Suppress("ContentResolverUri")
  override fun openUri(uri: String, mode: Int): ParcelFileDescriptor? {
    try {
      val parsedUri = uri.toUri()
      if (parsedUri.scheme == null) {
        Log.w(TAG, "Invalid URI scheme: $uri")
        return null
      }
      return context.contentResolver.openFileDescriptor(parsedUri, modeToString(mode))
    } catch (e: Exception) {
      Log.w(TAG, "Failed to open URI: $uri", e)
      return null
    }
  }

  @RequiresApi(Build.VERSION_CODES.N)
  override fun getAppDataDir(): String {
    return context.dataDir.absolutePath
  }

  override fun getDownloadDir(name: String?): String {
    val directory =
      if (name == null) {
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
      } else {
        File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), name)
      }
    return directory.absolutePath
  }

  override fun exists(filePath: String): Boolean {
    try {
      val file = File(filePath)
      return file.exists()
    } catch (e: Exception) {
      Log.w(TAG, "Failed to check if file exists: $filePath", e)
      return false
    }
  }

  override fun createDirectory(directoryPath: String): Boolean {
    try {
      val directory = File(directoryPath)
      if (directory.exists()) {
        Log.w(TAG, "Directory already exists: $directoryPath")
        return false
      }
      return directory.mkdirs()
    } catch (e: Exception) {
      Log.w(TAG, "Failed to create directory: $directoryPath", e)
      return false
    }
  }

  private fun modeToString(mode: Int): String {
    val accessMode = mode and 0x30000000
    val isAppend = (mode and ParcelFileDescriptor.MODE_APPEND) != 0
    val isTruncate = (mode and ParcelFileDescriptor.MODE_TRUNCATE) != 0

    return when (accessMode) {
      ParcelFileDescriptor.MODE_READ_WRITE -> if (isTruncate) "rwt" else "rw"
      ParcelFileDescriptor.MODE_WRITE_ONLY -> if (isAppend) "wa" else "w"
      else -> "r"
    }
  }

  companion object {
    private const val TAG = "BETO_CORE_STORAGE"
  }
}
