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

enum class ScreenState {
  /** The screen is on and unlocked. */
  UNLOCKED,
  /** The screen is on but locked. */
  LOCKED,
  /** The screen is off. */
  OFF,
}

/** Platform-specific interface for system observers for NearbyCore. */
interface ScreenObserver {
  /**
   * Called when the screen state changes.
   *
   * @param state The new screen state.
   */
  fun onScreenStateChange(state: ScreenState)
}

/**
 * Platform-specific interface for system observers for NearbyCore.
 *
 * This interface is used to observe system events such as screen state changes and register
 * observers to handle these events.
 */
interface PlatformSystemObserver {
  /**
   * Returns the current screen state.
   *
   * @return The current screen state.
   */
  fun getCurrentScreenState(): ScreenState

  /**
   * Registers a screen observer to handle screen state changes.
   *
   * @param observer The screen observer to register.
   */
  fun registerScreenObserver(observer: ScreenObserver)

  /**
   * Unregisters a screen observer to handle screen state changes.
   *
   * @param observer The screen observer to unregister.
   */
  fun unregisterScreenObserver(observer: ScreenObserver)
}
