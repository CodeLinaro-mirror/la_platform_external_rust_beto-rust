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

import android.annotation.SuppressLint
import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.PowerManager
import android.util.Log

/**
 * Android implementation of the [PlatformSystemObserver] interface.
 *
 * This class is used to observe system events such as screen state changes on Android and register
 * observers to handle these events.
 */
class AndroidSystemObserver(private val context: Context) : PlatformSystemObserver {

  private val lock = Any()
  private val screenObservers = mutableSetOf<ScreenObserver>()
  private var screenStateReceiver: BroadcastReceiver? = null

  private val powerManager = context.getSystemService(Context.POWER_SERVICE) as PowerManager
  private val keyguardManager =
    context.getSystemService(Context.KEYGUARD_SERVICE) as KeyguardManager

  override fun getCurrentScreenState(): ScreenState {
    return if (!powerManager.isInteractive) {
      ScreenState.OFF
    } else if (keyguardManager.isKeyguardLocked) {
      ScreenState.LOCKED
    } else {
      ScreenState.UNLOCKED
    }
  }

  override fun registerScreenObserver(observer: ScreenObserver) {
    synchronized(lock) {
      if (screenObservers.isEmpty()) {
        registerReceiver()
      }
      screenObservers.add(observer)
    }
  }

  override fun unregisterScreenObserver(observer: ScreenObserver) {
    synchronized(lock) {
      screenObservers.remove(observer)
      if (screenObservers.isEmpty()) {
        unregisterReceiver()
      }
    }
  }

  @SuppressLint("UnprotectedReceiver")
  private fun registerReceiver() {
    val receiver =
      object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
          val newState =
            if (intent.action == Intent.ACTION_USER_PRESENT) {
              ScreenState.UNLOCKED
            } else {
              getCurrentScreenState()
            }
          Log.i(TAG, "Screen state changed: $newState (Action: ${intent.action})")
          synchronized(lock) { screenObservers.forEach { it.onScreenStateChange(newState) } }
        }
      }
    val filter =
      IntentFilter().apply {
        addAction(Intent.ACTION_SCREEN_ON)
        addAction(Intent.ACTION_SCREEN_OFF)
        addAction(Intent.ACTION_USER_PRESENT)
      }
    context.registerReceiver(receiver, filter)
    screenStateReceiver = receiver
  }

  private fun unregisterReceiver() {
    screenStateReceiver?.let {
      try {
        context.unregisterReceiver(it)
      } catch (e: IllegalArgumentException) {
        Log.w(TAG, "Receiver not registered", e)
      }
      screenStateReceiver = null
    }
  }

  companion object {
    private const val TAG = "AndroidSystemObserver"
  }
}
