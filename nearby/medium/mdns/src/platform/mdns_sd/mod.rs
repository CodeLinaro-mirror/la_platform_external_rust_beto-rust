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

//! mDNS implementation for platforms not Android, using mdns_sd.
//!
//! Note that registration only supports one address.

use crate::api::{
    MdnsApi, MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest,
    MdnsLibError, MdnsRegistrationError, MdnsRegistrationHandle, MdnsRegistrationRequest,
    MdnsResult, MdnsServiceInfoKey,
};
use async_trait::async_trait;
use log::warn;
use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

pub(crate) struct MdnsSdDiscoveryHandle {
    handle: ServiceDaemon,
    receiver: Receiver<ServiceEvent>,
    service: String,
}

#[async_trait]
impl MdnsDiscoveryHandle for MdnsSdDiscoveryHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        let (tx, rx) = unbounded_channel();
        let events_clone = self.receiver.clone();
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            let mut service_map = HashMap::new();
            while let Ok(e) = events_clone.recv_async().await {
                match e {
                    ServiceEvent::SearchStarted(_) => {}
                    ServiceEvent::ServiceFound(ty, name) => {
                        let _ = service_map.insert(
                            name.clone(),
                            MdnsServiceInfoKey { service_name: name, service_type: ty },
                        );
                    }
                    ServiceEvent::ServiceResolved(resolved_service) => {
                        let Some(info_key) = service_map.get(&resolved_service.fullname) else {
                            warn!("Got resolved service for a service that wasn't discovered!");
                            continue;
                        };
                        let host_name = resolved_service.get_hostname().to_string();
                        let host_address = resolved_service
                            .get_addresses()
                            .iter()
                            .map(|i| i.to_string())
                            .collect::<Vec<String>>();
                        let port = resolved_service.get_port();
                        let map = resolved_service.txt_properties.into_property_map_str();
                        let bytes_map = map
                            .into_iter()
                            .map(|(k, v)| (k, v.as_bytes().to_vec()))
                            .collect::<HashMap<String, Vec<u8>>>();
                        let _ = tx.send(MdnsDiscoveryEvent::Discovered {
                            key: info_key.clone(),
                            result: MdnsResult {
                                host_name,
                                host_address,
                                port,
                                attributes: bytes_map,
                            },
                        });
                    }
                    ServiceEvent::ServiceRemoved(_, name) => {
                        let Some(key) = service_map.remove(&name) else { continue };
                        let _ = tx.send(MdnsDiscoveryEvent::Lost { key });
                    }
                    ServiceEvent::SearchStopped(_) => {
                        for (_, service) in service_map {
                            let _ = tx.send(MdnsDiscoveryEvent::Lost { key: service });
                        }
                        break;
                    }
                    _ => {}
                }
            }
        });
        Ok(rx)
    }

    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        self.handle.stop_browse(&self.service).map_err(|_| MdnsDiscoveryError::StopDiscoveryFailed)
    }
}

pub(crate) struct MdnsSdRegistrationHandle {
    handle: ServiceDaemon,
    service: String,
}

#[async_trait]
impl MdnsRegistrationHandle for MdnsSdRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        let recv = self
            .handle
            .unregister(&self.service)
            .map_err(|_| MdnsRegistrationError::UnregistrationFailed)?;
        match recv.recv_async().await {
            Ok(s) => match s {
                mdns_sd::UnregisterStatus::OK => Ok(()),
                mdns_sd::UnregisterStatus::NotFound => {
                    Err(MdnsRegistrationError::UnregistrationFailed)
                }
            },
            Err(_) => Err(MdnsRegistrationError::UnregistrationFailed),
        }
    }
}

/// TODO: Need to find a better way to get the local ip address.
fn get_local_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

/// mdns-sd-based implementation of the [MdnsApi] for non-Android platforms.
pub struct MdnsSdImpl {
    mdns_handle: ServiceDaemon,
}

#[async_trait]
impl MdnsApi for MdnsSdImpl {
    fn get() -> Result<Self, MdnsLibError> {
        loop {
            match ServiceDaemon::new() {
                Ok(sd) => return Ok(Self { mdns_handle: sd }),
                Err(mdns_sd::Error::Again) => continue,
                _ => return Err(MdnsLibError::NotInitialized),
            }
        }
    }

    async fn start_discovery(
        &self,
        request: MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError> {
        let service_type = if request.service_type.ends_with(".local.") {
            request.service_type.clone()
        } else {
            format!("{}.local.", request.service_type.trim_end_matches('.'))
        };
        let receiver = self
            .mdns_handle
            .browse(&service_type)
            .map_err(|_| MdnsDiscoveryError::StartDiscoveryFailed)?;
        Ok(Box::new(MdnsSdDiscoveryHandle {
            handle: self.mdns_handle.clone(),
            receiver,
            service: service_type,
        }))
    }

    async fn start_registration(
        &self,
        request: MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError> {
        let first_ip = if let Some(addresses) = request.addresses {
            addresses.first().map(|a| a.to_string()).unwrap_or_else(|| {
                get_local_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".into())
            })
        } else {
            get_local_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "0.0.0.0".into())
        };
        let service_type = if request.service_type.ends_with(".local.") {
            request.service_type.clone()
        } else {
            format!("{}.local.", request.service_type.trim_end_matches('.'))
        };
        let host_name = format!("{}.local.", request.service_name);
        let Ok(service_info) = ServiceInfo::new(
            &service_type,
            &request.service_name,
            &host_name,
            first_ip,
            request.port,
            request.attributes,
        ) else {
            return Err(MdnsRegistrationError::RegistrationFailed);
        };
        let fullname = service_info.get_fullname().to_string();
        self.mdns_handle
            .register(service_info)
            .map_err(|_| MdnsRegistrationError::RegistrationFailed)?;
        Ok(Box::new(MdnsSdRegistrationHandle {
            handle: self.mdns_handle.clone(),
            service: fullname,
        }))
    }
}
