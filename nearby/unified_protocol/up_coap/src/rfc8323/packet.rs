// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use bytes::Bytes;
use core::convert::TryFrom;
use std::collections::{btree_map, BTreeMap, LinkedList};

use crate::rfc8323::{
    error::{IncompatibleOptionValueFormat, InvalidContentFormat, InvalidObserve, MessageError},
    header::{Header, HeaderRaw, MessageClass},
    option_value::{OptionValueType, OptionValueU16, OptionValueU32},
};

macro_rules! u8_to_unsigned_be {
    ($src:ident, $start:expr, $end:expr, $t:ty) => {{
        (0..=$end - $start).rev().fold(0, |acc, i| {
            let byte = *$src.get($start + i).unwrap_or(&0) as $t;
            acc | byte << (i * 8)
        })
    }};
}

/// The CoAP options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CoapOption {
    IfMatch,
    UriHost,
    ETag,
    IfNoneMatch,
    Observe,
    UriPort,
    LocationPath,
    Oscore,
    UriPath,
    ContentFormat,
    MaxAge,
    UriQuery,
    Accept,
    LocationQuery,
    Block2,
    Block1,
    ProxyUri,
    ProxyScheme,
    Size1,
    Size2,
    NoResponse,
    // Signaling options (RFC 8323 Section 5.1)
    MaxMessageSize,
    BlockWiseTransfer,
    Custody,
    BadCsmOption,
    Unknown(u16),
}

impl From<u16> for CoapOption {
    fn from(number: u16) -> CoapOption {
        match number {
            1 => CoapOption::IfMatch,
            2 => CoapOption::MaxMessageSize,
            3 => CoapOption::UriHost,
            4 => CoapOption::BlockWiseTransfer,
            5 => CoapOption::IfNoneMatch,
            6 => CoapOption::Observe,
            7 => CoapOption::UriPort,
            8 => CoapOption::LocationPath,
            9 => CoapOption::Oscore,
            10 => CoapOption::Custody,
            11 => CoapOption::UriPath,
            12 => CoapOption::ContentFormat,
            13 => CoapOption::BadCsmOption,
            14 => CoapOption::MaxAge,
            15 => CoapOption::UriQuery,
            17 => CoapOption::Accept,
            20 => CoapOption::LocationQuery,
            23 => CoapOption::Block2,
            27 => CoapOption::Block1,
            35 => CoapOption::ProxyUri,
            39 => CoapOption::ProxyScheme,
            60 => CoapOption::Size1,
            28 => CoapOption::Size2,
            258 => CoapOption::NoResponse,
            _ => CoapOption::Unknown(number),
        }
    }
}

impl From<CoapOption> for u16 {
    fn from(option: CoapOption) -> u16 {
        match option {
            CoapOption::IfMatch => 1,
            CoapOption::UriHost => 3,
            CoapOption::ETag => 4,
            CoapOption::IfNoneMatch => 5,
            CoapOption::Observe => 6,
            CoapOption::UriPort => 7,
            CoapOption::LocationPath => 8,
            CoapOption::Oscore => 9,
            CoapOption::UriPath => 11,
            CoapOption::ContentFormat => 12,
            CoapOption::MaxAge => 14,
            CoapOption::UriQuery => 15,
            CoapOption::Accept => 17,
            CoapOption::LocationQuery => 20,
            CoapOption::Block2 => 23,
            CoapOption::Block1 => 27,
            CoapOption::ProxyUri => 35,
            CoapOption::ProxyScheme => 39,
            CoapOption::Size1 => 60,
            CoapOption::Size2 => 28,
            CoapOption::NoResponse => 258,
            CoapOption::MaxMessageSize => 2,
            CoapOption::BlockWiseTransfer => 4,
            CoapOption::Custody => 10,
            CoapOption::BadCsmOption => 13,
            CoapOption::Unknown(number) => number,
        }
    }
}

