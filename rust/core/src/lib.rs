//! Hardware-independent parts of the AIS ship tracker. `no_std`, so the firmware uses it as is and `cargo test` runs it on the host.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod aa;
pub mod coast;
pub mod draw;
pub mod feed;
pub mod filter;
pub mod raster;
pub mod region;
pub mod shipinfo;
pub mod ships;
pub mod view;
