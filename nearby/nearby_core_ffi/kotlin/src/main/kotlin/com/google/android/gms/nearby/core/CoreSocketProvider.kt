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

import android.content.Context
import com.google.android.gms.nearby.betocore.ffi.DeviceToDeviceErrorFfi
import com.google.android.gms.nearby.betocore.ffi.SocketFdProviderFfi

object JniGlobalRef {
  @JvmStatic external fun createGlobalRef(obj: Any): Long

  @JvmStatic external fun deleteGlobalRef(handle: Long)
}

/**
 * Core implementation of the [SocketFdProviderFfi] interface.
 *
 * This class is used to provide socket file descriptors for the NearbyCore library.
 */
class CoreSocketProvider(private val platformSocketProvider: PlatformSocketProvider) :
  SocketFdProviderFfi {
  constructor(context: Context) : this(AndroidSocketProvider(context))

  override fun bindUdpSocket(addr: String): ULong {
    try {
      val socket =
        platformSocketProvider.bindUdpSocket(addr)
          ?: throw RuntimeException("Failed to bind UDP socket to $addr")
      return JniGlobalRef.createGlobalRef(socket).toULong()
    } catch (e: DeviceToDeviceErrorFfi.ConnectionFailure) {
      throw e
    } catch (e: Exception) {
      throw DeviceToDeviceErrorFfi.ConnectionFailure(
        "Failed to bind UDP socket to $addr: ${e.message}"
      )
    }
  }

  override fun bindAndConnectUdpSocket(localAddr: String, remoteAddr: String): ULong {
    try {
      val socket =
        platformSocketProvider.bindAndConnectUdpSocket(localAddr, remoteAddr)
          ?: throw RuntimeException("Failed to bind and connect UDP socket")
      return JniGlobalRef.createGlobalRef(socket).toULong()
    } catch (e: DeviceToDeviceErrorFfi.ConnectionFailure) {
      throw e
    } catch (e: Exception) {
      throw DeviceToDeviceErrorFfi.ConnectionFailure(
        "Failed to bind and connect UDP socket from $localAddr to $remoteAddr: ${e.message}"
      )
    }
  }
}