/// The content formats.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ContentFormat {
    TextPlain,
    /// Media-Type: `application/cose; cose-type="cose-encrypt0"`, ID: 16
    ApplicationCoseEncrypt0,
    /// Media-Type: `application/cose; cose-type="cose-mac0"`, ID: 17
    ApplicationCoseMac0,
    /// Media-Type: `application/cose; cose-type="cose-sign1"`, ID: 18
    ApplicationCoseSign1,
    ApplicationAceCbor,
    ImageGif,
    ImageJpeg,
    ImagePng,
    ApplicationLinkFormat,
    ApplicationXML,
    ApplicationOctetStream,
    ApplicationEXI,
    ApplicationJSON,
    ApplicationJsonPatchJson,
    ApplicationMergePatchJson,
    ApplicationCBOR,
    ApplicationCWt,
    ApplicationMultipartCore,
    ApplicationCborSeq,
    /// Media-Type: `application/cose; cose-type="cose-encrypt"`, ID: 96
    ApplicationCoseEncrypt,
    /// Media-Type: `application/cose; cose-type="cose-mac"`, ID: 97
    ApplicationCoseMac,
    /// Media-Type: `application/cose; cose-type="cose-sign"`, ID: 98
    ApplicationCoseSign,
    ApplicationCoseKey,
    ApplicationCoseKeySet,
    ApplicationSenmlJSON,
    ApplicationSensmlJSON,
    ApplicationSenmlCBOR,
    ApplicationSensmlCBOR,
    ApplicationSenmlExi,
    ApplicationSensmlExi,
    /// Media-Type: `application/yang-data+cbor; id=sid`, ID: 140
    ApplicationYangDataCborSid,
    ApplicationCoapGroupJson,
    ApplicationDotsCbor,
    ApplicationMissingBlocksCborSeq,
    /// Media-Type: `application/pkcs7-mime; smime-type=server-generated-key`, ID: 280
    ApplicationPkcs7MimeServerGeneratedKey,
    /// Media-Type: `application/pkcs7-mime; smime-type=certs-only`, ID: 281
    ApplicationPkcs7MimeCertsOnly,
    ApplicationPkcs8,
    ApplicationCsrattrs,
    ApplicationPkcs10,
    ApplicationPkixCert,
    ApplicationAifCbor,
    ApplicationAifJson,
    ApplicationSenmlXML,
    ApplicationSensmlXML,
    ApplicationSenmlEtchJson,
    ApplicationSenmlEtchCbor,
    ApplicationYangDataCbor,
    /// Media-Type: `application/yang-data+cbor; id=name`, ID: 341
    ApplicationYangDataCborName,
    ApplicationTdJson,
    ApplicationVoucherCoseCbor,
    ApplicationVndOcfCbor,
    ApplicationOscore,
    ApplicationJavascript,
    ApplicationJsonDeflate,
    ApplicationCborDeflate,
    ApplicationVndOmaLwm2mTlv,
    ApplicationVndOmaLwm2mJson,
    ApplicationVndOmaLwm2mCbor,
    TextCss,
    ImageSvgXml,
}

impl TryFrom<usize> for ContentFormat {
    type Error = InvalidContentFormat;

