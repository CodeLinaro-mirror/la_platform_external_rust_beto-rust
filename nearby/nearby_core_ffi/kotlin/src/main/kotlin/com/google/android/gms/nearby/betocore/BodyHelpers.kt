/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package com.google.android.gms.nearby.betocore

import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.SharedMemory
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import androidx.annotation.RequiresApi
import com.google.android.gms.nearby.betocore.ffi.HttpBodyFfi
import com.google.android.gms.nearby.betocore.ffi.HttpBodyStreamReader
import com.google.android.gms.nearby.betocore.ffi.createShmBodyReader
import java.io.FileDescriptor
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.channels.Channels
import java.nio.channels.ReadableByteChannel
import kotlinx.coroutines.launch

private const val F_SETPIPE_SZ = 1031
private const val PIPE_CAPACITY_BYTES = 1024 * 1024
private const val BUFFER_SIZE_BYTES = 256 * 1024

/**
 * An adapter that wraps an [InputStream] and implements the [HttpBodyStreamReader] callback
 * interface for Rust to read the request body asynchronously.
 */
class InputStreamHttpBodyStreamReader(private val inputStream: InputStream) : HttpBodyStreamReader {
  private var buffer: ByteArray? = null

  override fun readNextChunk(maxBytes: UInt): ByteArray? {
    val requiredSize = minOf(maxBytes.toLong(), Int.MAX_VALUE.toLong()).toInt()
    var currentBuf = buffer
    if (currentBuf == null || currentBuf.size < requiredSize) {
      currentBuf = ByteArray(requiredSize)
      buffer = currentBuf
    }
    val bytesRead = inputStream.read(currentBuf, 0, requiredSize)
    if (bytesRead == -1) {
      return null
    }
    if (bytesRead == 0) {
      return byteArrayOf()
    }
    return currentBuf.copyOf(bytesRead)
  }
}

/**
 * Extension helper to read chunks sequentially from an [HttpBodyFfi] and write them to an
 * [OutputStream].
 *
 * This function can be called from a Kotlin coroutine to stream response/request bodies
 * asynchronously.
 */
suspend fun HttpBodyFfi.readToStream(outputStream: OutputStream, chunkSize: UInt = 16384u) {
  while (true) {
    val chunk = this.readNextChunk(chunkSize) ?: break
    if (chunk.isEmpty()) {
      break
    }
    outputStream.write(chunk)
  }
}

/**
 * Extension helper to read an [HttpBodyFfi] via an OS Pipe into an [OutputStream].
 *
 * This uses a native OS pipe file descriptor returned by [HttpBodyFfi.toPipeFd], avoiding JNI
 * callback transitions and byte array heap allocations per chunk.
 */
fun HttpBodyFfi.readToStreamViaPipe(outputStream: OutputStream) {
  val fd = this.toPipeFd()
  val pfd = ParcelFileDescriptor.adoptFd(fd)
  if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
    runCatching {
      val unused = android.system.Os.fcntlInt(pfd.fileDescriptor, F_SETPIPE_SZ, PIPE_CAPACITY_BYTES)
    }
  }
  pfd.use { parcelFd ->
    ParcelFileDescriptor.AutoCloseInputStream(parcelFd).use { inputStream ->
      val buffer = ByteArray(BUFFER_SIZE_BYTES)
      var bytesRead: Int
      while (inputStream.read(buffer).also { bytesRead = it } != -1) {
        if (bytesRead > 0) {
          outputStream.write(buffer, 0, bytesRead)
        }
      }
    }
  }
}

/**
 * Creates an [HttpBodyFfi] from an [InputStream] using an OS Pipe.
 *
 * This streams bytes from the [InputStream] into an OS pipe asynchronously, completely avoiding JNI
 * callback calls during reading in Rust.
 */
