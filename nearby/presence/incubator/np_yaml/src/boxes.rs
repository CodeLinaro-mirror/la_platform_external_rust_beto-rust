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

//! Wrapper around V0 and V1 advertisement builders
//! to allow for packet flavoring and saltedness to be determined
//! at run-time instead of at compile-time.

use crate::extended_boxes;
use crate::legacy_boxes;
use crypto_provider::CryptoProvider;
use thiserror::Error;

/// An `np_creds_interchange` credential which represents
/// some kind of (V0/V1/V0+V1) broadcast credential.
#[derive(Clone)]
pub struct BroadcastCredential {
    /// The underlying gvendor-agnostic data for the broadcast credential.
    pub data: np_creds_interchange::BroadcastCredential,
    /// Any vendor-specific data stored with the broadcast credential.
    pub vendor_info: np_creds_interchange::VendorInformation,
}

impl BroadcastCredential {
    /// Attempts to convert this [`BroadcastCredential`] into a bare v0
    /// credential for np_adv, raising a `VersionMismatchError` if this
    /// broadcast credential actually has no V0 crypto-materials.
    pub fn into_v0(
        self,
    ) -> Result<np_adv::credential::v0::V0BroadcastCredential, VersionMismatchError> {
        self.data.into_v0().ok_or(VersionMismatchError)
    }
    /// Attempts to convert this [`BroadcastCredential`] into a bare v1
    /// credential for np_adv, raising a `VersionMismatchError` if this
    /// broadcast credential actually has no V1 crypto-materials.
    pub fn into_v1(
        self,
    ) -> Result<np_adv::credential::v1::V1BroadcastCredential, VersionMismatchError> {
        self.data.into_v1().ok_or(VersionMismatchError)
    }
}

impl From<BroadcastCredential> for np_creds_interchange::Credential {
    fn from(cred: BroadcastCredential) -> Self {
        np_creds_interchange::Credential { data: cred.data.into(), vendor_info: cred.vendor_info }
    }
}

/// Boxed version of a salt where the advertisement version
/// for the salt is specified at run-time
pub enum BoxedSalt {
    V0([u8; 2]),
    V1([u8; 16]),
}

impl BoxedSalt {
    /// Attempts to convert this [`BoxedSalt`] into a bare v0 salt
    /// of type `[u8; 2]`, raising a `VersionMismatchError` if the
    /// salt is instead a v1 salt of 16 bytes.
    pub fn into_v0(self) -> Result<[u8; 2], VersionMismatchError> {
        match self {
            BoxedSalt::V0(x) => Ok(x),
            BoxedSalt::V1(_) => Err(VersionMismatchError),
        }
    }
    /// Attempts to convert this [`BoxedSalt`] into a bare v1 salt
    /// of type `[u8; 16]`, raising a `VersionMismatchError` if
    /// the salt is instead a v0 salt of 2 bytes.
    pub fn into_v1(self) -> Result<[u8; 16], VersionMismatchError> {
        match self {
            BoxedSalt::V0(_) => Err(VersionMismatchError),
            BoxedSalt::V1(x) => Ok(x),
        }
    }
}

/// Enum representing the version of an advertisement (V0 or V1)
pub enum Version {
    V0,
    V1,
}

/// Error to raise when an operation expects a specific advertisement
/// version, but one or more operands doesn't match the required version
#[derive(Clone, Debug, Default, Error)]
#[error("Version mismatch")]
pub struct VersionMismatchError;

/// Represents the type of encryption used in an encrypted advertisement
/// [which may be either v0 or v1].
pub enum BoxedEncryptionType {
    Ldt,
    Mic,
}

impl BoxedEncryptionType {
    /// Gets the advertisement version which supports this encryption type.
    fn get_version(&self) -> Version {
        match self {
            BoxedEncryptionType::Ldt => Version::V0,
            BoxedEncryptionType::Mic => Version::V1,
        }
    }
    /// Attempts to convert this `BoxedEncryptionType` to an [`extended_boxes::VerificationType`].
    /// Raises a [`VersionMismatchError`] if this is a legacy-only encryption type.
    fn into_v1(self) -> Result<extended_boxes::VerificationType, VersionMismatchError> {
        match self {
            BoxedEncryptionType::Ldt => Err(VersionMismatchError),
            BoxedEncryptionType::Mic => Ok(extended_boxes::VerificationType::Mic),
        }
    }
}

/// Advertisement-version-agnostic generator for an encrypted identity
pub enum BoxedEncryptedIdentityGenerator {
    V0(legacy_boxes::LdtIdentityGenerator),
    V1(extended_boxes::EncryptedEncoderGenerator),
}

