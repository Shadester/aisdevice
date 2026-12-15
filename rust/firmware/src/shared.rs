//! State shared between the network core (HTTP debug endpoints) and the UI core.
//!
//! The UI core runs outside esp-rtos, so it should not wake core-0 tasks (that would call into esp-rtos's scheduler from a
//! core it does not manage). Core 0 therefore never *waits* on anything core 1 releases: it takes these mutexes with `lock`
//! (try and yield) and sends with `send` (try and yield), so no waker is ever registered for core 1 to fire.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU16, AtomicU32};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel, mutex::{Mutex, MutexGuard}};

/// The frame that is on the display (RGB565), shared with `/screenshot`.
pub static FRAME: Mutex<CriticalSectionRawMutex, Vec<u16>> = Mutex::new(Vec::new());

/// Current screen size (changes with rotation): width in the high 16 bits, height in the low 16.
pub static DIMS: AtomicU32 = AtomicU32::new(320 << 16 | 480);

/// Debug commands for the UI: the UI loop applies them. The HTTP side only queues them.
pub enum Cmd {
    Select(u32),
    Page(crate::ui::Page),
    View(f32, f32, f32),
    /// None = the moving-only switch
    Filter(Option<usize>, bool),
    /// Some(0..3) = hold that rotation (the accelerometer is ignored), None = back to the accelerometer
    Rotate(Option<u8>),
}
pub static CMDS: Channel<CriticalSectionRawMutex, Cmd, 4> = Channel::new();

/// Current view as JSON and the filter mask, refreshed by the UI after each redraw.
pub static VIEW_JSON: Mutex<CriticalSectionRawMutex, heapless::String<200>> = Mutex::new(heapless::String::new());
pub static FILTER_MASK: AtomicU16 = AtomicU16::new(0);

/// Take a mutex that the UI core also uses, from a core-0 task, without registering a waker (see the module docs).
pub async fn lock<T>(m: &'static Mutex<CriticalSectionRawMutex, T>) -> MutexGuard<'static, CriticalSectionRawMutex, T> {
    loop {
        if let Ok(g) = m.try_lock() {
            return g;
        }
        embassy_futures::yield_now().await;
    }
}

/// Queue a debug command for the UI core without registering a waker.
pub async fn send(cmd: Cmd) {
    let mut cmd = cmd;
    loop {
        match CMDS.try_send(cmd) {
            Ok(()) => return,
            Err(embassy_sync::channel::TrySendError::Full(c)) => cmd = c,
        }
        embassy_time::Timer::after(embassy_time::Duration::from_millis(10)).await;
    }
}