    fn try_from(number: usize) -> Result<ContentFormat, InvalidContentFormat> {
        match number {
            0 => Ok(ContentFormat::TextPlain),
            16 => Ok(ContentFormat::ApplicationCoseEncrypt0),
            17 => Ok(ContentFormat::ApplicationCoseMac0),
            18 => Ok(ContentFormat::ApplicationCoseSign1),
            19 => Ok(ContentFormat::ApplicationAceCbor),
            21 => Ok(ContentFormat::ImageGif),
            22 => Ok(ContentFormat::ImageJpeg),
            23 => Ok(ContentFormat::ImagePng),
            40 => Ok(ContentFormat::ApplicationLinkFormat),
            41 => Ok(ContentFormat::ApplicationXML),
            42 => Ok(ContentFormat::ApplicationOctetStream),
            47 => Ok(ContentFormat::ApplicationEXI),
            50 => Ok(ContentFormat::ApplicationJSON),
            51 => Ok(ContentFormat::ApplicationJsonPatchJson),
            52 => Ok(ContentFormat::ApplicationMergePatchJson),
            60 => Ok(ContentFormat::ApplicationCBOR),
            61 => Ok(ContentFormat::ApplicationCWt),
            62 => Ok(ContentFormat::ApplicationMultipartCore),
            63 => Ok(ContentFormat::ApplicationCborSeq),
            96 => Ok(ContentFormat::ApplicationCoseEncrypt),
            97 => Ok(ContentFormat::ApplicationCoseMac),
            98 => Ok(ContentFormat::ApplicationCoseSign),
            101 => Ok(ContentFormat::ApplicationCoseKey),
            102 => Ok(ContentFormat::ApplicationCoseKeySet),
            110 => Ok(ContentFormat::ApplicationSenmlJSON),
            111 => Ok(ContentFormat::ApplicationSensmlJSON),
            112 => Ok(ContentFormat::ApplicationSenmlCBOR),
            113 => Ok(ContentFormat::ApplicationSensmlCBOR),
            114 => Ok(ContentFormat::ApplicationSenmlExi),
            115 => Ok(ContentFormat::ApplicationSensmlExi),
            140 => Ok(ContentFormat::ApplicationYangDataCborSid),
            256 => Ok(ContentFormat::ApplicationCoapGroupJson),
            271 => Ok(ContentFormat::ApplicationDotsCbor),
            272 => Ok(ContentFormat::ApplicationMissingBlocksCborSeq),
            280 => Ok(ContentFormat::ApplicationPkcs7MimeServerGeneratedKey),
            281 => Ok(ContentFormat::ApplicationPkcs7MimeCertsOnly),
            284 => Ok(ContentFormat::ApplicationPkcs8),
            285 => Ok(ContentFormat::ApplicationCsrattrs),
            286 => Ok(ContentFormat::ApplicationPkcs10),
            287 => Ok(ContentFormat::ApplicationPkixCert),
            290 => Ok(ContentFormat::ApplicationAifCbor),
            291 => Ok(ContentFormat::ApplicationAifJson),
            310 => Ok(ContentFormat::ApplicationSenmlXML),
            311 => Ok(ContentFormat::ApplicationSensmlXML),
            320 => Ok(ContentFormat::ApplicationSenmlEtchJson),
            322 => Ok(ContentFormat::ApplicationSenmlEtchCbor),
            340 => Ok(ContentFormat::ApplicationYangDataCbor),
            341 => Ok(ContentFormat::ApplicationYangDataCborName),
            432 => Ok(ContentFormat::ApplicationTdJson),
            836 => Ok(ContentFormat::ApplicationVoucherCoseCbor),
            10000 => Ok(ContentFormat::ApplicationVndOcfCbor),
            10001 => Ok(ContentFormat::ApplicationOscore),
            10002 => Ok(ContentFormat::ApplicationJavascript),
            11050 => Ok(ContentFormat::ApplicationJsonDeflate),
            11060 => Ok(ContentFormat::ApplicationCborDeflate),
            11542 => Ok(ContentFormat::ApplicationVndOmaLwm2mTlv),
            11543 => Ok(ContentFormat::ApplicationVndOmaLwm2mJson),
            11544 => Ok(ContentFormat::ApplicationVndOmaLwm2mCbor),
            20000 => Ok(ContentFormat::TextCss),
            30000 => Ok(ContentFormat::ImageSvgXml),
            _ => Err(InvalidContentFormat),
        }
    }
}

