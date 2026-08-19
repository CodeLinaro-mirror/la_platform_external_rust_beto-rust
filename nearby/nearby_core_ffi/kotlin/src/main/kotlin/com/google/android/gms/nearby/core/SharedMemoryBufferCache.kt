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

import android.os.Build
import android.os.SharedMemory
import android.system.ErrnoException
import androidx.annotation.RequiresApi
import java.io.Closeable
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * Wrapper holding a [SharedMemory] instance along with its mapped [ByteBuffer].
 *
 * Ensures proper clearing/unmapping and closing of underlying kernel resources.
 */
@RequiresApi(Build.VERSION_CODES.O_MR1)
class MappedSharedMemoryBuffer(
  val sharedMemory: SharedMemory,
  val buffer: ByteBuffer,
  val readOnly: Boolean,
) : Closeable {

  companion object {
    fun mapReadOnly(shmem: SharedMemory): MappedSharedMemoryBuffer {
      val buf = shmem.mapReadOnly().apply { order(ByteOrder.BIG_ENDIAN) }
      return MappedSharedMemoryBuffer(shmem, buf, readOnly = true)
    }

    fun mapReadWrite(shmem: SharedMemory): MappedSharedMemoryBuffer {
      val buf = shmem.mapReadWrite().apply { order(ByteOrder.BIG_ENDIAN) }
      return MappedSharedMemoryBuffer(shmem, buf, readOnly = false)
    }
  }

  fun unmap() {
    try {
      SharedMemory.unmap(buffer)
    } catch (e: ErrnoException) {} catch (e: IllegalArgumentException) {}
  }

  override fun close() {
    unmap()
    sharedMemory.close()
  }
}

/**
 * Single-slot cache for mapping a [SharedMemory] instance to a [ByteBuffer].
 *
 * Reuses the mapped buffer if the same [SharedMemory] instance (by object identity) is requested
 * sequentially, avoiding expensive syscall overhead (`mmap` / `munmap`).
 */
@RequiresApi(Build.VERSION_CODES.O_MR1)
class SharedMemoryBufferCache(
  private val readOnly: Boolean,
  private val closeSharedMemoryOnEvict: Boolean = false,
) {
  @Volatile private var cached: MappedSharedMemoryBuffer? = null

  /**
   * Returns a duplicate [ByteBuffer] mapped from [shmem].
   *
   * If [shmem] matches the currently cached instance, its existing mapping is reused.
   */
  fun getOrMap(shmem: SharedMemory): ByteBuffer {
    val current = cached
    if (current != null && current.sharedMemory === shmem) {
      val buf = current.buffer.duplicate()
      buf.clear()
      buf.order(ByteOrder.BIG_ENDIAN)
      return buf
    }
    if (closeSharedMemoryOnEvict) {
      current?.close()
    } else {
      current?.unmap()
    }
    val next =
      if (readOnly) {
        MappedSharedMemoryBuffer.mapReadOnly(shmem)
      } else {
        MappedSharedMemoryBuffer.mapReadWrite(shmem)
      }
    cached = next
    val duplicate = next.buffer.duplicate()
    duplicate.clear()
    duplicate.order(ByteOrder.BIG_ENDIAN)
    return duplicate
  }

  /** Returns whether [shmem] is currently the cached instance. */
  fun isCached(shmem: SharedMemory): Boolean = cached?.sharedMemory === shmem

  /** Unmaps and optionally closes the cached shared memory buffer. */
  fun close() {
    val current = cached
    cached = null
    if (closeSharedMemoryOnEvict) {
      current?.close()
    } else {
      current?.unmap()
    }
  }
}

/**
 * Thread-safe bounded pool of [SharedMemory] and [MappedSharedMemoryBuffer] instances.
 *
 * Reuses allocated shared memory allocations across socket operations to minimize garbage
 * collection and `memfd_create` overhead while preventing unbounded memory usage.
 */
@RequiresApi(Build.VERSION_CODES.O_MR1)
class BoundedSharedMemoryPool(
  private val prefix: String,
  private val defaultSize: Int = 2048,
  private val maxPoolSize: Int = 4,
) {
  private val mappedPool = ConcurrentLinkedQueue<MappedSharedMemoryBuffer>()
  private val unmappedPool = ConcurrentLinkedQueue<SharedMemory>()

  /** Acquires a read/write [MappedSharedMemoryBuffer] with at least [minSize] capacity. */
  fun acquireMapped(minSize: Int): MappedSharedMemoryBuffer {
    var item = mappedPool.poll()
    while (item != null) {
      if (item.sharedMemory.size >= minSize) {
        item.buffer.clear()
        item.buffer.order(ByteOrder.BIG_ENDIAN)
        return item
      }
      item.close()
      item = mappedPool.poll()
    }
    val size = maxOf(minSize, defaultSize)
    val shmem = SharedMemory.create(prefix, size)
    return MappedSharedMemoryBuffer.mapReadWrite(shmem)
  }

  /** Releases a [MappedSharedMemoryBuffer] back to the pool or closes it if the pool is full. */
  fun releaseMapped(item: MappedSharedMemoryBuffer) {
    if (mappedPool.size < maxPoolSize) {
      mappedPool.offer(item)
    } else {
      item.close()
    }
  }

  /** Acquires an unmapped [SharedMemory] instance with at least [minSize] capacity. */
  fun acquireUnmapped(name: String, minSize: Int): SharedMemory {
    var shmem = unmappedPool.poll()
    while (shmem != null) {
      if (shmem.size >= minSize) {
        return shmem
      }
      shmem.close()
      shmem = unmappedPool.poll()
    }
    return SharedMemory.create(name, maxOf(minSize, defaultSize))
  }

  /** Releases an unmapped [SharedMemory] instance back to the pool (`shmemPool`). */
  fun releaseUnmapped(shmem: SharedMemory) {
    if (unmappedPool.size < maxPoolSize) {
      unmappedPool.offer(shmem)
    } else {
      shmem.close()
    }
  }

  /** Closes all pooled mapped and unmapped instances. */
  fun closeAll() {
    var mapped = mappedPool.poll()
    while (mapped != null) {
      mapped.close()
      mapped = mappedPool.poll()
    }
    var unmapped = unmappedPool.poll()
    while (unmapped != null) {
      unmapped.close()
      unmapped = unmappedPool.poll()
    }
  }
}
