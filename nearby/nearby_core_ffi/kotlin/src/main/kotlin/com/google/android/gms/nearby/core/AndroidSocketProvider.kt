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

package com.google.android.gms.nearby.core

import android.content.Context
import android.util.Log
import com.google.android.gms.nearby.betocore.ffi.DeviceToDeviceErrorFfi
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.nio.channels.DatagramChannel

/**
 * Android implementation of the [PlatformSocket] interface.
 *
 * This class is used to perform socket operations on Android.
 */
class AndroidSocketProvider(private val context: Context) : PlatformSocketProvider {

  override fun bindUdpSocket(addr: String): PlatformUdpSocket? {
    Log.i(TAG, "Binding UDP socket to $addr")

    var channel: DatagramChannel? = null
    try {
      val socketAddress = parseAddress(addr)
      channel = DatagramChannel.open()
      val socket = channel.socket()
      socket.reuseAddress = true
      socket.sendBufferSize = SOCKET_BUFFER_SIZE
      socket.receiveBufferSize = SOCKET_BUFFER_SIZE
      socket.bind(socketAddress)
      return AndroidUdpSocket(context, socket)
    } catch (e: Exception) {
      Log.e(TAG, "Failed to bind UDP socket to $addr", e)
      channel?.close()
      throw DeviceToDeviceErrorFfi.ConnectionFailure("Failed to bind UDP socket to $addr")
    }
  }

  override fun bindAndConnectUdpSocket(localAddr: String, remoteAddr: String): PlatformUdpSocket? {
    Log.i(TAG, "Binding and connecting UDP socket from $localAddr to $remoteAddr")

    var channel: DatagramChannel? = null
    try {
      var localSocketAddress = parseAddress(localAddr)
      val remoteSocketAddress = parseAddress(remoteAddr)
      val localIp = localSocketAddress.address
      val remoteIp = remoteSocketAddress.address
      if (
        localIp is Inet6Address &&
          localIp.scopeId == 0 &&
          remoteIp is Inet6Address &&
          remoteIp.scopeId > 0
      ) {
        val scopedLocalIp = Inet6Address.getByAddress(null, localIp.address, remoteIp.scopeId)
        localSocketAddress = InetSocketAddress(scopedLocalIp, localSocketAddress.port)
      }
      channel = DatagramChannel.open()
      val socket = channel.socket()
      socket.reuseAddress = true
      socket.sendBufferSize = SOCKET_BUFFER_SIZE
      socket.receiveBufferSize = SOCKET_BUFFER_SIZE
      socket.bind(localSocketAddress)
      channel.connect(remoteSocketAddress)
      Log.i(TAG, "remote address: ${socket.inetAddress?.hostAddress}:${socket.port}")
      return AndroidUdpSocket(context, socket)
    } catch (e: Exception) {
      Log.e(TAG, "Failed to bind and connect UDP socket from $localAddr to $remoteAddr", e)
      channel?.close()
      throw DeviceToDeviceErrorFfi.ConnectionFailure(
        "Failed to bind and connect UDP socket from $localAddr to $remoteAddr"
      )
    }
  }

  private fun parseAddress(addr: String): InetSocketAddress {
    val lastColon = addr.lastIndexOf(':')
    if (lastColon == -1) {
      throw IllegalArgumentException("Invalid address: $addr")
    }
    val host = addr.substring(0, lastColon).removePrefix("[").removeSuffix("]")
    val port = addr.substring(lastColon + 1).toInt()
    return if (host.isEmpty()) {
      InetSocketAddress(port)
    } else {
      InetSocketAddress(InetAddress.getByName(host), port)
    }
  }

  companion object {
    private const val TAG = "AndroidSocket"
    private const val SOCKET_BUFFER_SIZE = 4 * 1024 * 1024
  }
}
