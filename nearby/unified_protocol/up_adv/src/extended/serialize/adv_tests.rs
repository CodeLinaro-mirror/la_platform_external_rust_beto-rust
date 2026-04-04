// Copyright 2022 Google LLC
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

#![allow(clippy::unwrap_used)]

extern crate std;
use super::*;
use crate::extended::serialize::section_tests::{fill_section_builder, DummyDataElement};
use crate::extended::V1_ENCODING_UNENCRYPTED;
use crypto_provider::CryptoProvider;
use crypto_provider_default::CryptoProviderImpl;
use std::{prelude::rust_2021::*, vec};

const TEST_BUFFER_SIZE: usize = 250;

#[test]
fn new_with_random_salt_works() {
    let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
    let adv_builder =
        AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_with_random_salt(
            buffer, &mut rng,
        );

    let adv = adv_builder.into_advertisement();
    // Header should be 0x30
    assert_eq!(adv.as_slice()[0], 0x30);
    // Salt length
    assert_eq!(adv.as_slice().len(), 17);
}

#[test]
fn test_new_wakeup_with_fih() {
    let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
    let fih = [0x11, 0x22, 0x33];
    let adv_builder =
        AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_wakeup_with_fih(
            buffer, fih,
        );

    let adv = adv_builder.into_advertisement();
    // Header should be 0x20 (V1) | 0x08 (FIH) | 0x01 (Wakeup) = 0x29
    assert_eq!(adv.as_slice()[0], 0x29);
    // FIH should follow the header
    assert_eq!(&adv.as_slice()[1..4], &fih);
    // Total length: 1 (header) + 3 (FIH) = 4
    assert_eq!(adv.as_slice().len(), 4);
}

#[test]
fn adv_encode_unencrypted() {
    let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder =
        AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut public_identity_section_builder =
        adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
    public_identity_section_builder
        .add_de(&DummyDataElement { de_type: 30_u8.into(), data: vec![] })
        .unwrap();

    public_identity_section_builder.add_to_advertisement::<CryptoProviderImpl>();

    assert_eq!(
        &[
            0x20, // UP version header
            V1_ENCODING_UNENCRYPTED.0,
            0x02, // section len
            0x80, // de header, 0 length
            30,
        ],
        adv_builder.into_advertisement().as_slice()
    )
}

#[test]
fn adding_any_ble5_allowed_section_length_always_works_for_single_section() {
    // up to section len - 2 to leave room for UP version header, section length,
    // and header
    for section_contents_len in 0..=TEST_BUFFER_SIZE - 3 {
        let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
        let mut adv_builder =
            AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
        let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
        fill_section_builder(section_contents_len, &mut section_builder).unwrap();

        section_builder.add_to_advertisement::<CryptoProviderImpl>();

        let adv = adv_builder.into_advertisement();
        assert_eq!(
            section_contents_len + 1 + 1 + 1, // UP version header, section length, section header
            adv.as_slice().len(),
            "adv: {:?}\nsection contents len: {}",
            adv.as_slice(),
            section_contents_len
        );
    }

    // one longer won't fit, though
    let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder =
        AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
    assert_eq!(
        AddDataElementError::InsufficientSpace,
        fill_section_builder(TEST_BUFFER_SIZE - 2, &mut section_builder).unwrap_err()
    );
}

#[test]
fn building_capacity_0_ble5_section_works() {
    let buffer = crate::buffer::StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder =
        AdvBuilder::<crate::buffer::StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();

    // leave room for UP version header, section length and header
    fill_section_builder(TEST_BUFFER_SIZE - 3, &mut section_builder).unwrap();

    section_builder.add_to_advertisement::<CryptoProviderImpl>();

    assert_eq!(TEST_BUFFER_SIZE, adv_builder.into_advertisement().as_slice().len());
}

// TODO tests for other encoding types interacting with maximum possible section len
