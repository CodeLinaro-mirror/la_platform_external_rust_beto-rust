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
import android.util.Log
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress

/**
 * Android implementation of the [PlatformSocket] interface.
 *
 * This class is used to perform socket operations on Android.
 */
class AndroidSocket : PlatformSocket {

  override fun bindUdpSocket(addr: String): ParcelFileDescriptor? {
    var socket: DatagramSocket? = null
    return try {
      val socketAddress = parseAddress(addr)
      socket = DatagramSocket(null)
      socket.reuseAddress = true
      socket.bind(socketAddress)
      val pfd = ParcelFileDescriptor.fromDatagramSocket(socket)
      pfd.dup()
    } catch (e: Exception) {
      Log.e(TAG, "Failed to bind UDP socket to $addr", e)
      return null
    } finally {
      socket?.close()
    }
  }

  override fun bindAndConnectUdpSocket(
    localAddr: String,
    remoteAddr: String,
  ): ParcelFileDescriptor? {
    var socket: DatagramSocket? = null
    return try {
      val localSocketAddress = parseAddress(localAddr)
      val remoteSocketAddress = parseAddress(remoteAddr)
      socket = DatagramSocket(null)
      socket.reuseAddress = true
      socket.bind(localSocketAddress)
      socket.connect(remoteSocketAddress)
      val pfd = ParcelFileDescriptor.fromDatagramSocket(socket)
      pfd.dup()
    } catch (e: Exception) {
      Log.e(TAG, "Failed to bind and connect UDP socket from $localAddr to $remoteAddr", e)
      return null
    } finally {
      socket?.close()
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
  }
}
