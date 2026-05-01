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
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.medium.ble

/** Platform bluetooth server socket used for BLE connections. */
interface PlatformBluetoothServerSocket {
  /**
   * Listens for a connection to be made to this socket and accepts it.
   *
   * @return the accepted [PlatformBluetoothSocket].
   */
  fun accept(): PlatformBluetoothSocket

  /** Closes the server socket. */
  fun close()

  /**
   * Returns the Protocol/Service Multiplexor (PSM) value for this server socket.
   *
   * @return the PSM value.
   */
  fun getPsm(): Int
}
