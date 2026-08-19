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

import android.os.ParcelFileDescriptor
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Platform-specific representation of a socket address. */
data class PlatformSocketAddress(
  @get:JvmName("isIpV4") val isIpV4: Boolean,
  @get:JvmName("getIpBytes") val ipBytes: ByteArray,
  @get:JvmName("getScopeId") val scopeId: Int,
  @get:JvmName("getPort") val port: Int,
) {

  fun toByteBuffer(buffer: ByteBuffer) {
    if (buffer.remaining() < METADATA_BUF_SIZE) {
      throw IllegalArgumentException(
        "Buffer length must be more than  $METADATA_BUF_SIZE bytes, but was ${buffer.remaining()}"
      )
    }
    buffer.order(ByteOrder.BIG_ENDIAN)
    val len = if (isIpV4) IPV4_ADDR_LEN else IPV6_ADDR_LEN
    buffer.putInt(len)
    buffer.put(ipBytes, 0, len)
    for (i in len until IPV6_ADDR_LEN) {
      buffer.put(0.toByte())
    }
    buffer.putInt(port)
    buffer.putInt(scopeId)
  }

  fun toByteBuffer(): ByteBuffer {
    val buffer = ByteBuffer.allocate(METADATA_BUF_SIZE)
    toByteBuffer(buffer)
    buffer.flip()
    return buffer
  }

  fun toInetAddress(): InetAddress {
    return if (isIpV4) {
      InetAddress.getByAddress(ipBytes)
    } else {
      Inet6Address.getByAddress(null, ipBytes, scopeId)
    }
  }

  fun toInetSocketAddress(): InetSocketAddress {
    return InetSocketAddress(toInetAddress(), port)
  }

  override fun equals(other: Any?): Boolean {
    if (this === other) return true
    if (other !is PlatformSocketAddress) return false
    if (isIpV4 != other.isIpV4) return false
    if (!ipBytes.contentEquals(other.ipBytes)) return false
    if (scopeId != other.scopeId) return false
    if (port != other.port) return false
    return true
  }

  override fun hashCode(): Int {
    var result = isIpV4.hashCode()
    result = 31 * result + ipBytes.contentHashCode()
    result = 31 * result + scopeId
    result = 31 * result + port
    return result
  }

  companion object {
    const val METADATA_BUF_SIZE: Int = 28
    const val TOTAL_DATA_LENGTH_SIZE: Int = 4
    const val IP_LEN_OFFSET: Int = 0
    const val IP_ADDR_OFFSET: Int = 4
    const val IPV4_ADDR_LEN: Int = 4
    const val IPV6_ADDR_LEN: Int = 16
    const val PORT_OFFSET: Int = 20
    const val SCOPE_ID_OFFSET: Int = 24

    fun fromByteBuffer(buffer: ByteBuffer): PlatformSocketAddress {
      if (buffer.remaining() != METADATA_BUF_SIZE) {
        throw IllegalArgumentException(
          "Buffer length must be $METADATA_BUF_SIZE bytes, but was ${buffer.remaining()}"
        )
      }
      buffer.order(ByteOrder.BIG_ENDIAN)
      val len = buffer.int
      if (len != IPV4_ADDR_LEN && len != IPV6_ADDR_LEN) {
        throw IllegalArgumentException(
          "Unsupported IP address length: $len (only $IPV4_ADDR_LEN for IPv4 and $IPV6_ADDR_LEN for IPv6 are supported)"
        )
      }
      val ipBytes = ByteArray(len)
      buffer.get(ipBytes)
      val padLen = IPV6_ADDR_LEN - len
      if (padLen > 0) {
        val pad = ByteArray(padLen)
        buffer.get(pad)
      }
      val port = buffer.int
      val scopeId = buffer.int
      return PlatformSocketAddress(
        isIpV4 = (len == IPV4_ADDR_LEN),
        ipBytes = ipBytes,
        scopeId = scopeId,
        port = port,
      )
    }

    fun fromInetAddress(address: InetAddress?, port: Int): PlatformSocketAddress {
      val ipBytes = address?.address ?: ByteArray(IPV4_ADDR_LEN)
      val isIpV4 = ipBytes.size == IPV4_ADDR_LEN
      val scopeId = if (address is Inet6Address) address.scopeId else 0
      return PlatformSocketAddress(isIpV4, ipBytes, scopeId, port)
    }

    fun fromInetSocketAddress(address: InetSocketAddress): PlatformSocketAddress {
      return fromInetAddress(address.address, address.port)
    }

    fun writeToBuffer(buffer: ByteBuffer, address: InetAddress?, port: Int) {
      if (buffer.remaining() < METADATA_BUF_SIZE) {
        throw IllegalArgumentException(
          "Buffer length must be more than  $METADATA_BUF_SIZE bytes, but was ${buffer.remaining()}"
        )
      }
      buffer.order(ByteOrder.BIG_ENDIAN)
      if (address == null) {
        buffer.putInt(IPV4_ADDR_LEN)
        for (i in 0 until IPV6_ADDR_LEN) {
          buffer.put(0.toByte())
        }
        buffer.putInt(port)
        buffer.putInt(0)
      } else {
        val ipBytes = address.address
        val len = ipBytes.size
        buffer.putInt(len)
        buffer.put(ipBytes, 0, len)
        for (i in len until IPV6_ADDR_LEN) {
          buffer.put(0.toByte())
        }
        buffer.putInt(port)
        val scopeId = if (address is Inet6Address) address.scopeId else 0
        buffer.putInt(scopeId)
      }
    }
  }
}

/** Platform-specific interface for UDP socket operations for NearbyCore. */
interface PlatformUdpSocket {
  /** Returns the underlying [ParcelFileDescriptor] associated with this socket. */
  fun getParcelFileDescriptor(): ParcelFileDescriptor

  /**
   * Returns the [InputStream] for reading data from the socket.
   *
   * Note: The default implementation wraps the underlying [ParcelFileDescriptor] in an
   * [ParcelFileDescriptor.AutoCloseInputStream]. Closing the returned stream will close the
   * underlying descriptor. Callers should typically obtain this stream once per socket lifecycle.
   */
  fun reader(): InputStream = ParcelFileDescriptor.AutoCloseInputStream(getParcelFileDescriptor())

  /**
   * Returns the [OutputStream] for writing data to the socket.
   *
   * Note: The default implementation wraps the underlying [ParcelFileDescriptor] in an
   * [ParcelFileDescriptor.AutoCloseOutputStream]. Closing the returned stream will close the
   * underlying descriptor. Callers should typically obtain this stream once per socket lifecycle.
   */
  fun writer(): OutputStream = ParcelFileDescriptor.AutoCloseOutputStream(getParcelFileDescriptor())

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
