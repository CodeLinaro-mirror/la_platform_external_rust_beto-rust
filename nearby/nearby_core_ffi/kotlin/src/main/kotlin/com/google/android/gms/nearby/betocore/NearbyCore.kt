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

import android.content.Context
import android.os.Build
import android.os.Environment
import androidx.annotation.RequiresApi
import com.google.android.gms.nearby.betocore.ffi.D2dClient
import com.google.android.gms.nearby.betocore.ffi.createD2dClient
import com.google.android.gms.nearby.betocore.ffi.setupDependencies
import com.google.android.gms.nearby.core.CoreFileSystem
import com.google.android.gms.nearby.core.CoreSocketProvider
import com.google.android.gms.nearby.core.CoreSystemObserver
import com.google.android.gms.nearby.core.PlatformFileSystem
import com.google.android.gms.nearby.core.PlatformSocketProvider
import com.google.android.gms.nearby.core.PlatformSystemObserver
import com.google.android.gms.nearby.medium.ble.CoreBle
import com.google.android.gms.nearby.medium.ble.PlatformBle
import com.google.android.gms.nearby.medium.mdns.CoreMdnsManager
import com.google.android.gms.nearby.medium.mdns.PlatformMdns
import com.google.android.gms.nearby.medium.wifiaware.CoreWifiAware
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareFfi
import com.google.android.gms.nearby.medium.wifidirect.CoreWifiDirect
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirect
import com.google.android.gms.nearby.medium.wifiutilities.CoreWifiUtilities
import com.google.android.gms.nearby.medium.wifiutilities.PlatformWifi
import com.google.android.gms.nearby.storage.CoreDatabaseStorage
import com.google.android.gms.nearby.storage.CoreKeyStore
import com.google.android.gms.nearby.storage.PlatformDatabaseStorage
import com.google.android.gms.nearby.storage.PlatformKeyStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/**
 * Main entry point for the NearbyCore library.
 *
 * This object handles the initialization of the native library and provides access to the
 * D2dClient.
 */
@RequiresApi(Build.VERSION_CODES.O)
object NearbyCore {
  private const val NEARBY_CORE_LIB = "betocore"

  private var initialized = false
  private val coroutineScope = CoroutineScope(Dispatchers.Default + SupervisorJob())

  @JvmStatic private external fun nativeInit()

  @JvmOverloads
  fun createBuiltInD2dClient(
    context: Context,
    appDataDir: String? = null,
    downloadDir: String? = null,
  ): D2dClient {
    synchronized(this) {
      if (initialized) {
        return createD2dClient()
      }
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()

      val effectiveAppDataDir = appDataDir ?: context.dataDir.absolutePath
      val effectiveDownloadDir =
        downloadDir
          ?: Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            .absolutePath
      setupDependencies(
        CoreBle(context),
        CoreMdnsManager(context),
        CoreWifiDirect(context, coroutineScope),
        CoreWifiAware.create(context),
        null,
        CoreWifiUtilities(context),
        CoreDatabaseStorage(context),
        null,
        null,
        CoreSystemObserver(context),
        CoreKeyStore(context),
        effectiveDownloadDir,
        effectiveAppDataDir,
        null,
      )
      initialized = true
    }
    return createD2dClient()
  }

  /**
   * Creates a new D2dClient.
   *
   * @return A new D2dClient instance.
   */
  @JvmOverloads
  fun createD2dClient(
    context: Context,
    appDataDir: String? = null,
    downloadDir: String? = null,
  ): D2dClient {
    synchronized(this) {
      if (initialized) {
        return createD2dClient()
      }
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()

      val effectiveAppDataDir = appDataDir ?: context.dataDir.absolutePath
      val effectiveDownloadDir =
        downloadDir
          ?: Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            .absolutePath
      setupDependencies(
        CoreBle(context),
        CoreMdnsManager(context),
        CoreWifiDirect(context, coroutineScope),
        CoreWifiAware.create(context),
        null,
        CoreWifiUtilities(context),
        CoreDatabaseStorage(context),
        CoreFileSystem(context),
        CoreSocketProvider(context),
        CoreSystemObserver(context),
        CoreKeyStore(context),
        effectiveDownloadDir,
        effectiveAppDataDir,
        null,
      )
      initialized = true
    }
    return createD2dClient()
  }

  /**
   * Creates a new D2dClient.
   *
   * @return A new D2dClient instance.
   */
  @JvmOverloads
  fun createD2dClient(
    ble: PlatformBle,
    mdnsManager: PlatformMdns,
    wifiDirect: PlatformWifiDirect,
    wifiUtilities: PlatformWifi,
    downloadDirectory: String,
    localAppDataDirectory: String,
    databaseStorage: PlatformDatabaseStorage,
    fileSystem: PlatformFileSystem,
    socketProvider: PlatformSocketProvider,
    systemObserver: PlatformSystemObserver,
    keystore: PlatformKeyStore,
    wifiAware: WifiAwareFfi? = null,
  ): D2dClient {
    synchronized(this) {
      if (initialized) {
        return createD2dClient()
      }
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()
      setupDependencies(
        CoreBle(ble),
        CoreMdnsManager(mdnsManager),
        CoreWifiDirect(wifiDirect),
        wifiAware,
        null,
        CoreWifiUtilities(wifiUtilities),
        CoreDatabaseStorage(databaseStorage),
        CoreFileSystem(fileSystem),
        CoreSocketProvider(socketProvider),
        CoreSystemObserver(systemObserver),
        CoreKeyStore(keystore),
        downloadDirectory,
        localAppDataDirectory,
        null,
      )
      initialized = true
    }
    return createD2dClient()
  }
}
