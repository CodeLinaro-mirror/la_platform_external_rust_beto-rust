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

package com.google.android.gms.nearby.storage

import android.content.Context
import android.os.ParcelFileDescriptor
import android.util.Log
import com.google.android.gms.nearby.betocore.ffi.OpenModeFfi
import com.google.android.gms.nearby.betocore.ffi.RawFdProviderFfiV2

/**  */
class CoreFileSystem(private val platformFileSystem: PlatformFileSystem) : RawFdProviderFfiV2 {

  constructor(context: Context) : this(AndroidFileSystem(context)) {
    Log.i(TAG, "Created FileSystem with default Android implementation.")
  }

  override fun getRawFdFromPath(path: String, mode: OpenModeFfi): Int {
    return platformFileSystem.open(path, convertOpenMode(mode))?.detachFd() ?: -1
  }

  override fun getRawFdFromUri(uri: String, mode: OpenModeFfi): Int {
    return platformFileSystem.openUri(uri, convertOpenMode(mode))?.detachFd() ?: -1
  }

  private fun convertOpenMode(mode: OpenModeFfi): Int {
    return when (mode) {
      OpenModeFfi.READ -> ParcelFileDescriptor.MODE_READ_ONLY
      OpenModeFfi.WRITE ->
        ParcelFileDescriptor.MODE_WRITE_ONLY or
          ParcelFileDescriptor.MODE_CREATE or
          ParcelFileDescriptor.MODE_TRUNCATE
      OpenModeFfi.READ_WRITE ->
        ParcelFileDescriptor.MODE_READ_WRITE or ParcelFileDescriptor.MODE_CREATE
      OpenModeFfi.APPEND ->
        ParcelFileDescriptor.MODE_WRITE_ONLY or
          ParcelFileDescriptor.MODE_APPEND or
          ParcelFileDescriptor.MODE_CREATE
    }
  }

  companion object {
    private const val TAG = "BETO_CORE_STORAGE"
  }
}
