/**
 * Copyright 2023 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

/**
 * Serializable JSON representation of the location.nearby.presence.v1.PublicCredential, as returned
 * from API calls to Nearby server and stored in localStorage.
 *
 * This should match np_wasm's NpCredentialJson struct in Rust, as it's also used by
 * serde_wasm_bindgen to pass the credentials to Rust.
 *
 * Note: Consider migrating some usages of this to go/np-creds-interchange once available. Note that
 * we use this as the type when fetching the credentials from the Nearby server, meaning we cannot
 * completely move away from this unless the server also adopts the interchange format.
 */
export interface NpSharedCredentialJson {
    /**
     * The secret (symmetric) identifier used when identifying the ShareTarget's
     * BLE advertisement.
     *
     * Format: Base64 encoded bytes.
     */
    secretId: string,
    /**
     * The secret (symmetric) key is used to decrypt the name field of the
     * ShareTarget's BLE advertisement.
     *
     * Format: Base64 encoded bytes.
     */
    secretKey: string,
    /**
     * The public key is used to create a secure connection with the ShareTarget.
     *
     * Note: This documentation copied from the proto file is probably outdated, since
     * `ShareTarget` is a Nearby Share concept, not Nearby Presence.
     *
     * Format: Base64 encoded bytes.
     */
    publicKey?: string,
    /**
     * The time that certificate validity begins.
     *
     * Format: ISO-8601 encoded timestamp (e.g. "2023-09-12T23:40:35Z").
     */
    startTime?: string,
    /**
     * The time that certificate validity ends.
     *
     * Format: ISO-8601 encoded timestamp (e.g. "2023-09-12T23:40:35Z").
     */
    endTime?: string,
    /**
     * The encrypted metadata in bytes, contains personal information of the
     * device/user who created this certificate. Needs to be decrypted into
     * bytes, and converted back to EncryptedMetadata object to access fields.
     * Definition of this object see:
     * location/nearby/presence/proto/contact_certificates.proto
     *
     * Format: Base64 encoded bytes.
     */
    encryptedMetadataBytes?: string,
    /**
     * The tag for verifying metadata_encryption_key.
     *
     * Format: Base64 encoded bytes.
     */
    metadataEncryptionKeyTag: string,
    /**
     * The trust type, see the comments in the enum TrustType.
     */
    trustType: 'TRUST_TYPE_UNSPECIFIED' | 'TRUST_TYPE_PRIVATE' | 'TRUST_TYPE_TRUSTED',
}

/**
 * Serialized JSON representation for a local credential.
 *
 * TODO: Migrate this to go/np-creds-interchange once available.
 */
export interface NpLocalCredentialJson {
    shared_credential: NpSharedCredentialJson,
    /// Format: Base64 encoded bytes
    raw_metadata_key: string,
}
