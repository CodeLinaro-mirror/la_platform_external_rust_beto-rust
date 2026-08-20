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

use base64::Engine;
use unified_protocol_common::{PublicKeyIdentities, Sshf32FilterWrapper};

/// Extension trait attaching TLS handshake serialization and parsing methods to the shared
/// `PublicKeyIdentities` struct.
pub(crate) trait PublicKeyIdentitiesExt {
    fn encode_as_ca_names(&self) -> Vec<Vec<u8>>;
    fn parse_from_wire(ext_payload: &[u8]) -> Option<PublicKeyIdentities>;
    fn parse_from_dn_list(dn_list: &[&[u8]]) -> Option<PublicKeyIdentities>;
}

impl PublicKeyIdentitiesExt for PublicKeyIdentities {
    /// Serializes the identity structure into a list of DER-encoded Distinguished Names (DNs).
    ///
    /// This follows Section 4.3.1.1 by encoding `PublicKeyIdentities` into the
    /// `certificate_authorities` extension format:
    /// 1. **First entry**: The 4-byte random `salt`.
    /// 2. **Second entry**: The 8-byte salted HKDF-SHA256 hash of `chosen_peer_identity` (or an
    ///    empty entry if no peer was chosen).
    /// 3. **Subsequent entries**: The `SSHF32` filter of `offered_identities`, combined and
    ///    segmented into multiple DN entries of up to 48 bytes each (avoiding the 64-character
    ///    Common Name limit when base64url-encoded).
    ///
    /// Each binary value is encoded using `base64url` and wrapped in a single CN attribute
    /// (`cn=<base64url_value>`).
    fn encode_as_ca_names(&self) -> Vec<Vec<u8>> {
        let mut ca_names = Vec::new();
        // First entry: salt
        ca_names.push(encode_common_name_dn(&self.salt));
        // Second entry: chosen peer
        if let Some(peer) = &self.chosen_peer_identity_hash {
            ca_names.push(encode_common_name_dn(peer));
        } else {
            ca_names.push(encode_common_name_dn(&[]));
        }
        // Subsequent entries: offered identities combined and chunked.
        let filter_bytes = self.offered_identities.to_bytes();
        for chunk in filter_bytes.chunks(48) {
            ca_names.push(encode_common_name_dn(chunk));
        }
        ca_names
    }

    /// Deserializes a raw wire CA extension payload into a structured `PublicKeyIdentities` domain
    /// object.
    ///
    /// This parses the raw `certificate_authorities` extension payload (containing the 2-byte total
    /// length prefix and individual length-prefixed DNs) and reconstructs the logical structure
    /// defined in Section 4.3.1.1:
    /// 1. **First entry**: Extracted as the 4-byte random `salt`.
    /// 2. **Second entry**: Parsed as the salted `chosen_peer_identity` hash if 8 bytes, or `None`
    ///    if empty.
    /// 3. **Subsequent entries**: Combined (concatenated) and parsed into 4-byte hashes representing
    ///    the `SSHF32` filter of `offered_identities`.
    ///
    /// Values are extracted from the `cn=` DN attributes and decoded using `base64url` (per spec).
    fn parse_from_wire(ext_payload: &[u8]) -> Option<Self> {
        if ext_payload.len() < 2 {
            return None;
        }
        let total_len = u16::from_be_bytes([ext_payload[0], ext_payload[1]]) as usize;
        if ext_payload.len() - 2 < total_len {
            return None;
        }
        let mut cursor = 2;
        let end = cursor + total_len;

        let mut dn_list = Vec::new();
        while cursor < end {
            if end - cursor < 2 {
                return None;
            }
            let dn_len =
                u16::from_be_bytes([ext_payload[cursor], ext_payload[cursor + 1]]) as usize;
            cursor += 2;
            if end - cursor < dn_len {
                return None;
            }
            let dn_bytes = &ext_payload[cursor..cursor + dn_len];
            cursor += dn_len;
            dn_list.push(dn_bytes);
        }

        Self::parse_from_dn_list(&dn_list)
    }

