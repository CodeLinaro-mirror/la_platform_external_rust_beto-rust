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

/** Base class for exceptions thrown by Nearby platform components. */
sealed class PlatformException(message: String, cause: Throwable? = null) :
  Exception(message, cause) {
  // --- General / Lifecycle / Permissions Exceptions ---
  class PermissionDeniedException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class InvalidArgumentException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class OperationNotSupportedException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class TimeoutException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class IllegalStateException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class InterruptedException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class ExecutionException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  class IOException(message: String, cause: Throwable? = null) : PlatformException(message, cause)

  // --- BLE / Bluetooth Exceptions ---
  class BluetoothDisabledException(
    message: String = "Bluetooth is disabled",
    cause: Throwable? = null,
  ) : PlatformException(message, cause)

  class BleOperationFailedException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  // --- Wi-Fi / Network Exceptions ---
  class WifiNotAvailableException(
    message: String = "Wi-Fi is not available",
    cause: Throwable? = null,
  ) : PlatformException(message, cause)

  class NetworkOperationFailedException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)

  // --- Storage / File System Exceptions ---
  class StorageAccessException(message: String, cause: Throwable? = null) :
    PlatformException(message, cause)
}
