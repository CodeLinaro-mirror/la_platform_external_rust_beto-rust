/*
 * Copyright 2025 Google LLC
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

package com.google.android.gms.nearby.betocore

import android.content.Context
import android.os.Build
import android.os.Environment
import androidx.annotation.RequiresApi
import com.google.android.gms.nearby.betocore.ffi.BetoCoreClient
import com.google.android.gms.nearby.betocore.ffi.D2dClientV2
import com.google.android.gms.nearby.betocore.ffi.createD2dClientV2
import com.google.android.gms.nearby.betocore.ffi.initStorage
import com.google.android.gms.nearby.betocore.ffi.setupAppDataDir
import com.google.android.gms.nearby.betocore.ffi.setupDependencies
import com.google.android.gms.nearby.betocore.ffi.setupDependenciesV2
import com.google.android.gms.nearby.common.CoreSocketProvider
import com.google.android.gms.nearby.common.CoreSystemObserver
import com.google.android.gms.nearby.common.PlatformSocketProvider
import com.google.android.gms.nearby.common.PlatformSystemObserver
import com.google.android.gms.nearby.medium.ble.CoreBle
import com.google.android.gms.nearby.medium.ble.PlatformBle
import com.google.android.gms.nearby.medium.ipnetwork.CoreNetwork
import com.google.android.gms.nearby.medium.ipnetwork.PlatformNetworkManager
import com.google.android.gms.nearby.medium.mdns.CoreMdnsManager
import com.google.android.gms.nearby.medium.mdns.PlatformMdns
import com.google.android.gms.nearby.medium.wifiaware.CoreWifiAware
import com.google.android.gms.nearby.medium.wifiaware.ffi.WifiAwareFfi
import com.google.android.gms.nearby.medium.wifidirect.CoreWifiDirect
import com.google.android.gms.nearby.medium.wifidirect.PlatformWifiDirect
import com.google.android.gms.nearby.medium.wifiutilities.CoreWifiUtilities
import com.google.android.gms.nearby.medium.wifiutilities.PlatformWifi
import com.google.android.gms.nearby.storage.CoreDatabaseStorage
import com.google.android.gms.nearby.storage.CoreFileSystem
import com.google.android.gms.nearby.storage.PlatformDatabaseStorage
import com.google.android.gms.nearby.storage.PlatformFileSystem
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/**
 * Main entry point for the NearbyCore library.
 *
 * This object handles the initialization of the native library and provides access to the
 * BetoCoreClient.
 */
@RequiresApi(Build.VERSION_CODES.O)
object NearbyCore {
  private const val NEARBY_CORE_LIB = "betocore"

  private enum class InitState {
    UNINITIALIZED,
    V1_INITIALIZED,
    V2_INITIALIZED,
  }

  private var initState = InitState.UNINITIALIZED
  private val coroutineScope = CoroutineScope(Dispatchers.Default + SupervisorJob())

  @JvmStatic private external fun nativeInit()

  /**
   * Initializes the NearbyCore library with the given parameters.
   *
   * @param context The application context.
   * @param appDataDir The directory to store application data. If null, the default directory will
   *   be used.
   * @param downloadDir The directory to store download data. If null, the default directory will be
   *   used.
   * @throws IllegalStateException if the library has already been initialized with the V2 API.
   */
  private fun initialize(
    context: Context,
    appDataDir: String? = null,
    downloadDir: String? = null,
  ) {
    synchronized(this) {
      if (initState == InitState.V1_INITIALIZED) {
        if (appDataDir != null && downloadDir != null) {
          setupAppDataDir(appDataDir, downloadDir)
        }
        return
      }
      if (initState == InitState.V2_INITIALIZED) {
        throw IllegalStateException("NearbyCore already initialized with V2 API.")
      }
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()

      val effectiveAppDataDir = appDataDir ?: context.dataDir.absolutePath
      val effectiveDownloadDir =
        downloadDir
          ?: Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            .absolutePath
      setupAppDataDir(effectiveAppDataDir, effectiveDownloadDir)

      setupDependencies(
        CoreBle(context),
        CoreMdnsManager(context),
        CoreNetwork(context),
        CoreWifiDirect(context, coroutineScope),
        CoreWifiAware.create(context),
        CoreWifiUtilities(context),
        effectiveDownloadDir,
        effectiveAppDataDir,
      )

      initStorage(CoreDatabaseStorage(context), CoreFileSystem(context))
      initState = InitState.V1_INITIALIZED
    }
  }

  private fun initialize(
    ble: PlatformBle,
    mdnsManager: PlatformMdns,
    networkManager: PlatformNetworkManager,
    wifiDirect: PlatformWifiDirect,
    wifiUtilities: PlatformWifi,
    downloadDirectory: String,
    localAppDataDirectory: String,
    databaseStorage: PlatformDatabaseStorage,
    fileSystem: PlatformFileSystem,
    wifiAware: WifiAwareFfi? = null,
  ) {
    synchronized(this) {
      if (initState == InitState.V1_INITIALIZED) {
        return
      }
      if (initState == InitState.V2_INITIALIZED) {
        throw IllegalStateException("NearbyCore already initialized with V2 API.")
      }
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()
      setupDependencies(
        CoreBle(ble),
        CoreMdnsManager(mdnsManager),
        CoreNetwork(networkManager),
        CoreWifiDirect(wifiDirect),
        wifiAware,
        CoreWifiUtilities(wifiUtilities),
        downloadDirectory,
        localAppDataDirectory,
      )

      initStorage(CoreDatabaseStorage(databaseStorage), CoreFileSystem(fileSystem))
      initState = InitState.V1_INITIALIZED
    }
  }