impl BoxedEncryptedIdentityGenerator {
    /// Builds an encrypted [`BoxedEncoder`] specified by this
    /// [`BoxedEncryptedIdentityGenerator`]
    pub fn generate_boxed_identity<C: CryptoProvider>(self) -> BoxedEncoder<C> {
        match self {
            BoxedEncryptedIdentityGenerator::V0(ldt_identity_generator) => {
                BoxedEncoder::V0(ldt_identity_generator.generate_boxed_encoder::<C>())
            }
            BoxedEncryptedIdentityGenerator::V1(encrypted_identity_generator) => {
                BoxedEncoder::V1(encrypted_identity_generator.generate_boxed_identity::<C>())
            }
        }
    }
}

/// Boxed version of an Identity where the advertisement
/// version for the identity is specified at run-time.
pub enum BoxedEncoder<C: CryptoProvider> {
    V0(legacy_boxes::BoxedEncoder<C>),
    V1(extended_boxes::BoxedEncoder),
}

impl<C: CryptoProvider> From<legacy_boxes::BoxedEncoder<C>> for BoxedEncoder<C> {
    fn from(identity: legacy_boxes::BoxedEncoder<C>) -> Self {
        BoxedEncoder::V0(identity)
    }
}

impl<C: CryptoProvider> From<extended_boxes::BoxedEncoder> for BoxedEncoder<C> {
    fn from(identity: extended_boxes::BoxedEncoder) -> Self {
        BoxedEncoder::V1(identity)
    }
}

type ExtendedAdvBuilderRef<'a> = &'a mut np_adv::extended::serialize::AdvBuilder;

/// Advertisement-version-agnostic wrapper around a container for data elements.
/// In V0, this is the entire advertisement, but in V1, this is an individual
/// section of an advertisement.
/// 'a is the lifetime of the containing V1 advertisement [if present],
/// F is the AesCtrFactory used for constructing encrypted extended advertisements,
/// and A is the Aes used for constructing legacy encrypted advertisements.
#[allow(clippy::large_enum_variant)] //~368 bytes or so for the extended section builder, may wanna
                                     //bring that down, but not doing anything for now.
pub enum DataElementContainerBuilder<'a, C: CryptoProvider> {
    V0(legacy_boxes::BoxedAdvBuilder<C>),
    V1(extended_boxes::BoxedSectionBuilder<ExtendedAdvBuilderRef<'a>>),
}

impl<'a, C: CryptoProvider> DataElementContainerBuilder<'a, C> {
    pub fn is_encrypted(&self) -> bool {
        match self {
            DataElementContainerBuilder::V0(x) => x.is_encrypted(),
            DataElementContainerBuilder::V1(x) => x.is_encrypted(),
        }
    }
    pub fn into_v0(self) -> Option<legacy_boxes::BoxedAdvBuilder<C>> {
        match self {
            DataElementContainerBuilder::V0(x) => Some(x),
            _ => None,
        }
    }
    pub fn into_v1(self) -> Option<extended_boxes::BoxedSectionBuilder<ExtendedAdvBuilderRef<'a>>> {
        match self {
            DataElementContainerBuilder::V1(x) => Some(x),
            _ => None,
        }
    }
}

impl<C: CryptoProvider> From<legacy_boxes::BoxedAdvBuilder<C>>
    for DataElementContainerBuilder<'_, C>
{
    fn from(legacy_builder: legacy_boxes::BoxedAdvBuilder<C>) -> Self {
        DataElementContainerBuilder::V0(legacy_builder)
    }
}

impl<'a, C: CryptoProvider> From<extended_boxes::BoxedSectionBuilder<ExtendedAdvBuilderRef<'a>>>
    for DataElementContainerBuilder<'a, C>
{
    fn from(
        extended_builder: extended_boxes::BoxedSectionBuilder<ExtendedAdvBuilderRef<'a>>,
    ) -> Self {
        DataElementContainerBuilder::V1(extended_builder)
    }
}

/// Error generated when attempting to add a data element to a DataElementContainerBuilder
#[derive(Debug, Error)]
pub enum BoxedAddDataElementError {
    /// Errors generated for adding a V0 data element
    #[error(transparent)]
    V0(legacy_boxes::BoxedAddDataElementError),
    #[error("{0:?}")]
    V1(np_adv_dynamic::extended::BoxedAddDataElementError),
    #[error("Supported data element version does not match the version used for the DataElementContainerBuilder")]
    VersionUnsupported,
}

impl From<legacy_boxes::BoxedAddDataElementError> for BoxedAddDataElementError {
    fn from(error: legacy_boxes::BoxedAddDataElementError) -> Self {
        BoxedAddDataElementError::V0(error)
    }
}

impl From<np_adv_dynamic::extended::BoxedAddDataElementError> for BoxedAddDataElementError {
    fn from(error: np_adv_dynamic::extended::BoxedAddDataElementError) -> Self {
        BoxedAddDataElementError::V1(error)
    }
}

