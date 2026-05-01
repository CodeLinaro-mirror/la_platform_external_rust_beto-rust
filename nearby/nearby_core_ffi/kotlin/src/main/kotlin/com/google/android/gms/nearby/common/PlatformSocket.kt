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

import android.os.ParcelFileDescriptor

/** Platform-specific interface for socket operations for NearbyCore. */
interface PlatformSocket {
  /**
   * Binds a UDP socket to the given address.
   *
   * @param addr The address to bind the socket to.
   * @return The socket file descriptor.
   */
  fun bindUdpSocket(addr: String): ParcelFileDescriptor?

  /**
   * Binds a UDP socket to the given local address and connects it to the given remote address.
   *
   * @param localAddr The local address to bind the socket to.
   * @param remoteAddr The remote address to connect the socket to.
   * @return The socket file descriptor.
   */
  fun bindAndConnectUdpSocket(localAddr: String, remoteAddr: String): ParcelFileDescriptor?
}
