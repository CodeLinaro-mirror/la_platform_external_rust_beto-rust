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
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import java.io.BufferedInputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.InputStream
import java.io.OutputStream
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.SocketAddress
import java.net.SocketException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.Future

/** Android implementation of the [PlatformUdpSocket] interface using ParcelFileDescriptor. */
class AndroidUdpSocket(
  context: Context? = null,
  private val socket: DatagramSocket,
  private val serverInput: InputStream,
  private val serverOutput: OutputStream,
  private val clientInput: InputStream? = null,
  private val clientOutput: OutputStream? = null,
  private val clientPfd: ParcelFileDescriptor? = null,
  private val serverPfd: ParcelFileDescriptor? = null,
  private val executor: ExecutorService = DEFAULT_EXECUTOR,
) : PlatformUdpSocket {

  constructor(
    context: Context? = null,
    socket: DatagramSocket,
    socketPfd: Array<ParcelFileDescriptor> = createConfiguredSocketPair(),
    executor: ExecutorService = DEFAULT_EXECUTOR,
  ) : this(
    context = context,
    socket = socket,
    serverInput = ParcelFileDescriptor.AutoCloseInputStream(socketPfd[1]),
    serverOutput = ParcelFileDescriptor.AutoCloseOutputStream(socketPfd[1]),
    clientPfd = socketPfd[0],
    serverPfd = socketPfd[1],
    executor = executor,
  )

  private class PeerAddressCache {
    class Entry(val words: SocketAddressWords, val socketAddress: InetSocketAddress)

    @Volatile private var cachedEntry: Entry? = null

    fun getSocketAddress(metaBuf: ByteBuffer): InetSocketAddress {
      val current = cachedEntry
      if (current != null && current.words.matches(metaBuf)) {
        return current.socketAddress
      }
      val words = SocketAddressWords.fromByteBuffer(metaBuf)
      val platformAddress = PlatformSocketAddress.fromByteBuffer(metaBuf.duplicate())
      val socketAddress = platformAddress.toInetSocketAddress()
      cachedEntry = Entry(words, socketAddress)
      return socketAddress
    }
  }

  private class ChunkedStreamWriter(
    private val output: OutputStream,
    private val bufferCapacity: Int = STREAM_BUFFER_SIZE,
  ) {
    private val buffer = ByteArray(bufferCapacity)
    private var pos = 0

    private fun writeBigEndianInt(dst: ByteArray, offset: Int, value: Int) {
      dst[offset] = (value shr 24).toByte()
      dst[offset + 1] = (value shr 16).toByte()
      dst[offset + 2] = (value shr 8).toByte()
      dst[offset + 3] = value.toByte()
    }

    fun writePacket(
      metaBytes: ByteArray,
      payload: ByteArray,
      payloadOffset: Int,
      payloadLength: Int,
    ) {
      val totalSize = HEADER_SIZE + payloadLength
      if (pos + totalSize > bufferCapacity) {
        flush()
      }
      if (totalSize > bufferCapacity) {
        System.arraycopy(metaBytes, 0, buffer, 0, PlatformSocketAddress.METADATA_BUF_SIZE)
        writeBigEndianInt(buffer, PlatformSocketAddress.METADATA_BUF_SIZE, payloadLength)
        output.write(buffer, 0, HEADER_SIZE)
        output.write(payload, payloadOffset, payloadLength)
        output.flush()
        return
      }

      System.arraycopy(metaBytes, 0, buffer, pos, PlatformSocketAddress.METADATA_BUF_SIZE)
      pos += PlatformSocketAddress.METADATA_BUF_SIZE

      writeBigEndianInt(buffer, pos, payloadLength)
      pos += LENGTH_FIELD_SIZE

      System.arraycopy(payload, payloadOffset, buffer, pos, payloadLength)
      pos += payloadLength
    }

    fun flush() {
      if (pos > 0) {
        output.write(buffer, 0, pos)
        output.flush()
        pos = 0
      }
    }
  }

  @Volatile private var isClosed = false
  private val peerAddressCache = PeerAddressCache()

  private var sendFuture: Future<*>? = null
  private var receiveFuture: Future<*>? = null

  init {
    try {
      sendFuture = executor.submit { sendLoop() }
      receiveFuture = executor.submit { receiveLoop() }
    } catch (e: Throwable) {
      close()
      throw e
    }
  }

  override fun reader(): InputStream = clientInput ?: super.reader()

  override fun writer(): OutputStream = clientOutput ?: super.writer()

  override fun getParcelFileDescriptor(): ParcelFileDescriptor =
    checkNotNull(clientPfd) { "clientPfd is null" }

  private fun sendLoop() {
    val channel =
      checkNotNull(socket.channel) { "DatagramSocket must have an existing DatagramChannel" }
    val dataInput = DataInputStream(BufferedInputStream(serverInput, STREAM_BUFFER_SIZE))
    val headerBytes = ByteArray(HEADER_SIZE)
    val headerBuffer = ByteBuffer.wrap(headerBytes).apply { order(ByteOrder.BIG_ENDIAN) }
    var payloadBytes = ByteArray(MAX_PACKET_SIZE)
    var payloadBuffer = ByteBuffer.wrap(payloadBytes)
    var lastRecoverableLogTimeMs = -RECOVERABLE_EXCEPTIONS_LOG_THROTTLE_INTERVAL_MS
    var suppressedRecoverableCount = 0

    try {
      while (!isClosed && !Thread.currentThread().isInterrupted && !socket.isClosed) {
        headerBuffer.clear()
        try {
          dataInput.readFully(headerBytes, 0, HEADER_SIZE)
        } catch (e: EOFException) {
          break
        }
        val packetSize = headerBuffer.getInt(PlatformSocketAddress.METADATA_BUF_SIZE)
        if (packetSize < 0 || packetSize > MAX_PACKET_SIZE) {
          Log.w(TAG, "Invalid packet size in sendLoop: $packetSize")
          break
        }
        if (payloadBytes.size < packetSize) {
          payloadBytes = ByteArray(packetSize)
          payloadBuffer = ByteBuffer.wrap(payloadBytes)
        }
        try {
          dataInput.readFully(payloadBytes, 0, packetSize)
        } catch (e: EOFException) {
          break
        }

        try {
          if (channel.isConnected) {
            payloadBuffer.position(0)
            payloadBuffer.limit(packetSize)
            channel.write(payloadBuffer)
          } else {
            headerBuffer.position(0)
            headerBuffer.limit(PlatformSocketAddress.METADATA_BUF_SIZE)
            val destAddress = peerAddressCache.getSocketAddress(headerBuffer)
            payloadBuffer.position(0)
            payloadBuffer.limit(packetSize)
            channel.send(payloadBuffer, destAddress)
          }
        } catch (e: Exception) {
          if (isRecoverableSendException(e)) {
            val now = SystemClock.elapsedRealtime()
            if (now - lastRecoverableLogTimeMs >= RECOVERABLE_EXCEPTIONS_LOG_THROTTLE_INTERVAL_MS) {
              if (suppressedRecoverableCount > 0) {
                Log.w(
                  TAG,
                  "Dropping packet due to recoverable send exception (suppressed $suppressedRecoverableCount similar errors)",
                  e,
                )
              } else {
                Log.w(TAG, "Dropping packet due to recoverable send exception", e)
              }
              lastRecoverableLogTimeMs = now
              suppressedRecoverableCount = 0
            } else {
              suppressedRecoverableCount++
            }
          } else {
            if (
              !isClosed &&
                !Thread.currentThread().isInterrupted &&
                !socket.isClosed &&
                channel.isOpen
            ) {
              Log.w(TAG, "sendLoop exiting due to exception: ${e.message}", e)
            }
            break
          }
        }
      }
    } catch (e: Exception) {
      if (!isClosed && !Thread.currentThread().isInterrupted && !socket.isClosed) {
        Log.w(TAG, "sendLoop exiting due to exception: ${e.message}", e)
      }
    } finally {
      try {
        serverInput.close()
      } catch (e: Exception) {}
    }
  }

  private fun isRecoverableSendException(e: Exception): Boolean {
    if (isClosed || socket.isClosed || socket.channel?.isOpen != true) {
      return false
    }
    if (e is SocketException) {
      return true
    }
    var current: Throwable? = e
    while (current != null) {
      if (current is ErrnoException) {
        val errno = current.errno
        if (
          errno == OsConstants.ENETUNREACH ||
            errno == OsConstants.EHOSTUNREACH ||
            errno == OsConstants.ENOBUFS ||
            errno == OsConstants.EAGAIN
        ) {
          return true
        }
      }
      current = current.cause
    }
    return false
  }

  private fun receiveLoop() {
    val channel =
      checkNotNull(socket.channel) { "DatagramSocket must have an existing DatagramChannel" }
    val writer = ChunkedStreamWriter(serverOutput, STREAM_BUFFER_SIZE)
    val receiveBuf = ByteBuffer.allocateDirect(MAX_PACKET_SIZE)
    val packetData = ByteArray(MAX_PACKET_SIZE)
    val metaBytes = ByteArray(PlatformSocketAddress.METADATA_BUF_SIZE)
    val metaBuffer = ByteBuffer.wrap(metaBytes)

    try {
      while (!isClosed && !Thread.currentThread().isInterrupted && !socket.isClosed) {
        receiveBuf.clear()
        val senderAddress: SocketAddress?
        val packetLength: Int

        if (channel.isConnected) {
          val bytesRead = channel.read(receiveBuf)
          if (bytesRead < 0) {
            Log.w(TAG, "Channel closed by peer, exiting receive loop")
            break
          }
          if (bytesRead == 0) continue
          senderAddress = channel.remoteAddress
          packetLength = bytesRead
        } else {
          senderAddress = channel.receive(receiveBuf)
          if (senderAddress == null) continue
          packetLength = receiveBuf.position()
        }
        if (senderAddress !is InetSocketAddress) continue
        receiveBuf.flip()
        receiveBuf.get(packetData, 0, packetLength)

        metaBuffer.clear()
        PlatformSocketAddress.writeToBuffer(metaBuffer, senderAddress.address, senderAddress.port)

        writer.writePacket(metaBytes, packetData, 0, packetLength)
        writer.flush()
      }
    } catch (e: Exception) {
      if (
        !isClosed && !Thread.currentThread().isInterrupted && !socket.isClosed && channel.isOpen
      ) {
        Log.w(TAG, "receiveLoop exiting due to exception: ${e.message}", e)
      }
    } finally {
      try {
        writer.flush()
      } catch (e: Exception) {}
      try {
        serverOutput.close()
      } catch (e: Exception) {}
    }
  }

  override fun localAddr(): PlatformSocketAddress {
    val localSocketAddress =
      if (socket.isClosed) null else (socket.channel?.localAddress as? InetSocketAddress)
    val address = localSocketAddress?.address ?: socket.localAddress
    val port = localSocketAddress?.port ?: socket.localPort
    return PlatformSocketAddress.fromInetAddress(address, port)
  }

  override fun peerAddr(): PlatformSocketAddress? {
    val remoteSocketAddress =
      if (socket.isClosed) null else (socket.channel?.remoteAddress as? InetSocketAddress)
    if (remoteSocketAddress != null) {
      return PlatformSocketAddress.fromInetSocketAddress(remoteSocketAddress)
    }
    val address = socket.inetAddress ?: return null
    return PlatformSocketAddress.fromInetAddress(address, socket.port)
  }

  override fun close() {
    if (isClosed) return
    isClosed = true
    try {
      clientInput?.close()
    } catch (e: Exception) {}
    try {
      clientOutput?.close()
    } catch (e: Exception) {}
    try {
      serverInput.close()
    } catch (e: Exception) {}
    try {
      serverOutput.close()
    } catch (e: Exception) {}
    try {
      clientPfd?.close()
    } catch (e: Exception) {}
    try {
      serverPfd?.close()
    } catch (e: Exception) {}
    try {
      socket.channel?.close()
    } catch (e: Exception) {}
    try {
      socket.close()
    } catch (e: Exception) {}
    sendFuture?.cancel(true)
    receiveFuture?.cancel(true)
  }

  companion object {
    private const val TAG = "AndroidUdpSocket"
    private val DEFAULT_EXECUTOR: ExecutorService by lazy {
      Executors.newCachedThreadPool { runnable -> Thread(runnable, "AndroidUdpSocket-Worker") }
    }
    private const val SOCKET_BUFFER_SIZE = 1024 * 1024 // 1 MB
    private const val STREAM_BUFFER_SIZE = 65536 // 64 KB
    private const val MAX_PACKET_SIZE = 65536 // 64 KB
    private const val RECOVERABLE_EXCEPTIONS_LOG_THROTTLE_INTERVAL_MS = 5000L // 5 seconds
    private const val LENGTH_FIELD_SIZE = PlatformSocketAddress.TOTAL_DATA_LENGTH_SIZE
    private const val HEADER_SIZE = PlatformSocketAddress.METADATA_BUF_SIZE + LENGTH_FIELD_SIZE

    fun createConfiguredSocketPair(): Array<ParcelFileDescriptor> {
      val pair = ParcelFileDescriptor.createSocketPair()
      configureSocketBufferSize(pair[0], SOCKET_BUFFER_SIZE)
      configureSocketBufferSize(pair[1], SOCKET_BUFFER_SIZE)
      return pair
    }

    fun configureSocketBufferSize(pfd: ParcelFileDescriptor?, bufferSize: Int) {
      if (pfd == null) return
      if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.O) {
        try {
          Os.setsockoptInt(
            pfd.fileDescriptor,
            OsConstants.SOL_SOCKET,
            OsConstants.SO_SNDBUF,
            bufferSize,
          )
          Os.setsockoptInt(
            pfd.fileDescriptor,
            OsConstants.SOL_SOCKET,
            OsConstants.SO_RCVBUF,
            bufferSize,
          )
        } catch (e: Throwable) {
          // Ignored on non-Linux or mock environments
        }
      }
    }
  }
}
