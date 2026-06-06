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

import android.os.ParcelFileDescriptor

/** Platform-specific file system interface. */
interface PlatformFileSystem {
  /**
   * Opens the specified file with the given mode and returns the file descriptor.
   *
   * @param filePath The file path to open.
   * @param mode The mode to open the file with. See [android.os.ParcelFileDescriptor] for more
   *   details.
   * @return The file descriptor.
   */
  fun open(filePath: String, mode: Int): ParcelFileDescriptor?

  /**
   * Opens the specified URI with the given mode and returns the file descriptor.
   *
   * @param uri The URI to open.
   * @param mode The mode to open the file with. See [android.os.ParcelFileDescriptor] for more
   *   details.
   * @return The file descriptor.
   */
  fun openUri(uri: String, mode: Int): ParcelFileDescriptor?

  /**
   * Returns the application data directory.
   *
   * @return The application data directory.
   */
  fun getAppDataDir(): String

  /**
   * Returns the download directory with the given subdirectory name.
   *
   * @param name The subdirectory name within the main download directory.
   * @return The download directory.
   */
  fun getDownloadDir(name: String? = null): String

  /**
   * Returns true if the specified file exists, false otherwise.
   *
   * @param filePath The file path to check.
   * @return True if the file exists, false otherwise.
   */
  fun exists(filePath: String): Boolean

  /**
   * Creates the specified directory.
   *
   * @param directoryPath The directory path to create.
   * @return True if the directory was created successfully, false otherwise.
   */
  fun createDirectory(directoryPath: String): Boolean
}
