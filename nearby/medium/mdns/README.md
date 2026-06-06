# mDNS Medium Implementation

This crate provides the mDNS (Multicast DNS) medium implementation,
allowing for service discovery and registration on the local network.

## Layers

The implementation is structured into three main layers:

1.  **API (`src/api.rs`):** Defines the platform-agnostic Rust traits and types for mDNS
    operations, such as `MdnsApi`, `MdnsDiscoveryHandle`, and `MdnsDiscoveryEvent`.
    The API layer expects to receive `Discovered` events only for fully resolved
    services.

2.  **Platform Specifics (`src/platform/`):** Contains the implementations for
    each supported platform. Currently, only Android is implemented.

    *   **Android (`src/platform/android.rs`):** Adapts the Android-specific
        FFI calls to the common `api.rs` traits. It orchestrates the discovery
        and resolution flow by calling `resolve` on the FFI handle when a service is
        found, and manages the state of discovered vs. resolved services.
    *   **Android FFI (`src/platform/android/ffi.rs`):** Defines the Uniffi
        FFI interface (`MdnsFfi`, `MdnsDiscoveryHandleFfi`, etc.) that is
        implemented in Kotlin. This interface includes methods for starting
        discovery, stopping discovery, and explicitly resolving services.
    *   **Android Utils (`src/platform/android/utils.rs`):** Contains `From`
        implementations for converting between FFI and API types.

3.  **Kotlin Implementation (`kotlin/`):** The Android-specific implementation
    of the `MdnsFfi` interface.

    *   **`MdnsManager.kt`:** Uses the Android `NsdManager` to interact with the
        system's mDNS/DNS-SD service. It employs a hybrid approach for service
        resolution based on the Android API level:
        *   **API >= 35 (Android 15+):** Uses `NsdManager.registerServiceInfoCallback`
            for resolving and monitoring individual services after they are found.
        *   **API < 35:** Uses the legacy `NsdManager.resolveService` with a
            `ResolveListener`.
        *   Service registration is handled via `NsdManager.registerService`.

## Flow

### Discovery & Resolution

1.  Rust code calls `start_discovery` on the `MdnsApi`.
2.  `platform/android.rs` calls the FFI method `MdnsFfi.startDiscovery` in Kotlin.
3.  `MdnsManager.kt` initiates service discovery using `NsdManager.discoverServices`.
4.  When a service is found, `DiscoveryListener.onServiceFound` in Kotlin is triggered.
    *   The service info is cached.
    *   An `MdnsDiscoveryEventFfi.ServiceFound` event is sent to Rust.
5.  `platform/android.rs` receives `ServiceFound`. It then calls the FFI method
    `MdnsDiscoveryHandleFfi.resolve(key)` to request resolution for the specific service.
6.  `MdnsManager.kt`'s `CoreMdnsDiscoveryHandle.resolve` is invoked:
    *   It retrieves the cached `NsdServiceInfo`.
    *   If API >= 35, it registers a `ServiceInfoCallback` for this service.
        *   `onServiceUpdated` sends `ServiceResolved` to Rust.
        *   `onServiceLost` sends `ServiceLost` to Rust.
    *   If API < 35, it calls `NsdManager.resolveService`.
        *   `onServiceResolved` sends `ServiceResolved` to Rust.
        *   `onResolveFailed` sends `ResolutionFailed` to Rust.
7.  `platform/android.rs` receives `ServiceResolved`, updates its cache of
    known services, and sends `MdnsDiscoveryEvent::Discovered` to the `api.rs` user.
    It also handles `ServiceLost` and `ResolutionFailed` events from the FFI.

### Registration

-   Rust code calls `start_registration` on the `MdnsApi`.
-   This is mapped to `MdnsFfi.startRegistration` in Kotlin.
-   `MdnsManager.kt` uses `NsdManager.registerService` to advertise the service.
-   Events like service registered/unregistered or failures are sent back to Rust.

## Requirements

-   Android: API Level 26+ (Android Oreo). The implementation internally handles
    differences between API < 35 and API >= 35.

## Building

The Kotlin part is built using Gradle within the `kotlin/` directory. The Rust
code is compiled as a cdylib/staticlib, with Uniffi generating the JNI bridge.
