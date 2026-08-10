// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

package com.google.android.nearby.medium;

import android.content.Context;
import androidx.annotation.Keep;
import com.goog.android.nearby.bleffi.Ble;
import com.google.android.nearby.wifidirectffi.WifiDirect;
import com.google.android.nearby.wifiutilitiesffi.WifiUtilities;

/** Centralized initializer for all Nearby mediums. */
@Keep
public final class MediumInitializer {
  /** Initializes all available mediums with the given context. */
  @Keep
  public static void initialize(Context context) {
    // Initialize BLE
    Ble.initOnce(context);

    // Initialize Wi-Fi Utilities
    WifiUtilities.initOnce(context);

    // Initialize Wi-Fi Direct
    WifiDirect.initOnce(context);
  }
}