impl From<ContentFormat> for usize {
    fn from(format: ContentFormat) -> usize {
        match format {
            ContentFormat::TextPlain => 0,
            ContentFormat::ApplicationCoseEncrypt0 => 16,
            ContentFormat::ApplicationCoseMac0 => 17,
            ContentFormat::ApplicationCoseSign1 => 18,
            ContentFormat::ApplicationAceCbor => 19,
            ContentFormat::ImageGif => 21,
            ContentFormat::ImageJpeg => 22,
            ContentFormat::ImagePng => 23,
            ContentFormat::ApplicationLinkFormat => 40,
            ContentFormat::ApplicationXML => 41,
            ContentFormat::ApplicationOctetStream => 42,
            ContentFormat::ApplicationEXI => 47,
            ContentFormat::ApplicationJSON => 50,
            ContentFormat::ApplicationJsonPatchJson => 51,
            ContentFormat::ApplicationMergePatchJson => 52,
            ContentFormat::ApplicationCBOR => 60,
            ContentFormat::ApplicationCWt => 61,
            ContentFormat::ApplicationMultipartCore => 62,
            ContentFormat::ApplicationCborSeq => 63,
            ContentFormat::ApplicationCoseEncrypt => 96,
            ContentFormat::ApplicationCoseMac => 97,
            ContentFormat::ApplicationCoseSign => 98,
            ContentFormat::ApplicationCoseKey => 101,
            ContentFormat::ApplicationCoseKeySet => 102,
            ContentFormat::ApplicationSenmlJSON => 110,
            ContentFormat::ApplicationSensmlJSON => 111,
            ContentFormat::ApplicationSenmlCBOR => 112,
            ContentFormat::ApplicationSensmlCBOR => 113,
            ContentFormat::ApplicationSenmlExi => 114,
            ContentFormat::ApplicationSensmlExi => 115,
            ContentFormat::ApplicationYangDataCborSid => 140,
            ContentFormat::ApplicationCoapGroupJson => 256,
            ContentFormat::ApplicationDotsCbor => 271,
            ContentFormat::ApplicationMissingBlocksCborSeq => 272,
            ContentFormat::ApplicationPkcs7MimeServerGeneratedKey => 280,
            ContentFormat::ApplicationPkcs7MimeCertsOnly => 281,
            ContentFormat::ApplicationPkcs8 => 284,
            ContentFormat::ApplicationCsrattrs => 285,
            ContentFormat::ApplicationPkcs10 => 286,
            ContentFormat::ApplicationPkixCert => 287,
            ContentFormat::ApplicationAifCbor => 290,
            ContentFormat::ApplicationAifJson => 291,
            ContentFormat::ApplicationSenmlXML => 310,
            ContentFormat::ApplicationSensmlXML => 311,
            ContentFormat::ApplicationSenmlEtchJson => 320,
            ContentFormat::ApplicationSenmlEtchCbor => 322,
            ContentFormat::ApplicationYangDataCbor => 340,
            ContentFormat::ApplicationYangDataCborName => 341,
            ContentFormat::ApplicationTdJson => 432,
            ContentFormat::ApplicationVoucherCoseCbor => 836,
            ContentFormat::ApplicationVndOcfCbor => 10000,
            ContentFormat::ApplicationOscore => 10001,
            ContentFormat::ApplicationJavascript => 10002,
            ContentFormat::ApplicationJsonDeflate => 11050,
            ContentFormat::ApplicationCborDeflate => 11060,
            ContentFormat::ApplicationVndOmaLwm2mTlv => 11542,
            ContentFormat::ApplicationVndOmaLwm2mJson => 11543,
            ContentFormat::ApplicationVndOmaLwm2mCbor => 11544,
            ContentFormat::TextCss => 20000,
            ContentFormat::ImageSvgXml => 30000,
        }
    }
}

/// The values of the observe option.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ObserveOption {
    Register,
    Deregister,
}

impl TryFrom<usize> for ObserveOption {
    type Error = InvalidObserve;

    fn try_from(number: usize) -> Result<ObserveOption, InvalidObserve> {
        match number {
            0 => Ok(ObserveOption::Register),
            1 => Ok(ObserveOption::Deregister),
            _ => Err(InvalidObserve),
        }
    }
}

impl From<ObserveOption> for usize {
    fn from(observe: ObserveOption) -> usize {
        match observe {
            ObserveOption::Register => 0,
            ObserveOption::Deregister => 1,
        }
    }
}