    /// Deserializes a list of individual DN buffers into a structured `PublicKeyIdentities` domain
    /// object.
    ///
    /// Unlike `parse_from_wire`, this accepts a pre-segmented slice of individual DN bytes (as
    /// returned by BoringSSL's client-side CA extraction). It reconstructs the logical structure
    /// defined in Section 4.3.1.1:
    /// 1. **First entry**: Extracted as the 4-byte random `salt`.
    /// 2. **Second entry**: Parsed as the salted `chosen_peer_identity` hash if 8 bytes, or `None`
    ///    if empty.
    /// 3. **Subsequent entries**: Combined (concatenated) and parsed into 4-byte hashes representing
    ///    the `SSHF32` filter of `offered_identities`.
    ///
    /// Values are extracted from the `cn=` DN attributes and decoded using `base64url` (per spec).
    fn parse_from_dn_list(dn_list: &[&[u8]]) -> Option<Self> {
        let mut entries = Vec::new();
        for dn_bytes in dn_list {
            let val = extract_cn_value_from_dn(dn_bytes)?;
            let decoded = base64::prelude::BASE64_URL_SAFE_NO_PAD.decode(&val).ok()?;
            entries.push(decoded);
        }
        if entries.is_empty() {
            return None;
        }
        let salt_entry = &entries[0];
        if salt_entry.len() != 4 {
            return None;
        }
        let mut salt = [0u8; 4];
        salt.copy_from_slice(salt_entry);

        let mut chosen_peer = None;
        let mut offered = Sshf32FilterWrapper { hashes: Vec::new() };

        if entries.len() > 1 {
            let peer_entry = &entries[1];
            if peer_entry.len() == 8 {
                let mut peer_hash = [0u8; 8];
                peer_hash.copy_from_slice(peer_entry);
                chosen_peer = Some(peer_hash);
            } else if peer_entry.len() != 0 {
                return None;
            }

            let mut filter_bytes = Vec::new();
            for entry in entries.iter().skip(2) {
                filter_bytes.extend_from_slice(entry);
            }
            offered = Sshf32FilterWrapper::from_bytes(&filter_bytes).ok()?;
        }

        Some(Self { salt, chosen_peer_identity_hash: chosen_peer, offered_identities: offered })
    }
}

/// Serializes an arbitrary binary byte string into an `X.509` DER-encoded Common Name (CN)
/// Distinguished Name.
///
/// Wraps raw cryptographic identity hashes (`salt`, `chosen_peer`, `offered`) inside standard ASN.1
/// structures accepted by BoringSSL's internal `certificate_authorities` extension APIs.
// TODO: Replace this hand-rolled DER encoder with `der` and `x509_cert` crates
// to avoid manual byte manipulation.
fn encode_common_name_dn(value: &[u8]) -> Vec<u8> {
    let base64_val = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(value);
    let val_bytes = base64_val.as_bytes();

    let oid_cn = &[0x06, 0x03, 0x55, 0x04, 0x03]; // OID 2.5.4.3
    let mut atav_payload = Vec::new();
    atav_payload.extend_from_slice(oid_cn);
    atav_payload.push(0x0c); // UTF8String
    push_der_length(&mut atav_payload, val_bytes.len());
    atav_payload.extend_from_slice(val_bytes);

    let mut atav = vec![0x30]; // SEQUENCE
    push_der_length(&mut atav, atav_payload.len());
    atav.extend(atav_payload);

    let mut rdn = vec![0x31]; // SET
    push_der_length(&mut rdn, atav.len());
    rdn.extend(atav);

    let mut dn = vec![0x30]; // SEQUENCE
    push_der_length(&mut dn, rdn.len());
    dn.extend(rdn);

    dn
}