  /**
   * Creates a new BetoCoreClient with the given parameters.
   *
   * @param context The application context.
   * @param appDataDir The directory to store application data. If null, the default directory will
   *   be used.
   * @param downloadDir The directory to store download data. If null, the default directory will be
   *   used.
   * @return A new BetoCoreClient instance.
   * @throws IllegalStateException if the library has already been initialized with the V2 API.
   */
  @JvmOverloads
  fun createBetoCoreClient(
    context: Context,
    appDataDir: String? = null,
    downloadDir: String? = null,
  ): BetoCoreClient {
    initialize(context, appDataDir, downloadDir)
    return BetoCoreClient()
  }

  /**
   * Creates a new BetoCoreClient with explicit storage and raw FD provider.
   *
   * @return A new BetoCoreClient instance.
   * @throws IllegalStateException if initialize() has not been called.
   */
  fun createBetoCoreClient(
    ble: PlatformBle,
    mdnsManager: PlatformMdns,
    networkManager: PlatformNetworkManager,
    wifiDirect: PlatformWifiDirect,
    wifiUtilities: PlatformWifi,
    downloadDirectory: String,
    localAppDataDirectory: String,
    databaseStorage: PlatformDatabaseStorage,
    fileSystem: PlatformFileSystem,
    wifiAware: WifiAwareFfi? = null,
  ): BetoCoreClient {
    initialize(
      ble,
      mdnsManager,
      networkManager,
      wifiDirect,
      wifiUtilities,
      downloadDirectory,
      localAppDataDirectory,
      databaseStorage,
      fileSystem,
      wifiAware,
    )

    return BetoCoreClient()
  }

  /**
   * Creates a new D2dClientV2.
   *
   * @return A new D2dClientV2 instance.
   */
  @JvmOverloads
  fun createD2dClientV2(
    context: Context,
    appDataDir: String? = null,
    downloadDir: String? = null,
  ): D2dClientV2 {
    synchronized(this) {
      if (initState == InitState.V2_INITIALIZED) {
        return createD2dClientV2()
      }
      if (initState == InitState.V1_INITIALIZED) {
        throw IllegalStateException("NearbyCore already initialized with V1 API.")
      }
      // InitState.UNINITIALIZED
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()

      val effectiveAppDataDir = appDataDir ?: context.dataDir.absolutePath
      val effectiveDownloadDir =
        downloadDir
          ?: Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            .absolutePath
      setupDependenciesV2(
        CoreBle(context),
        CoreMdnsManager(context),
        CoreNetwork(context),
        CoreWifiDirect(context, coroutineScope),
        CoreWifiAware.create(context),
        CoreWifiUtilities(context),
        CoreDatabaseStorage(context),
        CoreFileSystem(context),
        CoreSocketProvider(context),
        CoreSystemObserver(context),
        effectiveDownloadDir,
        effectiveAppDataDir,
      )
      initState = InitState.V2_INITIALIZED
    }
    return createD2dClientV2()
  }

  /**
   * Creates a new D2dClientV2.
   *
   * @return A new D2dClientV2 instance.
   */
  fun createD2dClientV2(
    ble: PlatformBle,
    mdnsManager: PlatformMdns,
    networkManager: PlatformNetworkManager,
    wifiDirect: PlatformWifiDirect,
    wifiUtilities: PlatformWifi,
    downloadDirectory: String,
    localAppDataDirectory: String,
    databaseStorage: PlatformDatabaseStorage,
    fileSystem: PlatformFileSystem,
    socketProvider: PlatformSocketProvider,
    systemObserver: PlatformSystemObserver,
    wifiAware: WifiAwareFfi? = null,
  ): D2dClientV2 {
    synchronized(this) {
      if (initState == InitState.V2_INITIALIZED) {
        return createD2dClientV2()
      }
      if (initState == InitState.V1_INITIALIZED) {
        throw IllegalStateException("NearbyCore already initialized with V1 API.")
      }
      // InitState.UNINITIALIZED
      System.loadLibrary(NEARBY_CORE_LIB)
      nativeInit()
      setupDependenciesV2(
        CoreBle(ble),
        CoreMdnsManager(mdnsManager),
        CoreNetwork(networkManager),
        CoreWifiDirect(wifiDirect),
        wifiAware,
        CoreWifiUtilities(wifiUtilities),
        CoreDatabaseStorage(databaseStorage),
        CoreFileSystem(fileSystem),
        CoreSocketProvider(socketProvider),
        CoreSystemObserver(systemObserver),
        downloadDirectory,
        localAppDataDirectory,
      )
      initState = InitState.V2_INITIALIZED
    }
    return createD2dClientV2()
  }
}
