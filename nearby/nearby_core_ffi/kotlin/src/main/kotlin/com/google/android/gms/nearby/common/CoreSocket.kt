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

import com.google.android.gms.nearby.betocore.ffi.SocketFdProviderFfi

/**
 * Core implementation of the [SocketFdProviderFfi] interface.
 *
 * This class is used to provide socket file descriptors for the NearbyCore library.
 */
class CoreSocket(private val platformSocket: PlatformSocket) : SocketFdProviderFfi {
  constructor() : this(AndroidSocket())

  override fun bindUdpSocket(addr: String): Int {
    return platformSocket.bindUdpSocket(addr)?.detachFd() ?: -1
  }

  override fun bindAndConnectUdpSocket(localAddr: String, remoteAddr: String): Int {
    return platformSocket.bindAndConnectUdpSocket(localAddr, remoteAddr)?.detachFd() ?: -1
  }
}