/// A block-wise transfer option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// The block number.
    pub num: u32,
    /// The "more" bit.
    pub m: bool,
    /// The size exponent (SZX). 0..6 for power-of-two, 7 for BERT.
    pub szx: u8,
}

impl Block {
    /// Create a new Block option
    pub fn new(num: u32, m: bool, szx: u8) -> Self {
        Self { num, m, szx }
    }

    /// Returns the size of the block in bytes.
    /// If SZX=7 (BERT), returns 1024 as the unit.
    pub fn size(&self) -> usize {
        if self.szx == 7 {
            1024
        } else {
            1 << (self.szx + 4)
        }
    }
}

impl From<Block> for Vec<u8> {
    fn from(block: Block) -> Self {
        let mut val = block.num << 4;
        if block.m {
            val |= 0x08;
        }
        val |= (block.szx & 0x07) as u32;

        if val == 0 {
            return Vec::new();
        }

        let mut bytes = Vec::new();
        if val >= 0x01000000 {
            bytes.push((val >> 24) as u8);
        }
        if val >= 0x010000 {
            bytes.push((val >> 16) as u8);
        }
        if val >= 0x0100 {
            bytes.push((val >> 8) as u8);
        }
        bytes.push(val as u8);
        bytes
    }
}

impl TryFrom<Vec<u8>> for Block {
    type Error = IncompatibleOptionValueFormat;

    fn try_from(value: Vec<u8>) -> Result<Self, Self::Error> {
        let mut val = 0u32;
        for b in &value {
            val = (val << 8) | (*b as u32);
        }

        let szx = (val & 0x07) as u8;
        let m = (val & 0x08) != 0;
        let num = val >> 4;

        Ok(Block { num, m, szx })
    }
}

impl OptionValueType for Block {}

/// The CoAP packet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Packet {
    pub header: Header,
    pub(crate) token: Bytes,
    pub(crate) options: BTreeMap<u16, LinkedList<Vec<u8>>>,
    pub payload: Bytes,
}

/// An iterator over the options of a packet.
#[allow(dead_code)]
pub type Options<'a> = btree_map::Iter<'a, u16, LinkedList<Vec<u8>>>;

#[allow(dead_code)]
impl Packet {
    /// Maximum allowed packet size. By default limited to 1280 so that CoAP
    /// fits in a single IPv6 packet.
    pub const MAX_SIZE: usize = 1280;

    /// Creates a new empty CoAP packet.
    pub fn new() -> Packet {
        Default::default()
    }

    /// Returns an iterator over the options of the packet.
    pub fn options(&self) -> Options {
        self.options.iter()
    }

    /// Sets the token.
    pub fn set_token(&mut self, token: Bytes) {
        self.header.set_token_length(token.len() as u8);
        self.token = token;
    }

    /// Returns the token.
    pub fn get_token(&self) -> &[u8] {
        &self.token
    }

    /// Sets an option's values.
    pub fn set_option(&mut self, tp: CoapOption, value: LinkedList<Vec<u8>>) {
        let _ = self.options.insert(tp.into(), value);
    }

    /// Sets an option's values using a structured option value format.
    pub fn set_options_as<T: OptionValueType>(&mut self, tp: CoapOption, value: LinkedList<T>) {
        let raw_value = value.into_iter().map(|x| x.into()).collect();
        self.set_option(tp, raw_value);
    }

    /// Returns an option's values.
    pub fn get_option(&self, tp: CoapOption) -> Option<&LinkedList<Vec<u8>>> {
        self.options.get(&tp.into())
    }

    /// Removes an option.
    pub fn remove_option(&mut self, tp: CoapOption) {
        let _ = self.options.remove(&tp.into());
    }

    /// Returns an option's values all decoded using the specified structured
    /// option value format.
    pub fn get_options_as<T: OptionValueType>(
        &self,
        tp: CoapOption,
    ) -> Option<LinkedList<Result<T, IncompatibleOptionValueFormat>>> {
        self.get_option(tp)
            .map(|options| options.iter().map(|raw_value| T::try_from(raw_value.clone())).collect())
    }