/// Extracts the raw base64-encoded string payload from an ASN.1 DER Distinguished Name Common Name
/// attribute.
///
/// Decodes incoming wire CA extension frames intercepted during early server callbacks back into
/// raw identity hashes suitable for cryptographic matching.
// TODO: Replace this hand-rolled DER decoder with `der` and `x509_cert` crates
// to avoid manual byte manipulation.
fn extract_cn_value_from_dn(dn_bytes: &[u8]) -> Option<String> {
    let (seq_payload, remaining) = parse_tlv(dn_bytes, 0x30)?; // Outer SEQUENCE
    if !remaining.is_empty() {
        return None;
    }
    let (set_payload, remaining_seq) = parse_tlv(seq_payload, 0x31)?; // SET
    if !remaining_seq.is_empty() {
        return None;
    }
    let (attr_seq_payload, remaining_set) = parse_tlv(set_payload, 0x30)?; // Inner SEQUENCE
    if !remaining_set.is_empty() {
        return None;
    }

    let (oid, value_tlv) = parse_tlv(attr_seq_payload, 0x06)?;
    if oid != [0x55, 0x04, 0x03] {
        return None;
    }
    // Value can be UTF8String (0x0c) or PrintableString (0x13)
    let (val_bytes, remaining_val) =
        parse_tlv(value_tlv, 0x0c).or_else(|| parse_tlv(value_tlv, 0x13))?;
    if !remaining_val.is_empty() {
        return None;
    }

    String::from_utf8(val_bytes.to_vec()).ok()
}

/// Encodes an ASN.1 DER length field (X.690 §8.1.3) supporting both short form (<128)
/// and long form (>=128) length encodings.
fn push_der_length(buf: &mut Vec<u8>, len: usize) {
    debug_assert!(len <= u32::MAX as usize, "Length exceeds u32::MAX");
    if len < 128 {
        buf.push(len as u8);
    } else if len <= 0xFF {
        buf.push(0x81); // 1 length octet follows
        buf.push(len as u8);
    } else if len <= 0xFFFF {
        buf.push(0x82); // 2 length octets follow
        buf.push((len >> 8) as u8);
        buf.push((len & 0xFF) as u8);
    } else {
        let len_bytes = (len as u32).to_be_bytes();
        let first_nonzero = len_bytes.iter().position(|&b| b != 0).unwrap_or(3);
        let num_octets = 4 - first_nonzero;
        buf.push(0x80 | (num_octets as u8));
        buf.extend_from_slice(&len_bytes[first_nonzero..]);
    }
}

/// Parses an ASN.1 DER length field (X.690 §8.1.3).
/// Returns (length, number_of_length_bytes_consumed).
///
/// Enforces strict DER compliance by rejecting non-minimal length encodings.
fn parse_der_length(slice: &[u8]) -> Option<(usize, usize)> {
    if slice.is_empty() {
        return None;
    }
    let first_byte = slice[0];
    if first_byte < 0x80 {
        Some((first_byte as usize, 1))
    } else {
        let num_octets = (first_byte & 0x7F) as usize;
        if num_octets == 0 || num_octets > 4 || slice.len() < 1 + num_octets {
            return None;
        }
        // Enforce DER minimality: leading zero in long form length is invalid.
        if slice[1] == 0 {
            return None;
        }
        let mut len: usize = 0;
        for &b in &slice[1..1 + num_octets] {
            len = (len << 8) | (b as usize);
        }
        // Enforce DER minimality: long form must not be used for lengths < 128.
        if len < 128 {
            return None;
        }
        Some((len, 1 + num_octets))
    }
}

/// Parses a single Tag-Length-Value block.
/// Returns (payload, remaining_slice).
fn parse_tlv(slice: &[u8], expected_tag: u8) -> Option<(&[u8], &[u8])> {
    if slice.is_empty() || slice[0] != expected_tag {
        return None;
    }
    let (len, len_bytes) = parse_der_length(&slice[1..])?;
    if slice.len() < 1 + len_bytes + len {
        return None;
    }
    Some((&slice[1 + len_bytes..1 + len_bytes + len], &slice[1 + len_bytes + len..]))
}

