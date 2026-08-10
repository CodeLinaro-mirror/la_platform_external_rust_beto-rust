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

use crate::buffer::StackBuffer;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use rand::rngs::StdRng;
use rand::SeedableRng;
use tinyvec::ArrayVec;

use crypto_provider_default::CryptoProviderImpl;

use crate::v0::data_elements::service_info::{ServiceId, SupportedServicesDataElement};
use crate::v0::deserialize::data_element::DataElementDeserializationResult;
use crate::v0::serialize::UnencryptedSectionEncoder;
use crate::v0::serialize::{section_tests::SectionBuilderExt, AdvBuilder};
use crate::v0::ENCODING_UNENCRYPTED;

use super::*;

const TEST_BUFFER_SIZE: usize = 250;

#[test]
fn deserialize_cast_id() {
    // Successful case
    let cast_id: [u8; CAST_ID_LENGTH] = [5u8; CAST_ID_LENGTH];
    let de = DataElement::new(CastIdDataElement::DE_TYPE, &cast_id, None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a cast id.");
    let DeserializedGoogleDE::CastId(de) = de else {
        panic!("Cast Id data elements don't deserialize to Cast Ids?");
    };
    let de = de.expect("A proper-length cast ID should deserialize correctly.");
    assert_eq!(&cast_id, de.get_id_as_bytes());

    // Failure case
    let bad_cast_id: [u8; CAST_ID_LENGTH + 1] = [5u8; CAST_ID_LENGTH + 1];
    let bad_de = DataElement::new(CastIdDataElement::DE_TYPE, &bad_cast_id, None);
    let bad_de = DeserializedGoogleDE::try_deserialize(bad_de)
        .expect("Should recognize even a malformatted cast id.");
    let DeserializedGoogleDE::CastId(bad_de) = bad_de else {
        panic!("Cast Id data elements don't deserialize to Cast Ids?");
    };
    let _ = bad_de.expect_err("Wrong-length cast IDs should yield a deserialization error.");
}

#[test]
fn serialize_cast_id() {
    let cast_id: [u8; CAST_ID_LENGTH] = [5u8; CAST_ID_LENGTH];
    let de = CastIdDataElement::from(&cast_id);
    let mut sink: ArrayVec<[u8; CAST_ID_LENGTH]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink).expect("Should be able to write a Cast Id.");
    assert_eq!(sink.as_slice(), &cast_id);
}

#[test]
fn deserialize_media_deduplication_id() {
    // Successful case
    let media_deduplication_id: [u8; MEDIA_DEDUPLICATION_ID_LENGTH] =
        [5u8; MEDIA_DEDUPLICATION_ID_LENGTH];
    let de =
        DataElement::new(MediaDeduplicationIdDataElement::DE_TYPE, &media_deduplication_id, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize a media deduplication id.");
    let DeserializedGoogleDE::MediaDeduplicationId(de) = de else {
        panic!(
            "Media deduplication Id data elements don't deserialize to Media deduplication Ids?"
        );
    };
    let de = de.expect("A proper-length media deduplication ID should deserialize correctly.");
    assert_eq!(&media_deduplication_id, de.get_id_as_bytes());

    // Failure case
    let bad_media_deduplication_id: [u8; MEDIA_DEDUPLICATION_ID_LENGTH + 1] =
        [5u8; MEDIA_DEDUPLICATION_ID_LENGTH + 1];
    let bad_de = DataElement::new(
        MediaDeduplicationIdDataElement::DE_TYPE,
        &bad_media_deduplication_id,
        None,
    );
    let bad_de = DeserializedGoogleDE::try_deserialize(bad_de)
        .expect("Should recognize even a malformatted cast id.");
    let DeserializedGoogleDE::MediaDeduplicationId(bad_de) = bad_de else {
        panic!(
            "Media deduplication Id data elements don't deserialize to Media deduplication Ids?"
        );
    };
    assert_eq!(
        bad_de.expect_err(
            "Wrong-length media deduplication IDs should yield a deserialization error."
        ),
        MediaDeduplicationIdDeserializationError::WrongLength
    );
}

#[test]
fn serialize_media_deduplication_id() {
    let media_deduplication_id: [u8; MEDIA_DEDUPLICATION_ID_LENGTH] =
        [5u8; MEDIA_DEDUPLICATION_ID_LENGTH];
    let de = MediaDeduplicationIdDataElement::from(&media_deduplication_id);
    let mut sink: ArrayVec<[u8; MEDIA_DEDUPLICATION_ID_LENGTH]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink)
        .expect("Should be able to write a Media deduplication Id.");
    assert_eq!(sink.as_slice(), &media_deduplication_id);
}

