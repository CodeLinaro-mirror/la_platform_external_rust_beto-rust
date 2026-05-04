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
import android.util.Log
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Android implementation of the [PlatformUdpSocket] interface. */
class AndroidUdpSocket(private val context: Context, private val socket: DatagramSocket) :
  PlatformUdpSocket {

  override suspend fun sendTo(buf: ByteArray, target: PlatformSocketAddress): Int =
    withContext(Dispatchers.IO) {
      Log.d(TAG, "Sending ${buf.size} bytes to ${target.host}:${target.port}")
      val address = InetAddress.getByName(target.host)
      val packet = java.net.DatagramPacket(buf, buf.size, address, target.port)
      socket.send(packet)
      buf.size
    }

  override suspend fun recvFrom(maxLen: Int): ByteArray =
    withContext(Dispatchers.IO) {
      val packetBuf = ByteArray(maxLen)
      val packet = java.net.DatagramPacket(packetBuf, maxLen)
      socket.receive(packet)
      Log.d(
        TAG,
        "Received ${packet.length} bytes from ${packet.address.hostAddress}:${packet.port}",
      )
      packetBuf.copyOfRange(0, packet.length)
    }

  override fun localAddr(): PlatformSocketAddress {
    val addr = socket.localAddress?.hostAddress ?: ""
    Log.d(TAG, "Getting local address: $addr:${socket.localPort}")
    return PlatformSocketAddress(addr, socket.localPort)
  }

  override fun peerAddr(): PlatformSocketAddress? {
    val addr = socket.inetAddress?.hostAddress ?: ""
    if (addr.isEmpty()) {
      return null
    }

    Log.d(TAG, "Getting peer address: $addr:${socket.port}")
    return PlatformSocketAddress(addr, socket.port)
  }

  override fun close() {
    Log.d(TAG, "Closing UDP socket")
    socket.close()
  }

  companion object {
    private const val TAG = "AndroidUdpSocket"
  }
}
