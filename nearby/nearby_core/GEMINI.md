# Gemini Development Guidelines for `nearby_core`

This document outlines the core principles and architectural layout of the `nearby_core` crate to ensure efficient and accurate development.

## 1. Core Principles

*   **Start with the Public API:** For any task, the initial step is to read `lib.rs`. This file serves as the primary source of truth for the crate's public API and overall structure.
*   **Trait-Driven Development:** When analyzing or implementing code, the focus must be on the traits. The process is:
    1.  Identify the primary trait that needs to be implemented.
    2.  Identify its dependency traits.
*   **No Assumptions:** The implementation should be strictly confined to the definitions provided by the required traits and their specified dependencies. Do not assume any functionality or implementation details that are not explicitly part of these contracts.

## 2. Architectural Overview

The codebase is structured in a dependency tree with the `service` at the top level.

*   **Service (`service.rs`)**
    *   Depends on:
        *   `BroadcastManager`
        *   `DiscoveryManager`
        *   `ConnectionManager`

*   **Managers**
    *   `BroadcastManager` (`broadcast/manager.rs`)
        *   Depends on:
            *   `BroadcastEngine` (`broadcast/engine.rs`)
            *   `FastInitScan` (`broadcast/fast_init_scan.rs`)
    *   `DiscoveryManager` (`discovery/manager.rs`)
        *   Depends on:
            *   `DiscoveryEngine` (`discovery/engine.rs`)
            *   `FastInitAdv` (`discovery/fast_init_adv.rs`)
    *   `ConnectionManager` (`connection/manager.rs`)
        *   Depends on:
            *   `EndpointChannelManager` (`connection/endpoint.rs`)

*   **Engines & Endpoint (Common Dependencies)**
    *   `BroadcastEngine`, `DiscoveryEngine`, and `EndpointChannelManager` depend on:
        *   `MediumManager` (`medium/manager.rs`)
    *   `BroadcastEngine` and `DiscoveryEngine` also depend on:
        *   `IdentityCodec` (from the `identity_manager` crate)
