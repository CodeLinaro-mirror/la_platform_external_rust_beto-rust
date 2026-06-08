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

import static com.google.common.truth.Truth.assertThat;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import java.util.Arrays;
import java.util.List;

import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.junit.runners.JUnit4;

@RunWith(JUnit4.class)
public final class TrustTokenKeyTests {

    static SecretKey makeWrappingKey() throws Exception {
        var generator = KeyGenerator.getInstance("AES");
        generator.init(256);
        return generator.generateKey();
    }

    @Test
    public void testBatchGenerate_keysLookValid() throws Exception {
        SecretKey wrappingKey = makeWrappingKey();
        List<TrustTokenKey> keys = TrustTokenKey.batchGenerateAndWrap(wrappingKey, 5);
        assertThat(keys).hasSize(5);
        for (var key : keys) {
            assertThat(key.getPublicKey()).isNotEmpty();
            assertThat(key.getPrivateKey()).isNotEmpty();
            assertFalse(Arrays.equals(key.getPublicKey(), key.getPrivateKey()));
        }
        // All keys should be different
        for (int i = 0; i < keys.size(); i += 1) {
            for (int j = i + 1; j < keys.size(); j += 1) {
                assertFalse(Arrays.equals(keys.get(i).getPublicKey(), keys.get(j).getPublicKey()));
                assertFalse(
                        Arrays.equals(keys.get(i).getPrivateKey(), keys.get(j).getPrivateKey()));
            }
        }
    }

    @Test
    public void testSignChallenge_success() throws Exception {
        SecretKey wrappingKey = makeWrappingKey();
        TrustTokenKey key = TrustTokenKey.batchGenerateAndWrap(wrappingKey, 1).get(0);
        byte[] challenge = "some-challenge".getBytes();
        byte[] response = key.signChallenge(wrappingKey, challenge);
        assertThat(response).isNotEmpty();
        assertTrue(key.verifyChallenge(challenge, response));
        response[0] = (byte) 233;
        assertFalse(key.verifyChallenge(challenge, response));
    }
}