fun createPipeBodyReaderFromStream(
  inputStream: InputStream,
  onBytesTransferred: ((Long) -> Unit)? = null,
): HttpBodyFfi {
  val pipe = ParcelFileDescriptor.createPipe()
  val readPfd = pipe[0]
  val writePfd = pipe[1]
  if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
    runCatching {
      val unused1 =
        android.system.Os.fcntlInt(readPfd.fileDescriptor, F_SETPIPE_SZ, PIPE_CAPACITY_BYTES)
      val unused2 =
        android.system.Os.fcntlInt(writePfd.fileDescriptor, F_SETPIPE_SZ, PIPE_CAPACITY_BYTES)
    }
  }

  val readFd = readPfd.detachFd()
  val body = com.google.android.gms.nearby.betocore.ffi.createBodyFromFd(readFd)

  val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.IO)

  scope.launch {
    val buffer = ByteArray(BUFFER_SIZE_BYTES)
    var totalTransferred = 0L
    try {
      inputStream.use { input ->
        ParcelFileDescriptor.AutoCloseOutputStream(writePfd).use { output ->
          var bytesRead: Int
          while (input.read(buffer).also { bytesRead = it } != -1) {
            if (bytesRead > 0) {
              output.write(buffer, 0, bytesRead)
              totalTransferred += bytesRead
              onBytesTransferred?.invoke(totalTransferred)
            }
          }
          output.flush()
        }
      }
    } catch (e: Exception) {
      // Ignore closed stream or pipe
    }
  }

  return body
}

/**
 * An [InputStream] wrapper around [HttpBodyFfi] that allows reading a response body using standard
 * Java/Kotlin blocking I/O stream operations.
 *
 * It uses [kotlinx.coroutines.runBlocking] to bridge the asynchronous UniFFI calls.
 */
class HttpBodyFfiInputStream(private val body: HttpBodyFfi, private val chunkSize: UInt = 16384u) :
  InputStream() {
  private var currentChunk: ByteArray? = null
  private var cursor = 0

  override fun read(): Int {
    if (currentChunk == null || cursor >= currentChunk!!.size) {
      if (!fetchNextChunk()) {
        return -1
      }
    }
    val byte = currentChunk!![cursor].toInt() and 0xFF
    cursor++
    return byte
  }

  override fun read(b: ByteArray, off: Int, len: Int): Int {
    if (currentChunk == null || cursor >= currentChunk!!.size) {
      if (!fetchNextChunk()) {
        return -1
      }
    }
    val remaining = currentChunk!!.size - cursor
    val toCopy = Math.min(remaining, len)
    System.arraycopy(currentChunk!!, cursor, b, off, toCopy)
    cursor += toCopy
    return toCopy
  }

  private fun fetchNextChunk(): Boolean {
    val chunk = kotlinx.coroutines.runBlocking { body.readNextChunk(chunkSize) }
    if (chunk == null || chunk.isEmpty()) {
      return false
    }
    currentChunk = chunk
    cursor = 0
    return true
  }
}

