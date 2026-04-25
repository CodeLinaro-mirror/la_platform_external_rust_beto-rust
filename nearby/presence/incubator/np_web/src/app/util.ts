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

export function hexToBytes(hexString: string): Uint8Array {
    if (!hexString) {
        return new Uint8Array([])
    }
    if (!hexString.match(/^([a-fA-F0-9]{2})*$/)) {
        throw Error("Unable to parse hex string")
    }
    const hexArray = hexString.match(/[a-fA-F0-9]{1,2}/g)?.map((byte) => parseInt(byte, 16));
    if (!hexArray) {
        throw Error("Unable to parse hex string")
    }
    return Uint8Array.from(hexArray);
}

export function bytesToHex(buffer: Uint8Array): string {
    return [...buffer].map(b => b.toString(16).padStart(2, '0')).join('')
}

export function base64ToBytes(base64: string): Uint8Array {
    const binString = atob(base64);
    return Uint8Array.from(binString, (m) => m.codePointAt(0) as number);
}

export function bytesToBase64(bytes: Uint8Array): string {
    const binString = Array.from(bytes, (x) => String.fromCodePoint(x)).join("");
    return btoa(binString);
}

export function mapValues<T extends object, I, R>(obj: T, mapper: (input: I) => R): {[key: string]: R} {
    return Object.fromEntries(Object.entries(obj).map(([k, v]) => [k, mapper(v)]))
}