struct PskIdentity<'a> {
    identity: &'a [u8],
    _obfuscated_ticket_age: u32,
}

impl<'a> PskIdentity<'a> {
    fn parse(data: &mut &'a [u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }
        let id_len = u16::from_be_bytes([data[0], data[1]]) as usize;
        if data.len() < 2 + id_len + 4 {
            return None;
        }
        let identity = &data[2..2 + id_len];
        let obfuscated_ticket_age = u32::from_be_bytes([
            data[2 + id_len],
            data[2 + id_len + 1],
            data[2 + id_len + 2],
            data[2 + id_len + 3],
        ]);
        *data = &data[2 + id_len + 4..];
        Some(Self { identity, _obfuscated_ticket_age: obfuscated_ticket_age })
    }
}

/// Represents an RFC 9258 `ImportedIdentity` structure used to envelope external PSK
/// identities in TLS 1.3.
struct ImportedIdentity<'a> {
    external_identity: &'a [u8],
    _context: &'a [u8],
    _target_protocol: u16,
    _target_kdf: u16,
}

impl<'a> ImportedIdentity<'a> {
    /// Parses the `ImportedIdentity` from the raw identity bytes.
    ///
    /// The wire format is defined in RFC 9258 Section 3:
    /// ```text
    /// struct {
    ///     opaque external_identity<1..2^16-1>;
    ///     opaque context<0..2^16-1>;
    ///     ProtocolVersion target_protocol;
    ///     HashAlgorithm target_kdf;
    /// } ImportedIdentity;
    /// ```
    fn parse(mut data: &'a [u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }
        let ext_id_len = u16::from_be_bytes([data[0], data[1]]) as usize;
        if data.len() < 2 + ext_id_len + 2 {
            return None;
        }
        let external_identity = &data[2..2 + ext_id_len];
        data = &data[2 + ext_id_len..];

        let context_len = u16::from_be_bytes([data[0], data[1]]) as usize;
        if data.len() < 2 + context_len + 4 {
            return None;
        }
        let _context = &data[2..2 + context_len];
        data = &data[2 + context_len..];

        let target_protocol = u16::from_be_bytes([data[0], data[1]]);
        let target_kdf = u16::from_be_bytes([data[2], data[3]]);

        Some(Self {
            external_identity,
            _context,
            _target_protocol: target_protocol,
            _target_kdf: target_kdf,
        })
    }
}

/// Represents the `OfferedPsks` structure from RFC 8446 Section 4.2.11.
pub(crate) struct OfferedPsks<'a> {
    identities: Vec<PskIdentity<'a>>,
}

impl<'a> OfferedPsks<'a> {
    /// Parses `OfferedPsks` from the raw `pre_shared_key` extension payload.
    pub(crate) fn parse(mut data: &'a [u8]) -> Option<Self> {
        if data.len() < 2 {
            return None;
        }
        let ids_len = u16::from_be_bytes([data[0], data[1]]) as usize;
        if data.len() < 2 + ids_len + 2 {
            return None;
        }

        let mut ids_data = &data[2..2 + ids_len];
        data = &data[2 + ids_len..];

        let mut identities = Vec::new();
        while !ids_data.is_empty() {
            identities.push(PskIdentity::parse(&mut ids_data)?);
        }

        let binders_len = u16::from_be_bytes([data[0], data[1]]) as usize;
        if data.len() != 2 + binders_len {
            return None;
        }

        Some(Self { identities })
    }