    /// Returns an option's first value as a convenience when only one is
    /// expected.
    pub fn get_first_option(&self, tp: CoapOption) -> Option<&Vec<u8>> {
        self.options.get(&tp.into()).and_then(|options| options.front())
    }

    /// Returns an option's first value as a convenience when only one is
    /// expected.
    pub fn get_first_option_as<T: OptionValueType>(
        &self,
        tp: CoapOption,
    ) -> Option<Result<T, IncompatibleOptionValueFormat>> {
        self.get_first_option(tp).map(|value| T::try_from(value.clone()))
    }

    /// Adds an option value.
    pub fn add_option(&mut self, tp: CoapOption, value: Vec<u8>) {
        let num = tp.into();
        if let Some(list) = self.options.get_mut(&num) {
            list.push_back(value);
            return;
        }

        let mut list = LinkedList::new();
        list.push_back(value);
        let _ = self.options.insert(num, list);
    }

    /// Adds an option value using a structured option value format.
    pub fn add_option_as<T: OptionValueType>(&mut self, tp: CoapOption, value: T) {
        self.add_option(tp, value.into());
    }

    /// Removes an option.
    pub fn clear_option(&mut self, tp: CoapOption) {
        if let Some(list) = self.options.get_mut(&tp.into()) {
            list.clear()
        }
    }

    /// Removes all options.
    pub fn clear_all_options(&mut self) {
        self.options.clear()
    }

    pub fn set_content_format(&mut self, cf: ContentFormat) {
        let content_format = usize::from(cf) as u16;
        self.add_option_as(CoapOption::ContentFormat, OptionValueU16(content_format));
    }

    /// Returns the content-format.
    pub fn get_content_format(&self) -> Option<ContentFormat> {
        self.get_first_option_as::<OptionValueU16>(CoapOption::ContentFormat)
            .and_then(|option| option.ok())
            .map(|value| usize::from(value.0))
            .and_then(|value| ContentFormat::try_from(value).ok())
    }

    /// Sets the value of the observe option.
    pub fn set_observe_value(&mut self, value: u32) {
        self.clear_option(CoapOption::Observe);
        self.add_option_as(CoapOption::Observe, OptionValueU32(value));
    }

    /// Returns the value of the observe option.
    pub fn get_observe_value(&self) -> Option<Result<u32, IncompatibleOptionValueFormat>> {
        self.get_first_option_as::<OptionValueU32>(CoapOption::Observe)
            .map(|option| option.map(|value| value.0))
    }

