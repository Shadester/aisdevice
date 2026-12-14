//! Hardware-independent parts of the AIS ship tracker. `no_std`, so the firmware uses it as is and `cargo test` runs it on the host.
#![cfg_attr(not(test), no_std)]

pub mod coast;
pub mod draw;
pub mod filter;
pub mod raster;
pub mod region;
pub mod shipinfo;
pub mod view;