    /// Extracts and validates RFC 9258 external PSK labels from the offered identities.
    /// Silently ignores standard session tickets or malformed envelopes.
    pub(crate) fn extract_external_psk_labels(&self) -> Vec<unified_protocol_common::PskIdentity> {
        let mut labels = Vec::new();
        for psk_identity in &self.identities {
            if let Some(imported) = ImportedIdentity::parse(psk_identity.identity) {
                if imported.external_identity.len() == 8 {
                    let mut label = [0u8; 8];
                    label.copy_from_slice(imported.external_identity);
                    labels.push(unified_protocol_common::PskIdentity(label));
                }
            }
        }
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_mock_ca_extension(cn_val: &[u8]) -> Vec<u8> {
        let mut atav = vec![0x30, (5 + 2 + cn_val.len()) as u8];
        atav.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x03]); // OID
        atav.push(0x0c); // UTF8String
        atav.push(cn_val.len() as u8);
        atav.extend_from_slice(cn_val);

        let mut rdn = vec![0x31, atav.len() as u8];
        rdn.extend(atav);
        let mut dn = vec![0x30, rdn.len() as u8];
        dn.extend(rdn);

        let mut entry = vec![0, 0];
        entry.extend(dn);
        let dn_len = (entry.len() - 2) as u16;
        entry[0..2].copy_from_slice(&dn_len.to_be_bytes());

