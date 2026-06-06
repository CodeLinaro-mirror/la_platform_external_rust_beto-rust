// Copyright 2023 Google LLC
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

use itertools::Itertools;
use rhai::TypeBuilder;
use std::fmt;

use np_adv::{
    credential::matched::MatchedCredential,
    extended::{
        self,
        deserialize::{data_element::DataElementParseError, Section as _, V1DeserializedSection},
    },
    legacy::{deserialize::DeserializedDataElement, PacketFlavor, V0AdvertisementContents},
    DeserializedAdvertisement,
};

/// Build a Rhai engine that knows about the types in this module
pub(crate) fn build_engine() -> rhai::Engine {
    let mut e = rhai::Engine::new();
    e.build_type::<Advertisement>().build_type::<Section>().build_type::<DataElement>();
    e
}

/// Filter-oriented representations of advertisements
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Advertisement {
    /// True iff `version` == 0 and the adv was encrypted
    v0_encrypted: bool,
    /// 0 for v0, 1 for v1
    version: u8,
    /// If a v0 advertisement, the DEs in the advertisement, otherwise empty
    v0_des: Vec<DataElement>,
    /// If a v1 advertisement, the sections, otherwise empty
    v1_sections: Vec<Section>,
}

impl rhai::CustomType for Advertisement {
    fn build(mut builder: TypeBuilder<Self>) {
        builder
            .with_name("Advertisement")
            .with_get("v0_encrypted", |a: &mut Advertisement| a.v0_encrypted)
            .with_get("version", |a: &mut Advertisement| rhai::INT::from(a.version))
            // Vec<Dynamic> becomes a Rhai Array, and thus has many convenient methods
            .with_get("v0_des", |a: &mut Advertisement| {
                a.v0_des.iter().cloned().map(rhai::Dynamic::from).collect_vec()
            })
            .with_get("v1_sections", |a: &mut Advertisement| {
                a.v1_sections.iter().cloned().map(rhai::Dynamic::from).collect_vec()
            })
            .on_debug(|a| format!("{a:?}"));
    }
}

impl<'adv, M: MatchedCredential> TryFrom<&DeserializedAdvertisement<'adv, M>> for Advertisement {
    type Error = anyhow::Error;

    fn try_from(value: &DeserializedAdvertisement<'adv, M>) -> Result<Self, Self::Error> {
        match value {
            DeserializedAdvertisement::V0(v0) => match v0 {
                V0AdvertisementContents::Plaintext(p) => Ok(Self {
                    v0_encrypted: false,
                    version: 0,
                    v0_des: p
                        .data_elements()
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| anyhow::anyhow!("{e:?}"))?
                        .into_iter()
                        .map(|d| d.into())
                        .collect(),
                    v1_sections: Vec::new(),
                }),
                V0AdvertisementContents::Decrypted(_) => Ok(Self {
                    v0_encrypted: true,
                    version: 0,
                    v0_des: Vec::new(),
                    v1_sections: Vec::new(),
                }),
                V0AdvertisementContents::NoMatchingCredentials => Ok(Self {
                    v0_encrypted: true,
                    version: 0,
                    v0_des: Vec::new(),
                    v1_sections: Vec::new(),
                }),
            },
            DeserializedAdvertisement::V1(v1) => Ok(Self {
                v0_encrypted: false,
                version: 1,
                v0_des: Vec::new(),
                v1_sections: v1
                    .sections()
                    .map(|s| s.try_into())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?,
            }),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Section {
    /// True if the section was encrypted
    encrypted: bool,
    /// True iff `encrypted` is true and a matching identity was found
    matched_identity: bool,
    des: Vec<DataElement>,
}

impl rhai::CustomType for Section {
    fn build(mut builder: TypeBuilder<Self>) {
        builder
            .with_name("Section")
            .with_get("encrypted", |s: &mut Section| s.encrypted)
            .with_get("matched_identity", |s: &mut Section| s.matched_identity)
            .with_get("des", |s: &mut Section| {
                s.des.iter().cloned().map(rhai::Dynamic::from).collect_vec()
            })
            .on_debug(|a| format!("{a:?}"));
    }
}

impl<'adv, M: MatchedCredential> TryFrom<&V1DeserializedSection<'adv, M>> for Section {
    type Error = DataElementParseError;

    fn try_from(value: &V1DeserializedSection<'adv, M>) -> Result<Self, Self::Error> {
        match value {
            V1DeserializedSection::Plaintext(p) => Ok(Self {
                encrypted: false,
                matched_identity: false,
                des: p
                    .iter_data_elements()
                    .collect::<Result<Vec<_>, _>>()?
                    .iter()
                    .map(|d| d.into())
                    .collect(),
            }),
            V1DeserializedSection::Decrypted(d) => Ok(Self {
                encrypted: true,
                matched_identity: true,
                des: d
                    .contents()
                    .iter_data_elements()
                    .collect::<Result<Vec<_>, _>>()?
                    .iter()
                    .map(|d| d.into())
                    .collect(),
            }),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DataElement {
    /// DE type
    de_type: u32,
    /// DE contents
    contents: Vec<u8>,
}

impl fmt::Debug for DataElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DataElement {{ de_type: {}, contents: 0x{} }}",
            self.de_type,
            hex::encode_upper(&self.contents),
        )
    }
}

impl rhai::CustomType for DataElement {
    fn build(mut builder: TypeBuilder<Self>) {
        builder
            .with_name("DataElement")
            .with_get("de_type", |d: &mut DataElement| rhai::INT::from(d.de_type))
            // Blob (alias of Vec<u8>) provides various convenience methods
            // https://rhai.rs/book/language/blobs.html
            .with_get("contents", |d: &mut DataElement| rhai::Blob::from(d.contents.clone()))
            .on_debug(|a| format!("{a:?}"));
    }
}

impl<F: PacketFlavor> From<DeserializedDataElement<F>> for DataElement {
    fn from(value: DeserializedDataElement<F>) -> Self {
        Self { de_type: value.de_type_code().into(), contents: value.de_contents() }
    }
}

impl<'adv> From<&extended::deserialize::data_element::DataElement<'adv>> for DataElement {
    fn from(value: &extended::deserialize::data_element::DataElement<'adv>) -> Self {
        Self { de_type: value.de_type().into(), contents: value.contents().to_vec() }
    }
}
