/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.core

import android.content.Context
import android.os.ParcelFileDescriptor
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.google.common.truth.Truth.assertThat
import java.io.InputStream
import java.io.PipedInputStream
import java.io.PipedOutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.channels.DatagramChannel
import java.util.concurrent.Executors
import kotlinx.coroutines.test.runTest
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AndroidUdpSocketTest {

  private fun createLoopbackChannel(): DatagramChannel {
    val channel = DatagramChannel.open()
    channel.bind(InetSocketAddress(InetAddress.getLoopbackAddress(), 0))
    return channel
  }

  private fun createTestUdpSocket(
    context: Context,
    channel: DatagramChannel,
    pfd: ParcelFileDescriptor? = null,
    executor: java.util.concurrent.ExecutorService? = null,
  ): AndroidUdpSocket {
    val clientToServerOut = PipedOutputStream()
    val clientToServerIn = PipedInputStream(clientToServerOut, 65536)
    val serverToClientOut = PipedOutputStream()
    val serverToClientIn = PipedInputStream(serverToClientOut, 65536)
    return if (executor != null) {
      AndroidUdpSocket(
        context = context,
        socket = channel.socket(),
        clientInput = serverToClientIn,
        clientOutput = clientToServerOut,
        serverInput = clientToServerIn,
        serverOutput = serverToClientOut,
        clientPfd = pfd,
        executor = executor,
      )
    } else {
      AndroidUdpSocket(
        context = context,
        socket = channel.socket(),
        clientInput = serverToClientIn,
        clientOutput = clientToServerOut,
        serverInput = clientToServerIn,
        serverOutput = serverToClientOut,
        clientPfd = pfd,
      )
    }
  }

  private fun readFully(input: InputStream, buffer: ByteArray, offset: Int, length: Int): Boolean {
    var bytesRead = 0
    while (bytesRead < length) {
      val count = input.read(buffer, offset + bytesRead, length - bytesRead)
      if (count < 0) return false
      bytesRead += count
    }
    return true
  }

  private fun writeFrame(
    writer: java.io.OutputStream,
    destAddr: PlatformSocketAddress,
    payload: ByteArray,
  ) {
    val headerSize =
      PlatformSocketAddress.METADATA_BUF_SIZE + PlatformSocketAddress.TOTAL_DATA_LENGTH_SIZE
    val frameBytes = ByteArray(headerSize + payload.size)
    val frameBuffer = ByteBuffer.wrap(frameBytes).apply { order(ByteOrder.BIG_ENDIAN) }

    frameBuffer.position(0)
    destAddr.toByteBuffer(frameBuffer)
    frameBuffer.position(PlatformSocketAddress.METADATA_BUF_SIZE)
    frameBuffer.putInt(payload.size)
    System.arraycopy(payload, 0, frameBytes, headerSize, payload.size)

    writer.write(frameBytes)
    writer.flush()
  }

  private fun readFrame(reader: InputStream): Pair<PlatformSocketAddress, ByteArray> {
    val headerSize =
      PlatformSocketAddress.METADATA_BUF_SIZE + PlatformSocketAddress.TOTAL_DATA_LENGTH_SIZE
    val recvHeader = ByteArray(headerSize)
    val readHeaderSuccess = readFully(reader, recvHeader, 0, headerSize)
    assertThat(readHeaderSuccess).isTrue()

    val recvHeaderBuf = ByteBuffer.wrap(recvHeader).apply { order(ByteOrder.BIG_ENDIAN) }
    val metaBuf =
      recvHeaderBuf.duplicate().apply { limit(PlatformSocketAddress.METADATA_BUF_SIZE) }
    val senderAddr = PlatformSocketAddress.fromByteBuffer(metaBuf)

    recvHeaderBuf.position(PlatformSocketAddress.METADATA_BUF_SIZE)
    val payloadLen = recvHeaderBuf.int

    val recvPayload = ByteArray(payloadLen)
    val readPayloadSuccess = readFully(reader, recvPayload, 0, payloadLen)
    assertThat(readPayloadSuccess).isTrue()

    return Pair(senderAddr, recvPayload)
  }

  @Test
  fun unconnectedSocket_sendAndReceive_success() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channelA = createLoopbackChannel()
    val channelB = createLoopbackChannel()
    val socketA = createTestUdpSocket(context, channelA)
    val socketB = createTestUdpSocket(context, channelB)

    try {
      val localA = socketA.localAddr()
      assertThat(localA.port).isEqualTo(channelA.socket().localPort)
      assertThat(socketA.peerAddr()).isNull()

      val destAddr =
        PlatformSocketAddress.fromInetAddress(
          InetAddress.getLoopbackAddress(),
          channelB.socket().localPort,
        )

      val msg = "Hello UDP via PFD stream".toByteArray()

      // Send packet A -> B
      writeFrame(socketA.writer(), destAddr, msg)

      // Receive packet on B
      val (senderAddr, recvPayload) = readFrame(socketB.reader())
      assertThat(senderAddr.port).isEqualTo(channelA.socket().localPort)
      assertThat(recvPayload).isEqualTo(msg)

      // Send packet 2: A -> B with same destAddr to test PeerAddressCache hit
      writeFrame(socketA.writer(), destAddr, msg)

      val (senderAddr2, recvPayload2) = readFrame(socketB.reader())
      assertThat(senderAddr2.port).isEqualTo(channelA.socket().localPort)
      assertThat(recvPayload2).isEqualTo(msg)
    } finally {
      socketA.close()
      socketB.close()
      channelA.close()
      channelB.close()
    }
  }

  @Test
  fun connectedSocket_sendAndReceive_success() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channelA = createLoopbackChannel()
    val channelB = createLoopbackChannel()
    channelA.connect(
      InetSocketAddress(InetAddress.getLoopbackAddress(), channelB.socket().localPort)
    )
    channelB.connect(
      InetSocketAddress(InetAddress.getLoopbackAddress(), channelA.socket().localPort)
    )

    val socketA = createTestUdpSocket(context, channelA)
    val socketB = createTestUdpSocket(context, channelB)

    try {
      val peerA = socketA.peerAddr()
      assertThat(peerA).isNotNull()
      assertThat(peerA!!.port).isEqualTo(channelB.socket().localPort)

      val msg = "Connected UDP stream".toByteArray()
      val dummyAddr = PlatformSocketAddress(true, ByteArray(4), 0, 0)

      writeFrame(socketA.writer(), dummyAddr, msg)

      val (senderAddr, recvPayload) = readFrame(socketB.reader())
      assertThat(senderAddr.port).isEqualTo(channelA.socket().localPort)
      assertThat(recvPayload).isEqualTo(msg)
    } finally {
      socketA.close()
      socketB.close()
      channelA.close()
      channelB.close()
    }
  }

  @Test
  fun getParcelFileDescriptor_returnsValidDescriptor() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channel = createLoopbackChannel()
    val pipe = ParcelFileDescriptor.createPipe()
    val socket = createTestUdpSocket(context, channel, pipe[0])
    try {
      val pfd = socket.getParcelFileDescriptor()
      assertThat(pfd).isNotNull()
      assertThat(pfd.fileDescriptor).isNotNull()
    } finally {
      socket.close()
      pipe[1].close()
      channel.close()
    }
  }

  @Test
  fun largePacket_sendAndReceive_success() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channelA = createLoopbackChannel()
    val channelB = createLoopbackChannel()
    val socketA = createTestUdpSocket(context, channelA)
    val socketB = createTestUdpSocket(context, channelB)

    try {
      val destAddr =
        PlatformSocketAddress.fromInetAddress(
          InetAddress.getLoopbackAddress(),
          channelB.socket().localPort,
        )

      val msg = ByteArray(32768) { (it % 256).toByte() }

      writeFrame(socketA.writer(), destAddr, msg)

      val (senderAddr, recvPayload) = readFrame(socketB.reader())
      assertThat(senderAddr.port).isEqualTo(channelA.socket().localPort)
      assertThat(recvPayload).isEqualTo(msg)
    } finally {
      socketA.close()
      socketB.close()
      channelA.close()
      channelB.close()
    }
  }

  @Test
  fun customExecutor_injected_successfullyHandlesPackets() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channelA = createLoopbackChannel()
    val channelB = createLoopbackChannel()
    val customExecutor = Executors.newCachedThreadPool()
    val socketA = createTestUdpSocket(context, channelA, executor = customExecutor)
    val socketB = createTestUdpSocket(context, channelB, executor = customExecutor)

    try {
      val destAddr =
        PlatformSocketAddress.fromInetAddress(
          InetAddress.getLoopbackAddress(),
          channelB.socket().localPort,
        )

      val msg = "Testing with custom executor".toByteArray()

      writeFrame(socketA.writer(), destAddr, msg)

      val (senderAddr, recvPayload) = readFrame(socketB.reader())
      assertThat(senderAddr.port).isEqualTo(channelA.socket().localPort)
      assertThat(recvPayload).isEqualTo(msg)
    } finally {
      socketA.close()
      socketB.close()
      channelA.close()
      channelB.close()
      customExecutor.shutdownNow()
    }
  }

  @Test
  fun doubleClose_doesNotThrow() = runTest {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val channel = createLoopbackChannel()
    val socket = createTestUdpSocket(context, channel)
    socket.close()
    socket.close()
    channel.close()
  }
}