#[test]
fn deserialize_broadcast_session_id() {
    // Successful case (variable lengths)
    for len in MIN_BROADCAST_SESSION_ID_LENGTH..=MAX_BROADCAST_SESSION_ID_LENGTH {
        let broadcast_session_id = vec![b'a'; len];
        let de =
            DataElement::new(BroadcastSessionIdDataElement::DE_TYPE, &broadcast_session_id, None);
        let de = DeserializedGoogleDE::try_deserialize(de)
            .expect("Should recognize a broadcast session ID.");
        let DeserializedGoogleDE::BroadcastSessionId(de) = de else {
            panic!("Broadcast Session ID data elements don't deserialize to broadcast sessions?");
        };
        let de = de.expect("A proper-length broadcast session ID should deserialize correctly.");
        assert_eq!(broadcast_session_id.as_slice(), de.broadcast_session_id.as_slice());
    }

    // Failure case: wrong length (too long)
    let bad_broadcast_session_id = [b'a'; MAX_BROADCAST_SESSION_ID_LENGTH + 1];
    let bad_de =
        DataElement::new(BroadcastSessionIdDataElement::DE_TYPE, &bad_broadcast_session_id, None);
    let bad_de = DeserializedGoogleDE::try_deserialize(bad_de)
        .expect("Should recognize even a malformatted broadcast session ID.");
    let DeserializedGoogleDE::BroadcastSessionId(bad_de) = bad_de else {
        panic!("Broadcast Session ID data elements don't deserialize to broadcast sessions?");
    };
    assert_eq!(bad_de.unwrap_err(), BroadcastSessionIdMalformed::WrongLength);

    /* Add back when alphanumeric constraint is enforced.
    // Failure case: not alphanumeric
    let bad_broadcast_session_id = [b' '; 5];
    let bad_de =
        DataElement::new(BroadcastSessionIdDataElement::DE_TYPE, &bad_broadcast_session_id, None);
    let bad_de = DeserializedGoogleDE::try_deserialize(bad_de)
        .expect("Should recognize even a malformatted broadcast session ID.");
    let DeserializedGoogleDE::BroadcastSessionId(bad_de) = bad_de else {
        panic!("Broadcast Session ID data elements don't deserialize to broadcast sessions?");
    };
    assert_eq!(bad_de.unwrap_err(), BroadcastSessionIdMalformed::NotAlphanumeric);
     */
}

#[test]
fn serialize_broadcast_session_id() {
    for len in MIN_BROADCAST_SESSION_ID_LENGTH..=MAX_BROADCAST_SESSION_ID_LENGTH {
        let broadcast_session_id = vec![b'1'; len];
        let de = BroadcastSessionIdDataElement::try_from(broadcast_session_id.as_slice()).unwrap();
        let mut sink: ArrayVec<[u8; MAX_BROADCAST_SESSION_ID_LENGTH]> = ArrayVec::new();
        de.write_de_contents(Unsalted, &mut sink)
            .expect("Should be able to write a Broadcast Session ID.");
        assert_eq!(sink.as_slice(), broadcast_session_id.as_slice());
    }
}