/**
 * A writer for the shared memory ring buffer implemented in Kotlin.
 *
 * This mirrors the layout and synchronization logic of the Rust ShmRingBufferWriter.
 */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private class ShmRingBufferWriter(
  private val byteBuffer: ByteBuffer,
  private val eventFd: FileDescriptor,
  private val slotCount: Int,
  private val chunkSize: Int,
) {
  private val paddedSlotSize = (16 + chunkSize + 7) and 7.inv()
  private var producedSeq: Long = 1L

  init {
    byteBuffer.order(ByteOrder.nativeOrder())
    // Zero-initialize the shared memory mapping.
    val capacity = byteBuffer.capacity()
    val zeroArray = ByteArray(Math.min(capacity, 4096))
    byteBuffer.clear()
    var remaining = capacity
    while (remaining > 0) {
      val toPut = Math.min(remaining, zeroArray.size)
      byteBuffer.put(zeroArray, 0, toPut)
      remaining -= toPut
    }
  }

  /**
   * Reads from [channel] directly into the next vacant slot.
   *
   * Blocks until vacancy is available, reads up to [chunkSize] bytes, and seals the slot. Returns
   * the number of bytes read, or -1 if EOF.
   */
  fun writeFromChannel(channel: ReadableByteChannel): Int {
    while (true) {
      // 1. Check vacancy
      val consumedSeq = byteBuffer.getLong(0)
      if (producedSeq - consumedSeq <= slotCount) {
        // We have vacancy!
        val slotIdx = (producedSeq % slotCount).toInt()
        val slotOffset = 8 + slotIdx * paddedSlotSize

        // 2. Prepare ByteBuffer slice/bounds for payload
        byteBuffer.limit(slotOffset + 16 + chunkSize)
        byteBuffer.position(slotOffset + 16)

        // 3. Read directly from the channel into shared memory payload offset
        val bytesRead = channel.read(byteBuffer)

        // 4. Fill slot metadata
        if (bytesRead == -1) {
          // EOF: write 0 length, 0 status
          byteBuffer.putInt(slotOffset + 8, 0)
          byteBuffer.putInt(slotOffset + 12, 0)
        } else {
          byteBuffer.putInt(slotOffset + 8, bytesRead)
          byteBuffer.putInt(slotOffset + 12, 0)
        }

        // 5. Seal slot with producedSeq
        byteBuffer.putLong(slotOffset, producedSeq)
        producedSeq++

        // 6. Signal reader
        signalEventFd()

        // Restore ByteBuffer bounds
        byteBuffer.clear()

        return bytesRead
      }

      // Buffer is full: wait for vacancy
      consumeEventFd()

      // Double check before sleeping to avoid race condition
      val postConsumedSeq = byteBuffer.getLong(0)
      if (producedSeq - postConsumedSeq <= slotCount) {
        continue
      }

      waitEventFd()
    }
  }

  fun writeErrorStatus() {
    while (true) {
      val consumedSeq = byteBuffer.getLong(0)
      if (producedSeq - consumedSeq <= slotCount) {
        val slotIdx = (producedSeq % slotCount).toInt()
        val slotOffset = 8 + slotIdx * paddedSlotSize
        byteBuffer.putInt(slotOffset + 8, 0)
        byteBuffer.putInt(slotOffset + 12, 2) // Error status = 2
        byteBuffer.putLong(slotOffset, producedSeq)
        producedSeq++
        signalEventFd()
        return
      }
      consumeEventFd()
      val postConsumedSeq = byteBuffer.getLong(0)
      if (producedSeq - postConsumedSeq <= slotCount) {
        continue
      }
      waitEventFd()
    }
  }

  private fun signalEventFd() {
    val bytes = ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(1L).array()
    try {
      val unused = Os.write(eventFd, bytes, 0, 8)
    } catch (e: android.system.ErrnoException) {
      if (e.errno != OsConstants.EAGAIN) {
        throw java.io.IOException("Failed to write to eventfd: $e")
      }
    }
  }

  private fun consumeEventFd() {
    val bytes = ByteArray(8)
    try {
      val unused = Os.read(eventFd, bytes, 0, 8)
    } catch (e: android.system.ErrnoException) {
      if (e.errno != OsConstants.EAGAIN) {
        throw java.io.IOException("Failed to read from eventfd: $e")
      }
    }
  }

  private fun waitEventFd() {
    val pollFd =
      StructPollfd().apply {
        fd = eventFd
        events = OsConstants.POLLIN.toShort()
      }
    val pollfds = arrayOf(pollFd)
    while (true) {
      try {
        val res = Os.poll(pollfds, -1)
        if (res > 0) return
      } catch (e: android.system.ErrnoException) {
        if (e.errno != OsConstants.EINTR) {
          throw java.io.IOException("Failed to poll eventfd: $e")
        }
      }
    }
  }
}

/**
 * Helper to stream an [InputStream] using a shared memory ring buffer.
 *
 * It initiates the ring buffer reader in Rust via [createShmBodyReader], maps the shared memory fd
 * using [SharedMemory], and streams the input stream to the ring buffer in a background daemon
 * thread.
 */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
fun createShmBodyReaderFromStream(
  inputStream: InputStream,
  slotCount: UInt = 4u,
  chunkSize: UInt = 16384u,
): HttpBodyFfi {
  val shmReaderRes = createShmBodyReader(slotCount, chunkSize)

  val thread = Thread {
    val pfdShm = ParcelFileDescriptor.adoptFd(shmReaderRes.shmFd)
    val pfdEvent = ParcelFileDescriptor.adoptFd(shmReaderRes.eventFd)
    var writer: ShmRingBufferWriter? = null
    try {
      val sharedMemory = SharedMemory.fromFileDescriptor(pfdShm)
      val writeBuffer = sharedMemory.mapReadWrite()
      writer =
        ShmRingBufferWriter(
          writeBuffer,
          pfdEvent.fileDescriptor,
          slotCount.toInt(),
          chunkSize.toInt(),
        )

      val channel = Channels.newChannel(inputStream)
      while (true) {
        val bytesRead = writer.writeFromChannel(channel)
        if (bytesRead == -1) {
          break
        }
      }
    } catch (e: Exception) {
      try {
        writer?.writeErrorStatus()
      } catch (ex: Exception) {
        // ignore secondary errors
      }
    } finally {
      pfdShm.close()
      pfdEvent.close()
    }
  }
  thread.isDaemon = true
  thread.start()

  return shmReaderRes.body
}
