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
import com.google.android.gms.nearby.betocore.ffi.ScreenStateFfi
import com.google.android.gms.nearby.betocore.ffi.ScreenStateObserver
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.channels.Channel

/**
 * Core implementation of the [ScreenStateObserver] interface.
 *
 * This class translates platform-specific screen state events into FFI-friendly ones.
 */
class CoreSystemObserver(private val platformSystemObserver: PlatformSystemObserver) :
  ScreenStateObserver {

  private var isFirstCall = true
  private var lastState: ScreenState? = null
  private val eventChannel = Channel<ScreenState>(Channel.UNLIMITED)

  constructor(context: Context) : this(AndroidSystemObserver(context))

  private val observer =
    object : ScreenObserver {
      override fun onScreenStateChange(state: ScreenState) {
        Log.d(TAG, "Received screen state change from platform: $state")
        // This will wake up the suspended onScreenStateChange() call below.
        val unused = eventChannel.trySend(state)
      }
    }

  /**
   * Stops the observer, closes the event channel, and unregisters from the platform. This will
   * cause any active [onScreenStateChange] call to resume and return null.
   */
  fun stop() {
    Log.i(TAG, "Stopping CoreSystemObserver")
    eventChannel.close()
    platformSystemObserver.unregisterScreenObserver(observer)
  }

  override suspend fun onScreenStateChange(): ScreenStateFfi? {
    return try {
      if (isFirstCall) {
        Log.i(TAG, "onScreenStateChange: First call, registering platform observer")
        platformSystemObserver.registerScreenObserver(observer)
        val initial = platformSystemObserver.getCurrentScreenState()
        Log.d(TAG, "onScreenStateChange: Initial platform state: $initial")
        lastState = initial
        isFirstCall = false
        return mapState(initial)
      }

      Log.d(TAG, "onScreenStateChange: Waiting for next state...")
      // receive() is a suspending function (non-blocking). It will resume when:
      // 1. A new state arrives in the channel.
      // 2. stop() is called (closing the channel).
      // 3. The calling coroutine is cancelled by the Rust/FFI layer.
      var next = eventChannel.receive()

      // Skip identical states to match observe_screen_state behavior.
      while (next == lastState) {
        Log.v(TAG, "onScreenStateChange: Skipping duplicate state: $next")
        next = eventChannel.receive()
      }
      Log.i(TAG, "onScreenStateChange: State changed from $lastState to $next")
      lastState = next
      mapState(next)
    } catch (e: Exception) {
      if (e is CancellationException) {
        Log.i(TAG, "onScreenStateChange: Coroutine was cancelled")
      } else {
        Log.e(TAG, "onScreenStateChange: Error occurred", e)
      }
      // Cleanup on any error or cancellation.
      platformSystemObserver.unregisterScreenObserver(observer)
      // Returning null signals the Rust core while let loop to terminate.
      null
    }
  }

  private fun mapState(state: ScreenState): ScreenStateFfi {
    return when (state) {
      ScreenState.UNLOCKED -> ScreenStateFfi.UNLOCKED
      ScreenState.LOCKED -> ScreenStateFfi.LOCKED
      ScreenState.OFF -> ScreenStateFfi.OFF
    }
  }

  companion object {
    private const val TAG = "CoreSystemObserver"
  }
}