impl<C: CryptoProvider> DataElementContainerBuilder<'_, C> {
    /// Adds the DE described by the given DataElementGenerator to this DataElementContainerBuilder
    pub fn add_data_element(
        &mut self,
        data_element: DataElementGenerator,
    ) -> Result<(), BoxedAddDataElementError> {
        match self {
            DataElementContainerBuilder::V0(legacy_adv_builder) => match data_element.into_v0() {
                Some(legacy_data_element) => {
                    legacy_adv_builder.add_data_element(legacy_data_element)?;
                    Ok(())
                }
                None => Err(BoxedAddDataElementError::VersionUnsupported),
            },
            DataElementContainerBuilder::V1(extended_section_builder) => {
                match data_element.into_v1() {
                    Some(extended_data_element) => {
                        extended_section_builder.add_de(&extended_data_element)?;
                        Ok(())
                    }
                    None => Err(BoxedAddDataElementError::VersionUnsupported),
                }
            }
        }
    }
}

/// Enum for things which may translate to data elements in V0, V1, or both.
pub enum DataElementGenerator {
    V0(legacy_boxes::ToBoxedSerializeDataElement),
    V1(extended_boxes::BoxedWriteDataElement),
    Both(BothDataElementGenerator),
}

impl DataElementGenerator {
    /// If this data element is supported in V0, yields a ToBoxedDataElementBundle
    /// describing how to construct the data element payload
    fn into_v0(self) -> Option<legacy_boxes::ToBoxedSerializeDataElement> {
        match self {
            DataElementGenerator::V0(x) => Some(x),
            DataElementGenerator::V1(_) => None,
            DataElementGenerator::Both(x) => x.into_v0(),
        }
    }
    /// If this data element is supported in V1, yields a BoxedWriteDataElement
    /// describing how to write the data element payload
    fn into_v1(self) -> Option<extended_boxes::BoxedWriteDataElement> {
        match self {
            DataElementGenerator::V0(_x) => None,
            DataElementGenerator::V1(x) => Some(x),
            DataElementGenerator::Both(x) => x.into_v1(),
        }
    }
}

impl DataElementGenerator {
    pub fn new_v0<T: Into<legacy_boxes::ToBoxedSerializeDataElement>>(wrapped: T) -> Self {
        let wrapped = wrapped.into();
        DataElementGenerator::V0(wrapped)
    }
    pub fn new_v1<T: Into<extended_boxes::BoxedWriteDataElement>>(wrapped: T) -> Self {
        let wrapped = wrapped.into();
        DataElementGenerator::V1(wrapped)
    }
    pub fn new_both<T: IntoBothDataElements + 'static>(wrapped: T) -> Self {
        DataElementGenerator::Both(BothDataElementGenerator::from(wrapped))
    }
}

/// Object-safe trait for types which may be projected to either
/// [`legacy_boxes::ToBoxedSerializeDataElement`] or [`extended_boxes::BoxedWriteDataElement`].
pub trait IntoBothDataElements {
    //Box<Self> bound is needed for an object-safe trait
    /// Projects a boxed version of this DE to a boxed v0 DE.
    fn into_v0(self: Box<Self>) -> legacy_boxes::ToBoxedSerializeDataElement;
    /// Projects a boxed version of this DE to a boxed v1 DE.
    fn into_v1(self: Box<Self>) -> extended_boxes::BoxedWriteDataElement;
}

impl<
        T: Into<legacy_boxes::ToBoxedSerializeDataElement>
            + Into<extended_boxes::BoxedWriteDataElement>,
    > IntoBothDataElements for T
{
    fn into_v0(self: Box<Self>) -> legacy_boxes::ToBoxedSerializeDataElement {
        let zelf: Self = *self;
        zelf.into()
    }
    fn into_v1(self: Box<Self>) -> extended_boxes::BoxedWriteDataElement {
        let zelf: Self = *self;
        zelf.into()
    }
}

/// Supports the `DataElementGenerator::Both` variant by wrapping trait objects
/// implementing `IntoBothDataElements`
pub struct BothDataElementGenerator {
    wrapped: Box<dyn IntoBothDataElements>,
}

impl BothDataElementGenerator {
    /// Computes the boxed v0 DE projection of this [`BothDataElementGenerator`]
    fn into_v0(self) -> Option<legacy_boxes::ToBoxedSerializeDataElement> {
        Some(self.wrapped.into_v0())
    }
    /// Computes the boxed v1 DE projection of this [`BothDataElementGenerator`]
    fn into_v1(self) -> Option<extended_boxes::BoxedWriteDataElement> {
        Some(self.wrapped.into_v1())
    }
}

impl<I: IntoBothDataElements + 'static> From<I> for BothDataElementGenerator {
    fn from(wrapped: I) -> Self {
        let wrapped = Box::new(wrapped);
        Self { wrapped }
    }
}