#[test]
fn deserialize_discovery_type() {
    // Success case, with a recognized discovery type.
    let discovery_type = DiscoveryType::Active;
    let discovery_type_bytes: [u8; 1] = [discovery_type as u8];
    let de = DataElement::new(DiscoveryTypeDataElement::DE_TYPE, &discovery_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a discovery type.");
    let DeserializedGoogleDE::DiscoveryType(de) = de else {
        panic!("Discovery type data elements don't deserialize to discovery types?");
    };
    let de = de.expect("One byte discovery types should always deserialize.");
    let reconstructed_discovery_type = DiscoveryType::from(de);
    assert_eq!(reconstructed_discovery_type, discovery_type);

    // Failure case: unknown type
    let discovery_type_bytes: [u8; 1] = [42u8];
    let de = DataElement::new(DiscoveryTypeDataElement::DE_TYPE, &discovery_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even an out-of-range discovery type.");
    let DeserializedGoogleDE::DiscoveryType(de) = de else {
        panic!("Discovery type data elements don't deserialize to discovery types?");
    };
    let err = de.expect_err("Unknown discovery type should not deserialize.");
    assert_eq!(err, DiscoveryTypeMalformed::UnknownType);

    // Failure case: More than one byte.
    let bad_discovery_type_bytes: [u8; 2] = [1u8, 2u8];
    let de = DataElement::new(DiscoveryTypeDataElement::DE_TYPE, &bad_discovery_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even a malformatted discovery type.");
    let DeserializedGoogleDE::DiscoveryType(de) = de else {
        panic!("Discovery type data elements don't deserialize to discovery types?");
    };
    let err = de.expect_err("Discovery types should always be expressed in one byte.");
    assert_eq!(err, DiscoveryTypeMalformed::WrongLength);
}

#[test]
fn serialize_discovery_type() {
    let discovery_type = DiscoveryTypeDataElement::from(DiscoveryType::Ambient);
    let mut sink: ArrayVec<[u8; 1]> = ArrayVec::new();
    discovery_type
        .write_de_contents(Unsalted, &mut sink)
        .expect("Should be able to write a discovery type.");
    assert_eq!(sink.as_slice(), &[DiscoveryType::Ambient as u8]);
}

#[test]
fn deserialize_device_type() {
    // Success case, with a recognized device type.
    let device_type = DeviceType::Tv;
    let device_type_bytes: [u8; 1] = [u8::from(device_type)];
    let de = DataElement::new(DeviceTypeDataElement::DE_TYPE, &device_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a device type.");
    let DeserializedGoogleDE::DeviceType(de) = de else {
        panic!("Device type data elements don't deserialize to form factors?");
    };
    let de = de.expect("One byte device types should always deserialize.");
    let reconstructed_form_device_type =
        DeviceType::try_from(de).expect("Tv should be a form factor.");
    assert_eq!(reconstructed_form_device_type, device_type);

    // Success case, with an unrecognized device type.
    let device_type_bytes: [u8; 1] = [255u8];
    let de = DataElement::new(DeviceTypeDataElement::DE_TYPE, &device_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even an out-of-range device type.");
    let DeserializedGoogleDE::DeviceType(de) = de else {
        panic!("Device type data elements don't deserialize to form factors?");
    };
    let de = de.expect("One byte device types should always deserialize.");
    let device_type_val = DeviceType::try_from(de)
        .expect_err("I strongly doubt that there are 255 recognizable form factors.");
    assert_eq!(device_type_val, 255u8);

    // Failure case: More than one byte.
    let bad_device_type_bytes: [u8; 2] = [1u8, 255u8];
    let de = DataElement::new(DeviceTypeDataElement::DE_TYPE, &bad_device_type_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even a malformatted device type.");
    let DeserializedGoogleDE::DeviceType(de) = de else {
        panic!("Device type data elements don't deserialize to form factors?");
    };
    let err = de.expect_err("Device types should always be expressed in one byte.");
    assert_eq!(DeviceTypeDeserializationError::WrongLength, err);
}

#[test]
fn serialize_device_type() {
    let device_type = DeviceType::Laptop;
    let device_type_de = DeviceTypeDataElement::from(device_type);
    let mut sink: ArrayVec<[u8; 1]> = ArrayVec::new();
    device_type_de
        .write_de_contents(Unsalted, &mut sink)
        .expect("Should be able to write a device type.");
    assert_eq!(sink.as_slice(), &[u8::from(device_type)]);
}

#[test]
fn deserialize_device_information() {
    // Success case: Phone, not truncated, with name
    let device_type = DeviceType::Phone;
    let name = "my-device";
    let mut bytes = vec![(u8::from(device_type)) << 4];
    bytes.extend_from_slice(name.as_bytes());

    let de = DataElement::new(DeviceInformationDataElement::DE_TYPE, &bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize a device information DE.");
    let DeserializedGoogleDE::DeviceInformation(de) = de else {
        panic!("Device information data elements don't deserialize correctly?");
    };
    let de = de.expect("Well formed device information DEs should always deserialize.");
    assert_eq!(de.device_type, device_type);
    assert!(!de.name_truncated);
    assert_eq!(de.name, Some(name));

    // Success case: Tablet, truncated, no name
    let device_type = DeviceType::Tablet;
    let bytes = [(u8::from(device_type) << 4) | 0x01];
    let de = DataElement::new(DeviceInformationDataElement::DE_TYPE, &bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize a device information DE.");
    let DeserializedGoogleDE::DeviceInformation(de) = de else {
        panic!("Device information data elements don't deserialize correctly?");
    };
    let de = de.expect("Well formed device information DEs should always deserialize.");
    assert_eq!(de.device_type, device_type);
    assert!(de.name_truncated);
    assert_eq!(de.name, None);

    // Failure case: Empty payload
    let de = DataElement::new(DeviceInformationDataElement::DE_TYPE, &[], None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even an empty device information DE.");
    let DeserializedGoogleDE::DeviceInformation(de) = de else {
        panic!("Device information data elements don't deserialize correctly?");
    };
    let err = de.expect_err("Empty payload should fail to deserialize.");
    assert_eq!(err, DeviceInformationDeserializationError::Empty);

    // Failure case: invalid UTF-8 name
    let bad_utf8_bytes = [0xF0, 0xFF, 0xFE, 0xFD];
    let de = DataElement::new(DeviceInformationDataElement::DE_TYPE, &bad_utf8_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even an invalid device information DE.");
    let DeserializedGoogleDE::DeviceInformation(de) = de else {
        panic!("Device information data elements don't deserialize correctly?");
    };
    let err = de.expect_err("Invalid UTF-8 should fail to deserialize.");
    assert_eq!(err, DeviceInformationDeserializationError::Utf8Error);
}

#[test]
fn serialize_device_information() {
    let device_type = DeviceType::Laptop;
    let name = "my-laptop";
    let de = DeviceInformationDataElement::new(device_type, true, Some(name));
    let mut sink: ArrayVec<[u8; MAX_DE_LEN]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink)
        .expect("Should be able to write a device information DE.");
    let mut expected = vec![(u8::from(device_type) << 4) | 0x01];
    expected.extend_from_slice(name.as_bytes());
    assert_eq!(sink.as_slice(), expected.as_slice());
}

#[test]
fn serialize_tx_power_de() {
    let buffer = StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder = AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();

    let tx_power = TxPower::try_from(3_i8).unwrap();
    section_builder.add_de(&TxPowerDataElement::from(tx_power)).unwrap();

    assert_eq!(
        &[
            ENCODING_UNENCRYPTED.0,
            2,    // section len
            0x13, // len 1 type 0x03
            3
        ],
        section_builder.into_section::<CryptoProviderImpl>().as_slice()
    );
}

#[test]
fn serialize_supported_services_de() {
    let buffer = StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder = AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();

    let supported_services = SupportedServicesDataElement::try_from_service_ids(&[
        ServiceId::from(0_u8),
        ServiceId::from(8_u8),
    ])
    .unwrap();

    section_builder.add_de(&supported_services).unwrap();

    assert_eq!(
        &[
            ENCODING_UNENCRYPTED.0,
            3,    // section len (1 byte DE header + 2 bytes content)
            0x26, // len 2 type 0x06
            0x80,
            0x80 // bitmask
        ],
        section_builder.into_section::<CryptoProviderImpl>().as_slice()
    );
}

#[rustfmt::skip]
#[test]
fn serialize_context_sync_seq_num_de() {
    let buffer = StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut adv_builder = AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let mut section_builder =
        adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();

    let de = ContextSyncSeqNum::try_from(3).unwrap();
    let de = ContextSyncSeqNumDataElement::from(de);
    section_builder.add_de(&de).unwrap();

    assert_eq!(
        &[
            ENCODING_UNENCRYPTED.0,
            3, // section len
            0x81, 0x13, // len 1 type 0x13
            3,    // seq num
        ],
        section_builder.into_section::<CryptoProviderImpl>().as_slice()
    );
}

#[test]
fn deserialize_device_platform() {
    // Success case
    let platform = DevicePlatform::Android;
    let platform_bytes: [u8; 1] = [platform as u8];
    let de = DataElement::new(DevicePlatformDataElement::DE_TYPE, &platform_bytes, None);
    let de =
        DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a device platform.");
    let DeserializedGoogleDE::DevicePlatform(de) = de else {
        panic!("Device platform data elements don't deserialize to device platforms?");
    };
    let de = de.expect("One byte device platforms should always deserialize.");
    assert_eq!(DevicePlatform::from(de), platform);

    // Failure case: unknown platform
    let platform_bytes: [u8; 1] = [0xFF];
    let de = DataElement::new(DevicePlatformDataElement::DE_TYPE, &platform_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even an out-of-range platform.");
    let DeserializedGoogleDE::DevicePlatform(de) = de else {
        panic!("Device platform data elements don't deserialize to device platforms?");
    };
    let err = de.expect_err("Unknown platform should not deserialize.");
    assert_eq!(err, DevicePlatformMalformed::UnknownPlatform);

    // Failure case: wrong length
    let platform_bytes: [u8; 2] = [1, 2];
    let de = DataElement::new(DevicePlatformDataElement::DE_TYPE, &platform_bytes, None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even a malformatted platform.");
    let DeserializedGoogleDE::DevicePlatform(de) = de else {
        panic!("Device platform data elements don't deserialize to device platforms?");
    };
    let err = de.expect_err("Device platform should be 1 byte.");
    assert_eq!(err, DevicePlatformMalformed::WrongLength);
}

#[test]
fn serialize_device_platform() {
    let platform = DevicePlatform::Ios;
    let de = DevicePlatformDataElement::from(platform);
    let mut sink: ArrayVec<[u8; 1]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink).expect("Should be able to write a device platform.");
    assert_eq!(sink.as_slice(), &[platform as u8]);
}

#[test]
fn deserialize_wifi_aware_supported() {
    // Success case
    let de = DataElement::new(WifiAwareSupportedDataElement::DE_TYPE, &[], None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize a Wi-Fi Aware supported DE.");
    let DeserializedGoogleDE::WifiAwareSupported(de) = de else {
        panic!("Wi-Fi Aware supported data elements don't deserialize correctly?");
    };
    let _ = de.expect("Zero length Wi-Fi Aware supported DE should deserialize.");

    // Failure case: wrong length
    let de = DataElement::new(WifiAwareSupportedDataElement::DE_TYPE, &[0x01], None);
    let de = DeserializedGoogleDE::try_deserialize(de)
        .expect("Should recognize even a malformatted Wi-Fi Aware supported DE.");
    let DeserializedGoogleDE::WifiAwareSupported(de) = de else {
        panic!("Wi-Fi Aware supported data elements don't deserialize correctly?");
    };
    let err = de.expect_err("Wi-Fi Aware supported DE should be 0 length.");
    assert_eq!(err, WifiAwareSupportedMalformed::WrongLength);
}

#[test]
fn serialize_wifi_aware_supported() {
    let de = WifiAwareSupportedDataElement;
    let mut sink: ArrayVec<[u8; 0]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink)
        .expect("Should be able to write a Wi-Fi Aware supported DE.");
    let expected: &[u8] = &[];
    assert_eq!(sink.as_slice(), expected);
}

#[test]
fn deserialize_timestamp() {
    // Success case: small value (1 byte VLQ)
    let hours = 100;
    let mut bytes = ArrayVec::<[u8; 10]>::new();
    let _ = crate::helpers::write_vlq(hours, &mut bytes).unwrap();
    let de = DataElement::new(TimestampDataElement::DE_TYPE, bytes.as_slice(), None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a timestamp DE.");
    let DeserializedGoogleDE::Timestamp(de) = de else {
        panic!("Timestamp data elements don't deserialize correctly?");
    };
    let de = de.expect("Well formed timestamp DEs should always deserialize.");
    assert_eq!(de.hours_since_unix_epoch, hours as u32);

    // Success case: larger value (2 byte VLQ)
    let hours = 50000;
    let mut bytes = ArrayVec::<[u8; 10]>::new();
    let _ = crate::helpers::write_vlq(hours, &mut bytes).unwrap();
    let de = DataElement::new(TimestampDataElement::DE_TYPE, bytes.as_slice(), None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a timestamp DE.");
    let DeserializedGoogleDE::Timestamp(de) = de else {
        panic!("Timestamp data elements don't deserialize correctly?");
    };
    let de = de.expect("Well formed timestamp DEs should always deserialize.");
    assert_eq!(de.hours_since_unix_epoch, hours as u32);

    // Failure case: trailing bytes
    let mut bytes = ArrayVec::<[u8; 10]>::new();
    let _ = crate::helpers::write_vlq(100, &mut bytes).unwrap();
    bytes.push(0);
    let de = DataElement::new(TimestampDataElement::DE_TYPE, bytes.as_slice(), None);
    let de = DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a timestamp DE.");
    let DeserializedGoogleDE::Timestamp(de) = de else {
        panic!("Timestamp data elements don't deserialize correctly?");
    };
    let err = de.expect_err("Trailing bytes should fail to deserialize.");
    assert_eq!(err, TimestampDeserializationError::TrailingBytes);
}

#[test]
fn serialize_timestamp() {
    let hours = 52560;
    let de = TimestampDataElement::from(hours);
    let mut sink: ArrayVec<[u8; 10]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink).expect("Should be able to write a timestamp DE.");
    let mut expected = ArrayVec::<[u8; 10]>::new();
    let _ = crate::helpers::write_vlq(hours as usize, &mut expected).unwrap();
    assert_eq!(sink.as_slice(), expected.as_slice());
}
#[test]
fn deserialize_ble_l2cap_psm() {
    // Success case
    let psm = 0x1234u16;
    let psm_bytes = psm.to_le_bytes();
    let de = DataElement::new(BleL2capPsmDataElement::DE_TYPE, &psm_bytes, None);
    let de =
        DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a BLE L2CAP PSM DE.");
    let DeserializedGoogleDE::BleL2capPsm(de) = de else {
        panic!("BLE L2CAP PSM data elements don't deserialize correctly?");
    };
    let de = de.expect("Well formed BLE L2CAP PSM DEs should always deserialize.");
    assert_eq!(de.psm, psm);

    // Failure case: wrong length
    let de = DataElement::new(BleL2capPsmDataElement::DE_TYPE, &[0x01], None);
    let de =
        DeserializedGoogleDE::try_deserialize(de).expect("Should recognize a BLE L2CAP PSM DE.");
    let DeserializedGoogleDE::BleL2capPsm(de) = de else {
        panic!("BLE L2CAP PSM data elements don't deserialize correctly?");
    };
    let err = de.expect_err("Wrong length should fail to deserialize.");
    assert_eq!(err, BleL2capPsmMalformed::WrongLength);
}

#[test]
fn serialize_ble_l2cap_psm() {
    let psm = 0xABCDu16;
    let de = BleL2capPsmDataElement::from(psm);
    let mut sink: ArrayVec<[u8; 2]> = ArrayVec::new();
    de.write_de_contents(Unsalted, &mut sink).expect("Should be able to write a BLE L2CAP PSM DE.");
    assert_eq!(sink.as_slice(), &psm.to_le_bytes());
}

fn random_ble_connectivity_info<R: rand::Rng>(rng: &mut R) -> BleConnectivityInfo {
    let mut result = BleConnectivityInfo::default();
    if rng.gen_bool(0.5) {
        result.mac_address = Some(rand_ext::random_bytes_rc(rng));
    }
    if rng.gen_bool(0.5) {
        let len = rng.gen_range(0..=MAX_GATT_SERVICE_IDENTIFIER_LEN);
        let contents = rand_ext::random_bytes_rc(rng);
        result.gatt_service_identifier = Some(ArrayVec::from_array_len(contents, len));
    }
    if rng.gen_bool(0.5) {
        result.psm = Some(rand_ext::random_bytes_rc(rng));
    }
    if rng.gen_bool(0.5) {
        result.device_token = Some(rand_ext::random_bytes_rc(rng));
    }
    result
}

fn random_wifi_lan_connectivity_info<R: rand::Rng>(rng: &mut R) -> WifiLanConnectivityInfo {
    let mut result = WifiLanConnectivityInfo::default();
    match rng.gen_range(0..=2) {
        1 => {
            let addr: u32 = rng.gen();
            result.ip = Some(net::Ipv4Addr::from(addr).into());
        }
        2 => {
            let addr: u128 = rng.gen();
            result.ip = Some(net::Ipv6Addr::from(addr).into());
        }
        _ => {}
    }
    if rng.gen_bool(0.5) {
        result.port = Some(rng.gen());
    }
    if rng.gen_bool(0.5) {
        result.bssid = Some(rand_ext::random_bytes_rc(rng));
    }
    result
}

fn test_connectivity_info_component_roundtrip<
    T: ConnectivityInfoComponent + Eq + core::fmt::Debug,
>(
    input: T,
) {
    if input.is_some() {
        let mut serialized = Vec::new();
        serialized.push(input.field_bitmask());
        input
            .serialize_field_values_into_payload(&mut serialized)
            .expect("Should be able to serialize nonempty connectivity info components.");
        let serialized = serialized;

        let (remaining, output) = T::parse_from_payload(&serialized)
            .expect("Serializable connectivity info components should be deserializable.");
        let empty_slice: &[u8] = &[];
        assert_eq!(
            remaining, empty_slice,
            "Deserializing serialized connectivity info components should take all bytes."
        );
        assert_eq!(input, output, "Serialization->Deserialization round trip for connectivity info components should be the identity.");
    }
}

#[test]
fn roundtrip_ble_connectivity_info() {
    let mut rng = StdRng::from_entropy();
    for _ in 0..10_000 {
        let input = random_ble_connectivity_info(&mut rng);
        test_connectivity_info_component_roundtrip(input);
    }
}

#[test]
fn roundtrip_wifi_lan_connectivity_info() {
    let mut rng = StdRng::from_entropy();
    for _ in 0..10_000 {
        let input = random_wifi_lan_connectivity_info(&mut rng);
        test_connectivity_info_component_roundtrip(input);
    }
}

#[test]
fn roundtrip_connectivity_info() {
    let mut rng = StdRng::from_entropy();
    for _ in 0..10_000 {
        let input = ConnectivityInfoDataElement {
            ble_info: random_ble_connectivity_info(&mut rng),
            wifi_lan_info: random_wifi_lan_connectivity_info(&mut rng),
        };

        if !input.is_some() {
            continue;
        }

        let mut serialized = Vec::new();
        input
            .write_de_contents(Unsalted, &mut serialized)
            .expect("Should be able to serialize nonempty connectivity info");
        let serialized = serialized;

        let output = ConnectivityInfoDataElement::try_deserialize(None, &serialized)
            .expect("Should be able to successfully deserialize serialized connectivity info");
        assert_eq!(
            input, output,
            "Connectivity info serialization->deserialization round-trip should be the identity."
        );
    }
}

#[test]
fn connectivity_info_trailing_mediums_ignored() {
    for extra_medium in 2..=255u8 {
        let input = ConnectivityInfoDataElement {
            ble_info: BleConnectivityInfo { psm: Some([0u8, 255u8]), ..Default::default() },
            wifi_lan_info: WifiLanConnectivityInfo { port: Some(u16::MAX), ..Default::default() },
        };

        let mut buffer = Vec::new();
        input.write_de_contents(Unsalted, &mut buffer).unwrap();
        buffer.push(extra_medium);
        // Fake medium contents.
        buffer.extend_from_slice(&[1u8; 10]);
        let buffer = buffer;

        let output = ConnectivityInfoDataElement::try_deserialize(None, &buffer)
            .expect("Connectivity info should be forward-extensible in deserialization");
        assert_eq!(
            input, output,
            "Connectivity info forward-extensibility should not affect known components"
        );
    }
}

#[test]
fn connectivity_info_no_components() {
    let err = ConnectivityInfoDataElement::try_deserialize(None, &[])
        .expect_err("Empty connectivity info should not successfully deserialize.");
    assert_eq!(err, ConnectivityInfoDeserializationError::NoComponents);
}

#[test]
fn connectivity_info_duplicate_components() {
    let ble_info = BleConnectivityInfo { psm: Some([1u8, 2u8]), ..Default::default() };

    let mut buffer = Vec::new();
    ble_info.serialize_if_populated(&mut buffer).unwrap();
    ble_info.serialize_if_populated(&mut buffer).unwrap();
    let buffer = buffer;

    let err = ConnectivityInfoDataElement::try_deserialize(None, &buffer).expect_err(
        "Duplicate connectivity info components should yield an error on deserialization",
    );
    assert_eq!(err, ConnectivityInfoDeserializationError::DuplicateComponents);
}

#[test]
fn connectivity_info_components_out_of_order() {
    let ble_info = BleConnectivityInfo { psm: Some([1u8, 2u8]), ..Default::default() };
    let wifi_lan_info = WifiLanConnectivityInfo { port: Some(16u16), ..Default::default() };

    let mut buffer = Vec::new();
    wifi_lan_info.serialize_if_populated(&mut buffer).unwrap();
    ble_info.serialize_if_populated(&mut buffer).unwrap();
    let buffer = buffer;

    let err = ConnectivityInfoDataElement::try_deserialize(None, &buffer).expect_err(
        "Out-of-order connectivity info components should yield an error on deserialization",
    );
    assert_eq!(err, ConnectivityInfoDeserializationError::ComponentsOutOfOrder);
}

#[test]
fn connectivity_info_deserialize_empty_component() {
    // Wifi-LAN with empty bitmask.
    let buffer = [1u8, 0u8];

    let err = ConnectivityInfoDataElement::try_deserialize(None, &buffer).expect_err(
        "Connectivity info with an empty component should yield a deserialization error.",
    );
    assert_eq!(err, ConnectivityInfoDeserializationError::ComponentParseFailure(1));
}

#[test]
fn wifi_connectivity_info_no_ipv4_and_ipv6() {
    let contents = [
        0b11000000, // Bitmask selecting ipv4 and ipv6.
        192u8, 168u8, 1u8, 1u8, // Test Ipv4 address
        1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8, 9u8, 10u8, 11u8, 12u8, 13u8, 14u8, 15u8,
        16u8, // Test Ipv6 address
    ];
    let _ = WifiLanConnectivityInfo::parse_from_payload(&contents)
        .expect_err("Should not be able to specify both IPv4 and Ipv6 in WifiLanConnectivityInfo");
}

#[test]
fn ble_connectivity_info_no_disallowed_bitmasks() {
    // The top four bits of the BLE mask are taken, and the bottom
    // four bits are explicitly disallowed.
    for disallowed_bitmask in 1u8..=15u8 {
        let _ = BleConnectivityInfo::parse_from_payload(&[disallowed_bitmask])
            .expect_err(&format!("Bitmask {disallowed_bitmask} should be disallowed"));
    }
}

#[test]
fn wifi_lan_connectivity_info_no_disallowed_bitmasks() {
    // The top four bits of the Wifi-lan mask are taken, and the bottom
    // four bits are explicitly disallowed.
    for disallowed_bitmask in 1u8..=15u8 {
        let _ = WifiLanConnectivityInfo::parse_from_payload(&[disallowed_bitmask])
            .expect_err(&format!("Bitmask {disallowed_bitmask} should be disallowed"));
    }
}

#[test]
fn capabilities_bitmask() {
    let mut caps = CapabilitiesDataElement::new();
    assert_eq!(caps.capability_bitset.0, 0b0000_0000);

    caps.capability_bitset.add(DeviceCapability::InternetConnectivity);
    assert_eq!(caps.capability_bitset.0, 0b0000_0001);
    assert!(caps.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!caps.capability_bitset.has(DeviceCapability::Speaker));

    caps.capability_bitset.add(DeviceCapability::Speaker);
    assert_eq!(caps.capability_bitset.0, 0b0000_1001);
    assert!(caps.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(caps.capability_bitset.has(DeviceCapability::Speaker));

    let byte: u8 = caps.capability_bitset.into();
    assert_eq!(byte, 0b0000_1001);
}

#[test]
fn capabilities_from_capability_bitset() {
    let bitset = CapabilityBitset::try_from(0b0000_1101).unwrap();
    let caps = CapabilitiesDataElement::from(bitset);
    assert!(caps.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!caps.capability_bitset.has(DeviceCapability::CastReceiver));
    assert!(caps.capability_bitset.has(DeviceCapability::Camera));
    assert!(caps.capability_bitset.has(DeviceCapability::Speaker));
}

#[test]
fn deserialize_capabilities_de() {
    let caps = CapabilitiesDataElement::try_deserialize(None, &[0b0000_0101]).unwrap();
    assert!(caps.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!caps.capability_bitset.has(DeviceCapability::CastReceiver));
    assert!(caps.capability_bitset.has(DeviceCapability::Camera));
    assert!(!caps.capability_bitset.has(DeviceCapability::Speaker));
}

#[test]
fn deserialize_capabilities_de_invalid_length() {
    let err = CapabilitiesDataElement::try_deserialize(None, &[0b0, 0b1]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::InvalidLength);
    let err = CapabilitiesDataElement::try_deserialize(None, &[]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::InvalidLength);
}

#[test]
fn deserialize_capabilities_de_reserved_bits() {
    let err = CapabilitiesDataElement::try_deserialize(None, &[0b1000_0001]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::ReservedBitsSet);
}

#[test]
fn requirements_bitmask() {
    let mut reqs = RequirementsDataElement::new();
    assert_eq!(reqs.capability_bitset.0, 0b0000_0000);

    reqs.capability_bitset.add(DeviceCapability::InternetConnectivity);
    assert_eq!(reqs.capability_bitset.0, 0b0000_0001);
    assert!(reqs.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!reqs.capability_bitset.has(DeviceCapability::Speaker));

    reqs.capability_bitset.add(DeviceCapability::Speaker);
    assert_eq!(reqs.capability_bitset.0, 0b0000_1001);
    assert!(reqs.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(reqs.capability_bitset.has(DeviceCapability::Speaker));

    let byte: u8 = reqs.capability_bitset.into();
    assert_eq!(byte, 0b0000_1001);
}

#[test]
fn requirements_from_capability_bitset() {
    let bitset = CapabilityBitset::try_from(0b0000_1101).unwrap();
    let reqs = RequirementsDataElement::from(bitset);
    assert!(reqs.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!reqs.capability_bitset.has(DeviceCapability::CastReceiver));
    assert!(reqs.capability_bitset.has(DeviceCapability::Camera));
    assert!(reqs.capability_bitset.has(DeviceCapability::Speaker));
}

#[test]
fn deserialize_requirements_de() {
    let reqs = RequirementsDataElement::try_deserialize(None, &[0b0000_0101]).unwrap();
    assert!(reqs.capability_bitset.has(DeviceCapability::InternetConnectivity));
    assert!(!reqs.capability_bitset.has(DeviceCapability::CastReceiver));
    assert!(reqs.capability_bitset.has(DeviceCapability::Camera));
    assert!(!reqs.capability_bitset.has(DeviceCapability::Speaker));
}

#[test]
fn deserialize_requirements_de_invalid_length() {
    let err = RequirementsDataElement::try_deserialize(None, &[0b0, 0b1]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::InvalidLength);
    let err = RequirementsDataElement::try_deserialize(None, &[]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::InvalidLength);
}

#[test]
fn deserialize_requirements_de_reserved_bits() {
    let err = RequirementsDataElement::try_deserialize(None, &[0b1000_0001]).unwrap_err();
    assert_eq!(err, CapabilityBitsetDeserializationError::ReservedBitsSet);
}

#[test]
fn serialize_deserialize_saved_device_filter_de() {
    use crate::credential::book::CredentialBookBuilder;
    use crate::credential::matched::EmptyMatchedCredential;
    use crate::v0::data_elements::saved_device_filter::*;
    use crate::v0::deserialize::Section;
    use crate::{deserialization_arena, deserialize_advertisement};
    use crypto_provider::{CryptoProvider, CryptoRng};
    use crypto_provider_default::CryptoProviderImpl;

    let buffer = StackBuffer::<TEST_BUFFER_SIZE>::new();
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
    let mut adv_builder =
        AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_with_random_salt(buffer, &mut rng);

    let mut section_builder =
        adv_builder.unencrypted_salted_section_builder::<CryptoProviderImpl>().unwrap();

    let pk1 = vec![0x11, 0x22, 0x33];
    let pk2 = vec![0x44, 0x55, 0x66];
    let service_id1 = 12345u128;
    let service_id2 = 67890u128;

    let de = SavedDeviceFilterDataElement::<CryptoProviderImpl>::new(
        vec![pk1.clone(), pk2.clone()],
        vec![service_id1, service_id2],
    );

    section_builder.add_de(&de).unwrap();

    section_builder.add_to_advertisement::<CryptoProviderImpl>();
    let adv = adv_builder.into_advertisement();

    let mut buffer = StackBuffer::<TEST_BUFFER_SIZE>::new();
    let arena = deserialization_arena!(&mut buffer);
    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);

    let deserialized_adv =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .unwrap()
            .into_standard()
            .unwrap();

    let mut sections = deserialized_adv.sections();
    let section = sections.next().unwrap();

    let plaintext_section = match section {
        crate::v0::deserialize::DeserializedSection::Plaintext(p) => p,
        _ => panic!("Expected a plaintext section"),
    };

    let mut des = plaintext_section.iter_data_elements();
    let de_res = des.next().unwrap();
    if let Err(e) = &de_res {
        std::println!("DEBUG: Error parsing DE: {e:?}");
    }
    let de = de_res.unwrap();

    assert_eq!(de.de_type(), DeType::const_from(0x0C));

    let deserialized_filter =
        DeserializedSavedDeviceFilterDE::try_deserialize(de.salt().as_ref(), de.contents())
            .unwrap();

    assert!(deserialized_filter.contains_key::<CryptoProviderImpl>(&pk1, service_id1));
    assert!(deserialized_filter.contains_key::<CryptoProviderImpl>(&pk1, service_id2));
    assert!(deserialized_filter.contains_key::<CryptoProviderImpl>(&pk2, service_id1));
    assert!(deserialized_filter.contains_key::<CryptoProviderImpl>(&pk2, service_id2));

    assert!(!deserialized_filter.contains_key::<CryptoProviderImpl>(&pk1, 99999u128));
    assert!(!deserialized_filter.contains_key::<CryptoProviderImpl>(&[0x00, 0x00], service_id1));
}

mod coverage_gaming {

    use super::*;

    #[test]
    fn de_type_const_from() {
        let _ = DeType::const_from(3);
    }

    #[test]
    fn template() {}
}
