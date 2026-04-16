// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::VisibilityScope;
use crate::connection::CommunicationProtocol;
use crate::medium::{ConnectionServerId, ConnectionServerInfo, ConnectionServerType};
use crate::service_registration::ServiceInfo;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

#[allow(dead_code)]
pub(crate) fn server_id(
    protocol: CommunicationProtocol,
    server_type: ConnectionServerType,
) -> ConnectionServerId {
    let mut hasher = DefaultHasher::new();
    protocol.hash(&mut hasher);
    server_type.hash(&mut hasher);
    ConnectionServerId(hasher.finish())
}

#[allow(dead_code)]
pub(super) struct ConnectionServerConfigV2 {
    requested_server_types: HashSet<ConnectionServerType>,
    server_info: HashMap<ConnectionServerType, ConnectionServerInfo>,
    supported_server_types: HashSet<ConnectionServerType>,
}

impl ConnectionServerConfigV2 {
    #[allow(dead_code)]
    pub(super) fn new(supported_server_types: HashSet<ConnectionServerType>) -> Self {
        Self {
            requested_server_types: HashSet::new(),
            server_info: HashMap::new(),
            supported_server_types,
        }
    }

    #[allow(dead_code)]
    pub(super) fn calculate_server_action(
        &mut self,
        requests: &HashMap<VisibilityScope, Vec<ServiceInfo>>,
    ) -> Option<HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>> {
        let mut next_requested = HashSet::new();
        if !requests.is_empty() {
            if self.supported_server_types.contains(&ConnectionServerType::L2cap) {
                let _ = next_requested.insert(ConnectionServerType::L2cap);
            }
            if self.supported_server_types.contains(&ConnectionServerType::Udp) {
                let _ = next_requested.insert(ConnectionServerType::Udp);
            }
        }

        if next_requested == self.requested_server_types {
            None
        } else {
            self.requested_server_types = next_requested;
            let mut action = HashMap::new();
            for &st in &self.requested_server_types {
                let id = server_id(CommunicationProtocol::Unified, st);
                let _ = action.insert(id, (CommunicationProtocol::Unified, st));
            }
            Some(action)
        }
    }

    #[allow(dead_code)]
    pub(super) fn update_server_info(
        &mut self,
        new_server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    ) -> bool {
        let mut next_server_info = HashMap::new();
        for &st in &self.requested_server_types {
            let id = server_id(CommunicationProtocol::Unified, st);
            if let Some(info) = new_server_info.get(&id) {
                let _ = next_server_info.insert(st, info.clone());
            }
        }

        if next_server_info == self.server_info {
            false
        } else {
            self.server_info = next_server_info;
            true
        }
    }

    #[allow(dead_code)]
    pub(super) fn lookup_psm(&self) -> Option<u16> {
        if let Some(ConnectionServerInfo::L2cap { psm }) =
            self.server_info.get(&ConnectionServerType::L2cap)
        {
            Some(*psm)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub(super) fn lookup_server_info(
        &self,
        st: ConnectionServerType,
    ) -> Option<ConnectionServerInfo> {
        self.server_info.get(&st).cloned()
    }
}
