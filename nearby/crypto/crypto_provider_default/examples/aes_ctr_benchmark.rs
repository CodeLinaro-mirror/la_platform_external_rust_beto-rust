// Copyright 2023 Google LLC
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

//! A manual benchmark for AES-CTR scanning with configurable parameters.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use clap::Parser as _;

use crypto_provider::{CryptoProvider, CryptoRng};
use crypto_provider_default::CryptoProviderImpl;
use ctr::cipher::{KeyIvInit as _, StreamCipher as _, StreamCipherSeek as _};
use rand::{distributions, seq::SliceRandom, Rng as _, SeedableRng as _};
use rand_ext::*;
use sha2::digest::{generic_array, Digest as _};
use std::time;
use subtle::ConstantTimeEq as _;

type Aes128Ctr128BE = ctr::Ctr128BE<aes::Aes128>;

fn main() {
    let args = Args::parse();
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();

    // generate a suitable number of random keys
    let mut scenarios = (0..args.keys)
        .map(|_| generate_scenario::<CryptoProviderImpl>(&mut rng, args.len))
        .collect::<Vec<_>>();

    // For AES-CTR, encryption is the same as decryption.
    // We prepare "ciphertexts" which are just the encrypted plaintexts.
    let ciphertexts = scenarios
        .iter_mut()
        .map(|s| {
            let mut buf = s.plaintext.clone();
            s.cipher.seek(0);
            s.cipher.apply_keystream(&mut buf);
            buf
        })
        .collect::<Vec<_>>();

    let not_found_distrib = distributions::Uniform::from(0_f64..=100_f64);
    let unfindable_ciphertext = random_vec::<CryptoProviderImpl>(&mut rng, args.len);

    let mut histogram = hdrhistogram::Histogram::<u64>::new(3).unwrap();
    let mut buf = Vec::new();

    let mut hasher = sha2::Sha256::new();
    let mut hash_output = generic_array::GenericArray::default();

    let mut rc_rng = rand::rngs::StdRng::from_entropy();

    let mode_str = if args.cold { "COLD" } else { "WARM" };
    println!(
        "Benchmarking AES-CTR-128/SHA-256 with {} keys, {} byte payload, {} trials ({})",
        args.keys, args.len, args.trials, mode_str
    );

    let found_count = (0..args.trials)
        .map(|_| {
            let ciphertext = if rc_rng.sample(not_found_distrib) <= args.not_found_pct as f64 {
                &unfindable_ciphertext
            } else {
                ciphertexts.choose(&mut rc_rng).unwrap()
            };

            let start = time::Instant::now();

            // The scan operation: try every key
            let result = scenarios.iter_mut().any(|scenario| {
                hasher.reset();

                buf.clear();
                buf.extend_from_slice(ciphertext);

                if args.cold {
                    // COLD: Re-initialize cipher (simulates key schedule cost)
                    let mut cipher = Aes128Ctr128BE::new(&scenario.key.into(), &scenario.iv.into());
                    cipher.apply_keystream(&mut buf);
                } else {
                    // WARM: Reuse existing cipher instance (simulates pre-computed key schedule)
                    scenario.cipher.seek(0);
                    scenario.cipher.apply_keystream(&mut buf);
                }

                hasher.update(&buf[..MATCH_LEN]);
                hasher.finalize_into_reset(&mut hash_output);

                let arr_ref: &[u8; 32] = hash_output.as_ref();
                arr_ref.ct_eq(&scenario.plaintext_prefix_hash).into()
            });

            histogram.record((start.elapsed().as_micros()) as u64).unwrap();

            result
        })
        .filter(|&found| found)
        .count();

    println!(
        "Found {} of {} ({}%)",
        found_count,
        args.trials,
        (found_count as f64) / (args.trials as f64) * 100_f64
    );

    println!(
        "90%ile:    {}μs\n95%ile:    {}μs\n99%ile:    {}μs\n99.9%ile:  {}μs\n99.99%ile: {}μs\nMax:       {}μs",
        histogram.value_at_quantile(0.90),
        histogram.value_at_quantile(0.95),
        histogram.value_at_quantile(0.99),
        histogram.value_at_quantile(0.999),
        histogram.value_at_quantile(0.9999),
        histogram.max(),
    );
}

#[derive(clap::Parser, Debug)]
struct Args {
    /// How many keys/plaintexts/ciphertexts to generate
    #[clap(long, default_value_t = 1000)]
    keys: u64,
    /// How many trials to run
    #[clap(long, default_value_t = 100_000)]
    trials: u64,
    /// Plaintext len (supports > 31 bytes)
    #[clap(long, default_value_t = 24)]
    len: usize,
    /// What percentage of decryptions should fail to find a match
    #[clap(long, default_value_t = 50)]
    not_found_pct: u8,
    /// Use "cold" mode (re-initialize cipher for every check)
    #[clap(long)]
    cold: bool,
}

/// How much of the plaintext should be hashed for subsequent matching
const MATCH_LEN: usize = 16;

struct Scenario {
    key: [u8; 16],
    iv: [u8; 16],
    cipher: Aes128Ctr128BE,
    plaintext: Vec<u8>,
    plaintext_prefix_hash: [u8; 32],
}

fn generate_scenario<C: CryptoProvider>(rng: &mut C::CryptoRng, plaintext_len: usize) -> Scenario {
    let mut key = [0u8; 16];
    rng.fill(&mut key);
    let iv = [0u8; 16];

    let cipher = Aes128Ctr128BE::new(&key.into(), &iv.into());

    let plaintext = random_vec::<C>(rng, plaintext_len);

    let mut hasher = sha2::Sha256::new();
    let mut plaintext_prefix_hash = generic_array::GenericArray::default();
    hasher.update(&plaintext[..MATCH_LEN]);
    hasher.finalize_into_reset(&mut plaintext_prefix_hash);

    Scenario { key, iv, cipher, plaintext, plaintext_prefix_hash: plaintext_prefix_hash.into() }
}
