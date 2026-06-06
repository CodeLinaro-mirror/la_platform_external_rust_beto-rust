/*
 * Copyright 2025 Google LLC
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

import static org.junit.Assert.assertThrows;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.junit.runners.JUnit4;

import java.io.IOException;
import java.util.List;

@RunWith(JUnit4.class)
public final class TrustAnchorTests {
    static final byte[] ROOT_KEY = testdata("root_1_public");
    static final byte[] INTERMEDIATE_CERTIFICATE = testdata("root_1_intermediate_1");
    static final byte[] TRUST_TOKEN = testdata("root_1_intermediate_1_token_1");

    static byte[] testdata(String path) {
        try {
            return Thread.currentThread()
                    .getContextClassLoader()
                    .getResourceAsStream(path)
                    .readAllBytes();
        } catch (IOException e) {
            return null;
        }
    }

    @Test
    public void testTrustAnchor_new() {
        // No exception is pass.
        try (var trustAnchor =
                new TrustAnchor(List.of(ROOT_KEY), List.of(INTERMEDIATE_CERTIFICATE))) {}
    }

    @Test
    public void testTrustAnchor_close() {
        // No exception is pass.
        var trustAnchor = new TrustAnchor(List.of(ROOT_KEY), List.of(INTERMEDIATE_CERTIFICATE));
        // close() should be idempotent.
        trustAnchor.close();
        trustAnchor.close();
        assertThrows(IllegalStateException.class, () -> new TrustToken(trustAnchor, TRUST_TOKEN));
    }

    @Test
    public void testTrustAnchor_invalid_root_key() {
        assertThrows(
                IllegalArgumentException.class,
                () ->
                        new TrustAnchor(
                                List.of("invalid-root-key".getBytes()),
                                List.of(INTERMEDIATE_CERTIFICATE)));
    }

    @Test
    public void testTrustAnchor_invalid_intermediate_certificate() {
        assertThrows(
                IllegalArgumentException.class,
                () ->
                        new TrustAnchor(
                                List.of(ROOT_KEY),
                                List.of("invalid-intermediate-cert".getBytes())));
    }
}
