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

/** Platform bluetooth socket used for BLE connections. */
interface PlatformBluetoothSocket {
  /** Closes the socket. */
  fun close()

  /** Connects to the remote device. */
  fun connect()

  /**
   * Reads up to `len` bytes of data from the socket into the array `b`.
   *
   * @param b the buffer into which the data is read.
   * @param off the start offset in array `b` at which the data is written.
   * @param len the maximum number of bytes to read.
   * @return the total number of bytes read into the buffer, or `-1` if there is no more data
   *   because the end of the stream has been reached.
   */
  fun read(b: ByteArray, off: Int, len: Int): Int

  /**
   * Writes `len` bytes from the specified byte array starting at offset `off` to the socket.
   *
   * @param b the data.
   * @param off the start offset in the data.
   * @param len the number of bytes to write.
   */
  fun write(b: ByteArray, off: Int, len: Int)

  /** Flushes the socket. */
  fun flush()
}
