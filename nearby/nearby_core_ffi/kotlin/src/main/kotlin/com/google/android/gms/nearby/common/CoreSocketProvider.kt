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

import android.content.Context
import com.google.android.gms.nearby.betocore.ffi.SocketAddrFfi
import com.google.android.gms.nearby.betocore.ffi.SocketFdProviderFfi
import com.google.android.gms.nearby.betocore.ffi.UdpSocketFfi

/**
 * Core implementation of the [SocketFdProviderFfi] interface.
 *
 * This class is used to provide socket file descriptors for the NearbyCore library.
 */
class CoreSocketProvider(private val platformSocketProvider: PlatformSocketProvider) :
  SocketFdProviderFfi {
  constructor(context: Context) : this(AndroidSocketProvider(context))

  override fun bindUdpSocket(addr: String): UdpSocketFfi {
    val socket =
      platformSocketProvider.bindUdpSocket(addr)
        ?: throw RuntimeException("Failed to bind UDP socket to $addr")
    return CoreUdpSocketWrapper(socket)
  }

  override fun bindAndConnectUdpSocket(localAddr: String, remoteAddr: String): UdpSocketFfi {
    val socket =
      platformSocketProvider.bindAndConnectUdpSocket(localAddr, remoteAddr)
        ?: throw RuntimeException("Failed to bind and connect UDP socket")
    return CoreUdpSocketWrapper(socket)
  }
}

private class CoreUdpSocketWrapper(private val platformSocket: PlatformUdpSocket) : UdpSocketFfi {
  override suspend fun sendTo(buf: ByteArray, target: SocketAddrFfi): ULong {
    val addr = PlatformSocketAddress(target.address, target.port.toInt())
    return platformSocket.sendTo(buf, addr).toULong()
  }

  override suspend fun recvFrom(maxLen: UInt): ByteArray {
    return platformSocket.recvFrom(maxLen.toInt())
  }

  override fun localAddr(): SocketAddrFfi {
    val addr = platformSocket.localAddr()
    return SocketAddrFfi(addr.host, addr.port.toUShort())
  }

  override fun peerAddr(): SocketAddrFfi {
    val addr = platformSocket.peerAddr()
    if (addr == null) {
      return localAddr()
    }
    return SocketAddrFfi(addr.host, addr.port.toUShort())
  }
}