    /// Decodes a byte slice and constructs the equivalent packet.
    pub fn from_bytes(buf: Bytes) -> Result<Packet, MessageError> {
        let header_result = HeaderRaw::try_from(&buf[..]);
        match header_result {
            Ok(raw_header) => {
                let header = Header::from_raw(&raw_header);
                let token_length = header.get_token_length();
                //RFC8323: options_start = 1 + extended_len + 1 (code) + token_len
                let options_start: usize = 2 + header.get_extended_len() + header.tkl as usize;
                //RFC8323: token_start = 1 + extended_len + 1 (code)
                let token_start: usize = 2 + raw_header.get_extended_len_size();

                if token_length > 8 {
                    return Err(MessageError::InvalidTokenLength);
                }

                if options_start > buf.len() {
                    return Err(MessageError::InvalidTokenLength);
                }

                let token = buf.slice(token_start..options_start);

                let mut idx = options_start;
                let mut options_number = 0u16;
                let mut options: BTreeMap<u16, LinkedList<Vec<u8>>> = BTreeMap::new();
                let _is_signaling = header.is_signaling();

                while idx < buf.len() {
                    let byte = *buf.get(idx).ok_or(MessageError::InvalidOptionDelta)?;

                    if byte == 255 || idx > buf.len() {
                        break;
                    }

                    let mut delta = (byte >> 4) as u16;
                    let mut length = (byte & 0xF) as usize;

                    idx += 1;

                    // Check for special delta characters
                    match delta {
                        13 => {
                            if idx >= buf.len() {
                                return Err(MessageError::InvalidOptionLength);
                            }
                            delta =
                                *buf.get(idx).ok_or(MessageError::InvalidOptionLength)? as u16 + 13;
                            idx += 1;
                        }
                        14 => {
                            if idx + 1 >= buf.len() {
                                return Err(MessageError::InvalidOptionLength);
                            }

                            delta = u16::from_be(u8_to_unsigned_be!(buf, idx, idx + 1, u16))
                                .checked_add(269)
                                .ok_or(MessageError::InvalidOptionDelta)?;
                            idx += 2;
                        }
                        15 => {
                            return Err(MessageError::InvalidOptionDelta);
                        }
                        _ => {}
                    };

                    // Check for special length characters
                    match length {
                        13 => {
                            if idx >= buf.len() {
                                return Err(MessageError::InvalidOptionLength);
                            }

                            length = *buf.get(idx).ok_or(MessageError::InvalidOptionLength)?
                                as usize
                                + 13;
                            idx += 1;
                        }
                        14 => {
                            if idx + 1 >= buf.len() {
                                return Err(MessageError::InvalidOptionLength);
                            }

                            length = (u16::from_be(u8_to_unsigned_be!(buf, idx, idx + 1, u16))
                                .checked_add(269)
                                .ok_or(MessageError::InvalidOptionLength)?)
                            .into();
                            idx += 2;
                        }
                        15 => {
                            return Err(MessageError::InvalidOptionLength);
                        }
                        _ => {}
                    };

                    options_number = options_number
                        .checked_add(delta)
                        .ok_or(MessageError::InvalidOptionDelta)?;

                    let end = idx + length;
                    if end > buf.len() {
                        return Err(MessageError::InvalidOptionLength);
                    }
                    let options_value =
                        buf.get(idx..end).ok_or(MessageError::InvalidOptionLength)?.to_vec();

                    options.entry(options_number).or_default().push_back(options_value);

                    idx += length;
                }

                let payload = if buf.get(idx) == Some(&0xFF) {
                    buf.slice((idx + 1)..)
                } else if idx < buf.len() {
                    // No marker, but data remains? This is technically invalid for non-empty messages with payload,
                    // but we'll read it as payload for robustness if idx < buf.len() and it wasn't a marker.
                    buf.slice(idx..)
                } else {
                    Bytes::new()
                };

                Ok(Packet { header, token, options, payload })
            }
            Err(_) => Err(MessageError::InvalidHeader),
        }
    }

    /// Returns a vector of bytes representing the Packet.
    pub fn to_bytes(&self) -> Result<Bytes, MessageError> {
        self.to_bytes_internal(None)
    }

    /// Returns a vector of bytes representing the Packet, using a custom
    /// `limit` instead of [`Packet::MAX_SIZE`] for the message size check.
    pub fn to_bytes_with_limit(&self, limit: usize) -> Result<Bytes, MessageError> {
        self.to_bytes_internal(Some(limit))
    }

    /// Returns a vector of bytes representing the Packet, skipping the message
    /// size check against [`Packet::MAX_SIZE`].
    pub fn to_bytes_unlimited(&self) -> Result<Bytes, MessageError> {
        self.to_bytes_internal(None)
    }

