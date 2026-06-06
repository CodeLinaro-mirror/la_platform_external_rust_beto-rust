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

class DatabaseEntry(val key: String, val value: ByteArray)

/** Platform-specific database storage interface. */
interface PlatformDatabaseStorage {
  /**
   * Retrieves the value associated with the given key from the database.
   *
   * @param key The key to retrieve the value for.
   * @return The value associated with the key, or `null` if the key is not found.
   */
  fun get(key: String): ByteArray?

  /**
   * Retrieves all values associated with the given key prefix from the database.
   *
   * @param keyPrefix The key prefix to retrieve the values for.
   * @return The list of values associated with the key prefix, or an empty list if no values are
   *   found.
   */
  fun getByPrefix(keyPrefix: String): List<DatabaseEntry>?

  /**
   * Inserts the given key-value pair into the database.
   *
   * @param key The key to insert the value for.
   * @param value The value to insert.
   */
  fun insert(key: String, value: ByteArray)

  /**
   * Removes the value associated with the given key from the database.
   *
   * @param key The key to remove the value for.
   * @return The value associated with the key, or `null` if the key is not found.
   */
  fun remove(key: String): ByteArray?
}
