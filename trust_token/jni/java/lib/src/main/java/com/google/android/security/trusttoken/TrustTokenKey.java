/*
 * Copyright 2026 Google LLC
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

package com.google.android.security.trusttoken;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import javax.crypto.SecretKey;

public final class TrustTokenKey {

    private final byte[] mPublicKey;
    private final byte[] mPrivateKey;

    static {
        System.loadLibrary("trust_token_jni");
    }

    public static List<TrustTokenKey> batchGenerateAndWrap(SecretKey wrappingKey, int num) {
        if (!wrappingKey.getAlgorithm().equals("AES")) {
            throw new IllegalArgumentException(
                    "the wrapping key should be a AES key, got " + wrappingKey.getAlgorithm());
        }
        if (!wrappingKey.getFormat().equals("RAW")) {
            throw new IllegalArgumentException(
                    "the wrapping key should be in the RAW format, got " + wrappingKey.getFormat());
        }
        ArrayList<byte[]> publicKeys = new ArrayList<>(num);
        ArrayList<byte[]> privateKeys = new ArrayList<>(num);
        native_batch_generate_and_wrap_keys(wrappingKey.getEncoded(), num, publicKeys, privateKeys);
        ArrayList<TrustTokenKey> keys = new ArrayList<>(num);
        for (int i = 0; i < num; i += 1) {
            keys.add(new TrustTokenKey(publicKeys.get(i), privateKeys.get(i)));
        }
        return keys;
    }

    public TrustTokenKey(byte[] publicKey, byte[] privateKey) {
        mPublicKey = publicKey;
        mPrivateKey = privateKey;
    }

    public byte[] getPublicKey() {
        return mPublicKey;
    }

    public byte[] getPrivateKey() {
        return mPrivateKey;
    }

    public byte[] signChallenge(SecretKey wrappingKey, byte[] challenge) {
        return native_sign_challenge(wrappingKey.getEncoded(), mPublicKey, mPrivateKey, challenge);
    }

    public boolean verifyChallenge(byte[] challenge, byte[] response) {
        return native_verify_challenge(mPublicKey, challenge, response);
    }

    @Override
    public boolean equals(Object o) {
        if (this == o)
            return true;
        if (!(o instanceof TrustTokenKey))
            return false;
        TrustTokenKey that = (TrustTokenKey) o;
        return Arrays.equals(mPublicKey, that.mPublicKey)
                && Arrays.equals(mPrivateKey, that.mPrivateKey);
    }

    @Override
    public int hashCode() {
        int result = Arrays.hashCode(mPublicKey);
        result = 31 * result + Arrays.hashCode(mPrivateKey);
        return result;
    }

    @Override
    public String toString() {
        return "TrustTokenKey[" + "publicKey=" + Arrays.toString(mPublicKey) + "]";
    }

    private static native boolean native_batch_generate_and_wrap_keys(
            byte[] wrappingKey, int num, List<byte[]> publicKeys, List<byte[]> privateKeys);

    private static native byte[] native_sign_challenge(
            byte[] wrappingKey, byte[] publicKey, byte[] privateKey, byte[] challenge);

    private static native boolean native_verify_challenge(
             byte[] publicKey, byte[] challenge, byte[] response);
}
