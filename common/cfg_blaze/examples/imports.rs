#![allow(missing_docs, unexpected_cfgs)]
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
//
//

use cfg_blaze::cfg_blaze;

cfg_blaze! {
  use protobuf::Parse;
  use protobuf::Serialize;
}

struct Hello {
    store: u64,
}

impl Hello {
    fn hello(&self) {
        println!("self.store: {}", self.store);
    }
}

fn main() {
    Hello { store: 0 }.hello();
}
