// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::service_registration::cache::{RecentServiceIdsCache, ServiceIdCache};
use std::collections::HashSet;
use unified_protocol_common::ServiceId;

#[test]
fn test_record_use_and_sort_by_recency() {
    let cache = RecentServiceIdsCache::new(3);

    let sid1 = ServiceId::new(1);
    let sid2 = ServiceId::new(2);
    let sid3 = ServiceId::new(3);
    let sid4 = ServiceId::new(4);

    // Record use: sid1, then sid2, then sid1 again
    cache.record_use(sid1);
    cache.record_use(sid2);
    cache.record_use(sid1);

    // Registered set: {sid1, sid2, sid3}
    let registered = HashSet::from([sid1, sid2, sid3]);

    let sorted = cache.sort_by_recency(&registered);
    // Order should be: MRU first -> sid1, then sid2, then unregistered sid3
    assert_eq!(sorted.first(), Some(&sid1));
    assert_eq!(sorted.get(1), Some(&sid2));
    assert_eq!(sorted.get(2), Some(&sid3));
    assert_eq!(sorted.len(), 3);

    // Record sid3, then sid4 (which evicts sid2 since capacity is 3)
    cache.record_use(sid3);
    cache.record_use(sid4);

    // Now MRU order is: sid4, sid3, sid1
    let registered_all = HashSet::from([sid1, sid2, sid3, sid4]);
    let sorted_all = cache.sort_by_recency(&registered_all);
    assert_eq!(sorted_all.first(), Some(&sid4));
    assert_eq!(sorted_all.get(1), Some(&sid3));
    assert_eq!(sorted_all.get(2), Some(&sid1));
    assert_eq!(sorted_all.get(3), Some(&sid2));
}
