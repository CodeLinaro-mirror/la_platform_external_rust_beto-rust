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

import { base64ToBytes, bytesToBase64, bytesToHex, hexToBytes, mapValues } from './util';

describe('hexToBytes', () => {
    it('should convert hex to bytes', () => {
        expect(hexToBytes('a1b2c3d4')).toEqual(new Uint8Array([0xa1, 0xb2, 0xc3, 0xd4]))
    });
});

describe('bytesToHex', () => {
    it('should convert bytes to hex', () => {
        expect(bytesToHex(new Uint8Array([0xa1, 0xb2, 0xc3, 0xd4]))).toEqual('a1b2c3d4')
    });
});

describe('base64ToBytes', () => {
    it('should convert base64 to bytes', () => {
        expect(base64ToBytes('obLD1A==')).toEqual(new Uint8Array([0xa1, 0xb2, 0xc3, 0xd4]))
    });
});

describe('bytesToBase64', () => {
    it('should convert bytes to base64', () => {
        expect(bytesToBase64(new Uint8Array([0xa1, 0xb2, 0xc3, 0xd4]))).toEqual('obLD1A==')
    });
});

describe('mapValues', () => {
    it('should map values of object', () => {
        expect(mapValues({'a': 1, 'b': 2}, (v: number) => v * 2)).toEqual({'a': 2, 'b': 4})
    });
});