        let mut out = vec![0, 0];
        out.extend(entry);
        let total_len = (out.len() - 2) as u16;
        out[0..2].copy_from_slice(&total_len.to_be_bytes());
        out
    }

    #[test]
    fn test_verify_strict_base64url_decoding() {
        let salt = [0xff, 0xff, 0xff, 0xff];

        let std_wire = build_mock_ca_extension(b"/////w==");
        let url_wire = build_mock_ca_extension(b"_____w");

        // Standard base64 MUST fail as it is not defined in up_spec
        assert!(PublicKeyIdentities::parse_from_wire(&std_wire).is_none());

        // Base64URL MUST succeed
        let parsed_url =
            PublicKeyIdentities::parse_from_wire(&url_wire).expect("Failed to parse base64url");
        assert_eq!(parsed_url.salt, salt);
    }

    #[test]
    fn test_verify_base64url_outgoing_encoding() {
        let pki = PublicKeyIdentities {
            salt: [0xff, 0xff, 0xff, 0xff],
            chosen_peer_identity_hash: Some([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            offered_identities: Sshf32FilterWrapper { hashes: vec![0xffffffff] },
        };

        let ca_names = pki.encode_as_ca_names();
        assert_eq!(ca_names.len(), 3);

        let assert_url_safe_no_pad = |dn_bytes: &[u8]| {
            let oid_cn = [0x06, 0x03, 0x55, 0x04, 0x03];
            let pos = dn_bytes.windows(5).position(|w| w == oid_cn).unwrap();
            let len = dn_bytes[pos + 6] as usize;
            let b64_str = std::str::from_utf8(&dn_bytes[pos + 7..pos + 7 + len]).unwrap();

            assert!(!b64_str.contains('+'), "DN contains illegal character '+'");
            assert!(!b64_str.contains('/'), "DN contains illegal character '/'");
            assert!(!b64_str.contains('='), "DN contains padding character '='");
            assert!(
                b64_str.contains('_') || b64_str.contains('-'),
                "DN does not contain expected URL-safe characters"
            );
        };

        for name in &ca_names {
            assert_url_safe_no_pad(name);
        }
    }

    #[test]
    fn test_verify_base64url_outgoing_encoding_multi_hash() {
        // 13 hashes * 4 bytes = 52 bytes -> chunked to 48 bytes (12 hashes) and 4 bytes (1 hash)
        let hashes = vec![
            0x01020304, 0x05060708, 0x090a0b0c, 0x0d0e0f10, 0x11121314, 0x15161718, 0x191a1b1c,
            0x1d1e1f20, 0x21222324, 0x25262728, 0x292a2b2c, 0x2d2e2f30, 0x31323334,
        ];
        let pki = PublicKeyIdentities {
            salt: [0xff, 0xff, 0xff, 0xff],
            chosen_peer_identity_hash: Some([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            offered_identities: Sshf32FilterWrapper { hashes: hashes.clone() },
        };

        let ca_names = pki.encode_as_ca_names();
        // Expect 4 entries: 1 salt, 1 chosen, 2 chunked offered filters (48B and 4B)
        assert_eq!(ca_names.len(), 4);

        let slices: Vec<&[u8]> = ca_names.iter().map(|v| v.as_slice()).collect();
        let parsed = PublicKeyIdentities::parse_from_dn_list(&slices).expect("Failed to parse CAs");
        assert_eq!(parsed.salt, pki.salt);
        assert_eq!(parsed.chosen_peer_identity_hash, pki.chosen_peer_identity_hash);
        assert_eq!(parsed.offered_identities.hashes, hashes);
    }

    #[test]
    fn test_parser_robustness_malformed_inputs() {
        // 1. Malformed Salt: salt must be exactly 4 bytes
        // "AAA" decodes to 2 bytes, which is too short for a 4-byte salt.
        let malformed_salt = build_mock_ca_extension(b"AAA");
        assert!(PublicKeyIdentities::parse_from_wire(&malformed_salt).is_none());

        // 2. Truncated Envelope: Envelope length claims more bytes than actually present.
        let mut truncated = build_mock_ca_extension(b"_____w"); // Valid 4-byte salt envelope
        if truncated.len() >= 2 {
            truncated[0] = 0xff;
            truncated[1] = 0xff;
        }
        assert!(PublicKeyIdentities::parse_from_wire(&truncated).is_none());

        // 3. Invalid Filter Chunking: Concatenated offered identities must be a multiple of 4
        // bytes.
        let salt_dn = encode_common_name_dn(&[0, 0, 0, 0]);
        let peer_dn = encode_common_name_dn(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let bad_filter_dn = encode_common_name_dn(&[9, 10, 11]); // 3 bytes, invalid chunking
        let dn_list = vec![salt_dn.as_slice(), peer_dn.as_slice(), bad_filter_dn.as_slice()];
        assert!(PublicKeyIdentities::parse_from_dn_list(&dn_list).is_none());

        // 4. Empty DN List
        assert!(PublicKeyIdentities::parse_from_dn_list(&[]).is_none());

        // 5. Trailing garbage in DN
        let mut bad_dn = encode_common_name_dn(&[1, 2, 3, 4]);
        bad_dn.push(0x00);
        assert!(extract_cn_value_from_dn(&bad_dn).is_none());

        // 6. Invalid Peer Entry Length: peer entry must be 8 bytes or 0 bytes.
        let salt_dn = encode_common_name_dn(&[0, 0, 0, 0]);
        let bad_peer_dn = encode_common_name_dn(&[1, 2, 3, 4]); // 4 bytes, invalid
        let dn_list = vec![salt_dn.as_slice(), bad_peer_dn.as_slice()];
        assert!(PublicKeyIdentities::parse_from_dn_list(&dn_list).is_none());
    }

    #[test]
    fn test_der_length_helpers() {
        let mut buf = Vec::new();

        // Short form (< 128)
        push_der_length(&mut buf, 127);
        assert_eq!(buf, vec![127]);
        assert_eq!(parse_der_length(&buf), Some((127, 1)));

        // Long form 1 octet (128 - 255)
        buf.clear();
        push_der_length(&mut buf, 128);
        assert_eq!(buf, vec![0x81, 128]);
        assert_eq!(parse_der_length(&buf), Some((128, 2)));

        buf.clear();
        push_der_length(&mut buf, 255);
        assert_eq!(buf, vec![0x81, 255]);
        assert_eq!(parse_der_length(&buf), Some((255, 2)));

        // Long form 2 octets (256 - 65535)
        buf.clear();
        push_der_length(&mut buf, 256);
        assert_eq!(buf, vec![0x82, 1, 0]);
        assert_eq!(parse_der_length(&buf), Some((256, 3)));

        buf.clear();
        push_der_length(&mut buf, 65535);
        assert_eq!(buf, vec![0x82, 255, 255]);
        assert_eq!(parse_der_length(&buf), Some((65535, 3)));

        // Long form 3 octets
        buf.clear();
        push_der_length(&mut buf, 65536);
        assert_eq!(buf, vec![0x83, 1, 0, 0]);
        assert_eq!(parse_der_length(&buf), Some((65536, 4)));

        // Strictness checks (DER minimality)
        // 1. Long form used for length < 128 (127 encoded as 0x81 0x7F)
        assert_eq!(parse_der_length(&[0x81, 0x7F]), None);
        // 2. Leading zero in long form (128 encoded as 0x82 0x00 0x80)
        assert_eq!(parse_der_length(&[0x82, 0x00, 0x80]), None);
    }

    #[test]
    fn test_parse_tlv() {
        let data = vec![0x30, 0x05, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06];
        // Valid tag
        let (payload, remaining) = parse_tlv(&data, 0x30).unwrap();
        assert_eq!(payload, &[0x01, 0x02, 0x03, 0x04, 0x05]);
        assert_eq!(remaining, &[0x06]);

        // Invalid tag
        assert!(parse_tlv(&data, 0x31).is_none());

        // Truncated payload
        let truncated = vec![0x30, 0x05, 0x01, 0x02];
        assert!(parse_tlv(&truncated, 0x30).is_none());
    }

    #[test]
    fn test_extract_cn_value_from_dn_long_form() {
        // Construct a DN with a long value (e.g. 130 bytes) to force long-form length
        let long_val = vec![b'a'; 130];
        let dn = encode_common_name_dn(&long_val);

        // The encoded DN should have long-form lengths internally.
        // Let's verify we can parse it back.
        let extracted = extract_cn_value_from_dn(&dn).expect("Failed to extract long CN");
        let decoded = base64::prelude::BASE64_URL_SAFE_NO_PAD.decode(extracted).unwrap();
        assert_eq!(decoded, long_val);
    }

    #[test]
    fn test_parse_psk_payload_valid() {
        let payload = vec![
            0x00, 0x16, // ids_len = 22
            0x00, 0x10, // id_len = 16
            0x00, 0x08, // ext_id_len = 8
            1, 2, 3, 4, 5, 6, 7, 8, // ext_id
            0x00, 0x00, // context_len = 0
            0x03, 0x04, // protocol = TLS 1.3 (0x0304)
            0x00, 0x01, // kdf = HKDF-SHA256 (0x0001)
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
            0x00, 0x00, // binders_len = 0
        ];
        let offered = OfferedPsks::parse(&payload).expect("Failed to parse valid PSK payload");
        let labels = offered.extract_external_psk_labels();
        assert_eq!(labels, vec![unified_protocol_common::PskIdentity([1, 2, 3, 4, 5, 6, 7, 8])]);
    }

    #[test]
    fn test_parse_psk_payload_multiple() {
        let payload = vec![
            0x00, 0x2c, // ids_len = 44
            // First identity
            0x00, 0x10, // id_len = 16
            0x00, 0x08, // ext_id_len = 8
            1, 2, 3, 4, 5, 6, 7, 8, // ext_id
            0x00, 0x00, // context_len = 0
            0x03, 0x04, // protocol = TLS 1.3 (0x0304)
            0x00, 0x01, // kdf = HKDF-SHA256 (0x0001)
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
            // Second identity
            0x00, 0x10, // id_len = 16
            0x00, 0x08, // ext_id_len = 8
            9, 10, 11, 12, 13, 14, 15, 16, // ext_id
            0x00, 0x00, // context_len = 0
            0x03, 0x04, // protocol = TLS 1.3 (0x0304)
            0x00, 0x01, // kdf = HKDF-SHA256 (0x0001)
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
            0x00, 0x00, // binders_len = 0
        ];
        let offered = OfferedPsks::parse(&payload).expect("Failed to parse multiple PSKs");
        let labels = offered.extract_external_psk_labels();
        assert_eq!(
            labels,
            vec![
                unified_protocol_common::PskIdentity([1, 2, 3, 4, 5, 6, 7, 8]),
                unified_protocol_common::PskIdentity([9, 10, 11, 12, 13, 14, 15, 16])
            ]
        );
    }

    #[test]
    fn test_parse_psk_payload_truncated() {
        // Truncated ids_len
        assert!(OfferedPsks::parse(&[0x00]).is_none());

        // Truncated identities block
        assert!(OfferedPsks::parse(&[0x00, 0x10, 0x00, 0x0a]).is_none());

        // Truncated identity inside block
        let payload = vec![
            0x00, 0x10, // ids_len = 16
            0x00, 0x0a, // id_len = 10
            0x00, 0x08, // ext_id_len = 8
            1, 2, 3, // only 3 bytes of ext_id
        ];
        assert!(OfferedPsks::parse(&payload).is_none());

        // Missing binders section completely
        let payload_missing_binders = vec![
            0x00, 0x16, // ids_len = 22
            0x00, 0x10, // id_len = 16
            0x00, 0x08, // ext_id_len = 8
            1, 2, 3, 4, 5, 6, 7, 8, // ext_id
            0x00, 0x00, // context_len = 0
            0x03, 0x04, // protocol = TLS 1.3 (0x0304)
            0x00, 0x01, // kdf = HKDF-SHA256 (0x0001)
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
        ];
        assert!(OfferedPsks::parse(&payload_missing_binders).is_none());
    }

    #[test]
    fn test_parse_psk_payload_malformed_imported_identity() {
        // ext_id_len claims 8 bytes, but id_len only has 6 bytes of identity data
        let payload = vec![
            0x00, 0x0c, // ids_len = 12
            0x00, 0x06, // id_len = 6
            0x00, 0x08, // ext_id_len = 8 (invalid, exceeds id_len - 2)
            1, 2, 3, 4, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00, // binders_len = 0
        ];
        // The ImportedIdentity parse will fail, but PskIdentity parse succeeds.
        // So it should silently skip it and return empty labels list.
        let offered = OfferedPsks::parse(&payload)
            .expect("Should not fail whole parse on malformed ImportedIdentity");
        let labels = offered.extract_external_psk_labels();
        assert!(labels.is_empty());
    }

    #[test]
    fn test_parse_psk_payload_mixed_with_session_ticket() {
        let payload = vec![
            0x00, 0x24, // ids_len = 36
            // First identity: Session Ticket (opaque 8 bytes, not parsed as ImportedIdentity)
            0x00, 0x08, // id_len = 8
            10, 11, 12, 13, 14, 15, 16, 17, // ticket bytes
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
            // Second identity: Valid ImportedIdentity
            0x00, 0x10, // id_len = 16
            0x00, 0x08, // ext_id_len = 8
            1, 2, 3, 4, 5, 6, 7, 8, // ext_id
            0x00, 0x00, // context_len = 0
            0x03, 0x04, // protocol = TLS 1.3 (0x0304)
            0x00, 0x01, // kdf = HKDF-SHA256 (0x0001)
            0x00, 0x00, 0x00, 0x64, // obfuscated_ticket_age = 100
            0x00, 0x00, // binders_len = 0
        ];
        let offered = OfferedPsks::parse(&payload).expect("Failed to parse mixed PSKs");
        let labels = offered.extract_external_psk_labels();
        // The session ticket is skipped, so only the second one is returned.
        assert_eq!(labels, vec![unified_protocol_common::PskIdentity([1, 2, 3, 4, 5, 6, 7, 8])]);
    }
}
