//! The hardware RNG as embassy-crypto's global random source (TLS key shares and nonces). Random while the radio is on.
use embassy_crypto::driver::Rng;

struct HwRng;

impl Rng for HwRng {
    fn fill_bytes(buf: &mut [u8]) {
        let rng = esp_hal::rng::Rng::new();
        for chunk in buf.chunks_mut(4) {
            chunk.copy_from_slice(&rng.random().to_le_bytes()[..chunk.len()]);
        }
    }
}

embassy_crypto::rng_impl!(HwRng);

// link the pure-Rust primitives (SHA-2, HMAC, AES-GCM, P-256, P-384) into embassy-crypto
use embassy_crypto_rustcrypto as _;
