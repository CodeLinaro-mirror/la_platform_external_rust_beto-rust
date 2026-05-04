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
 *
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.common

data class PlatformSocketAddress(val host: String, val port: Int) {}

/** Platform-specific interface for UDP socket operations for NearbyCore. */
interface PlatformUdpSocket {
  /**
   * Sends data to the socket.
   *
   * @param buf The data to send.
   * @param target The address to send the data to.
   * @return The number of bytes sent.
   */
  suspend fun sendTo(buf: ByteArray, target: PlatformSocketAddress): Int

  /**
   * Receives data from the socket.
   *
   * @param maxLen The maximum number of bytes to receive.
   * @return The data received.
   */
  suspend fun recvFrom(maxLen: Int): ByteArray

  /**
   * Returns the local address of the socket.
   *
   * @return The local address of the socket.
   */
  fun localAddr(): PlatformSocketAddress

  /**
   * Returns the remote peer address of the socket.
   *
   * @return The remote peer address of the socket.
   */
  fun peerAddr(): PlatformSocketAddress?

  /** Closes the socket. */
  fun close()
}
