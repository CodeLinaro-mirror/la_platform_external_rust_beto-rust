// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

// Retrieves Endpoint Info through NP Discovery C FFI.

#include "endpoint_info_ffi.h"

// Test the endpoint_info_retrieve() by echoing the retrieved EndpointInfo back.
Nearby_Presence_EndpointInfoFfi retrieve_endpoint_info_in_c(uint32_t endpoint_id) {
  Nearby_Presence_EndpointInfoFfi info = endpoint_info_retrieve(endpoint_id);
  info.endpoint_id = endpoint_id;
  return info;
}
