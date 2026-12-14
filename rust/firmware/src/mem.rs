//! Buffers that must not take internal RAM. The global allocator is first-fit and the internal heap comes first, so plain
//! `vec!` buffers of a few KB land in internal RAM, which the Wi-Fi driver needs: two TLS sessions at once used it up and
//! no connection got through (0 ships).
use allocator_api2::vec::Vec;
use esp_alloc::ExternalMemory;

/// A zeroed byte buffer in PSRAM.
pub fn psram(n: usize) -> Vec<u8, ExternalMemory> {
    let mut v = Vec::with_capacity_in(n, ExternalMemory);
    v.resize(n, 0);
    v
}
