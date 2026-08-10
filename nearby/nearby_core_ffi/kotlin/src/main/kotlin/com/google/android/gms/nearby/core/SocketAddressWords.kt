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

import java.nio.ByteBuffer

/**
 * Represents the 4 words (28 bytes of [PlatformSocketAddress] metadata buffer) used for fast
 * address comparison without heap allocation.
 */
data class SocketAddressWords(val word0: Long, val word1: Long, val word2: Long, val word3: Int) {

  /** Checks if the current position of [metaBuf] matches these 4 words. */
  fun matches(metaBuf: ByteBuffer): Boolean {
    if (metaBuf.remaining() != PlatformSocketAddress.METADATA_BUF_SIZE) {
      return false
    }
    val pos = metaBuf.position()
    return metaBuf.getLong(pos) == word0 &&
      metaBuf.getLong(pos + LONG_TYPE_SIZE) == word1 &&
      metaBuf.getLong(pos + 2 * LONG_TYPE_SIZE) == word2 &&
      metaBuf.getInt(pos + 3 * LONG_TYPE_SIZE) == word3
  }

  companion object {
    private const val LONG_TYPE_SIZE = 8

    /** Constructs a [SocketAddressWords] instance from the given [metaBuf]. */
    fun fromByteBuffer(metaBuf: ByteBuffer): SocketAddressWords {
      return if (metaBuf.remaining() == PlatformSocketAddress.METADATA_BUF_SIZE) {
        val pos = metaBuf.position()
        SocketAddressWords(
          metaBuf.getLong(pos),
          metaBuf.getLong(pos + LONG_TYPE_SIZE),
          metaBuf.getLong(pos + 2 * LONG_TYPE_SIZE),
          metaBuf.getInt(pos + 3 * LONG_TYPE_SIZE),
        )
      } else {
        SocketAddressWords(0L, 0L, 0L, 0)
      }
    }
  }
}