    fn to_bytes_internal(&self, limit: Option<usize>) -> Result<Bytes, MessageError> {
        let mut options_delta_length = 0;
        let mut options_bytes: Vec<u8> = Vec::new();
        let _is_signaling = self.header.is_signaling();

        for (number, value_list) in self.options.iter() {
            for value in value_list.iter() {
                let mut header: Vec<u8> = Vec::with_capacity(1 + 2 + 2);
                let delta = number - options_delta_length;

                let mut byte: u8 = 0;
                if delta <= 12 {
                    byte |= (delta << 4) as u8;
                } else if delta < 269 {
                    byte |= 13 << 4;
                } else {
                    byte |= 14 << 4;
                }
                if value.len() <= 12 {
                    byte |= value.len() as u8;
                } else if value.len() < 269 {
                    byte |= 13;
                } else {
                    byte |= 14;
                }
                header.push(byte);

                if delta > 12 && delta < 269 {
                    header.push((delta - 13) as u8);
                } else if delta >= 269 {
                    let fix = delta - 269;
                    header.push((fix >> 8) as u8);
                    header.push((fix & 0xFF) as u8);
                }

                if value.len() > 12 && value.len() < 269 {
                    header.push((value.len() - 13) as u8);
                } else if value.len() >= 269 {
                    let fix = (value.len() - 269) as u16;
                    header.push((fix >> 8) as u8);
                    header.push((fix & 0xFF) as u8);
                }

                options_delta_length += delta;

                options_bytes.extend_from_slice(&header);
                options_bytes.extend_from_slice(value);
            }
        }

        // RFC8323: the frame length field counts from Options.
        let mut frame_length: usize = options_bytes.len() + self.payload.len();
        if !self.payload.is_empty() {
            frame_length += 1; //the 0xFF payload marker before payload.
        }

        let extended_len: usize = match frame_length {
            0..=12 => 0,
            13..269 => 1,
            269..65805 => 2,
            _ => 4,
        };

        // The required buffer length = len_tkl (1 byte) + extended len field (0 - 4 bytes) + code (1 byte) + token length + frame_length
        let buf_length = 2 + extended_len + self.token.len() + frame_length;

        if let Some(lim) = limit {
            if buf_length > lim {
                return Err(MessageError::InvalidPacketLength);
            }
        }

        let mut buf: Vec<u8> = Vec::with_capacity(buf_length);
        let header_result = self.header.to_raw(frame_length).serialize_into(&mut buf);

        match header_result {
            Ok(_) => {
                buf.extend_from_slice(&self.token);
                buf.extend_from_slice(&options_bytes);

                if self.header.code != MessageClass::Empty && !self.payload.is_empty() {
                    buf.push(0xFF);
                    buf.extend_from_slice(&self.payload);
                }
                Ok(Bytes::from(buf))
            }
            Err(_) => Err(MessageError::InvalidHeader),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod test {
    use super::*;
    use crate::rfc8323::header;

    #[test]
    fn test_decode_packet_with_options() {
        let buf = [
            0xD4, 0x03, 0x01, 0x99, 0x88, 0x77, 0x66, 0xB2, 0x48, 0x69, 0x04, 0x54, 0x65, 0x73,
            0x74, 0x43, 0x61, 0x3D, 0x31, 0xFF, 0x01, 0x02, 0x03,
        ];

        let packet = Packet::from_bytes(Bytes::copy_from_slice(&buf));
        assert!(packet.is_ok());
        let packet = packet.unwrap();
        assert_eq!(packet.header.get_len(), 16);
        assert_eq!(packet.header.get_token_length(), 4);
        assert_eq!(packet.header.code, header::MessageClass::Request(header::RequestType::Get));
        assert_eq!(*packet.get_token(), vec![0x99, 0x88, 0x77, 0x66]);
        assert_eq!(packet.options.len(), 2);
        assert_eq!(&packet.payload[..], &[0x01, 0x02, 0x03]);

        let uri_path = packet.get_option(CoapOption::UriPath);
        assert!(uri_path.is_some());
        let uri_path = uri_path.unwrap();
        let mut expected_uri_path = LinkedList::new();
        expected_uri_path.push_back("Hi".as_bytes().to_vec());
        expected_uri_path.push_back("Test".as_bytes().to_vec());
        assert_eq!(*uri_path, expected_uri_path);

        let uri_query = packet.get_option(CoapOption::UriQuery);
        assert!(uri_query.is_some());
        let uri_query = uri_query.unwrap();
        let mut expected_uri_query = LinkedList::new();
        expected_uri_query.push_back("a=1".as_bytes().to_vec());
        assert_eq!(*uri_query, expected_uri_query);
    }
}
