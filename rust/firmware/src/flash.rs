//! The flash chip on two cores: the UI core parks itself while core 0 erases or writes (OTA, rollback mark, saved filter).
use core::sync::atomic::{AtomicBool, Ordering::{Acquire, Release}};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::Duration;
use esp_storage::FlashStorage;
use log::{info, warn};

pub static FLASH: Mutex<CriticalSectionRawMutex, Option<FlashStorage<'static>>> = Mutex::new(None);

// ---- flash writes with two cores ----
//
// The UI core runs code from flash, so it must not run while flash is erased or written. esp-storage's auto-park stalls
// the other core in hardware wherever it is; when that was inside a critical section (the I2C bus lock, taken every 5 ms),
// the writing core then waited for that lock forever and the board hung. Instead the UI core parks itself at a safe
// point: `ui_park_point` spins in RAM with interrupts off until the write is done. All flash writes happen on core 0.

static PARK_REQ: AtomicBool = AtomicBool::new(false);
static PARK_ACK: AtomicBool = AtomicBool::new(false);
pub static UI_RUNNING: AtomicBool = AtomicBool::new(false);

/// Called by the UI loop on core 1 between frames.
pub fn ui_park_point() {
    if PARK_REQ.load(Acquire) {
        park_in_ram();
    }
}

#[esp_hal::ram]
fn park_in_ram() {
    // interrupts off on this core only (not the global critical section, which the other core needs)
    let ps: u32;
    unsafe { core::arch::asm!("rsil {0}, 15", out(reg) ps) };
    PARK_ACK.store(true, Release);
    while PARK_REQ.load(Acquire) {
        core::hint::spin_loop();
    }
    PARK_ACK.store(false, Release);
    unsafe { core::arch::asm!("wsr.ps {0}", "rsync", in(reg) ps) };
}

/// Run `f` (a flash erase/write) with the UI core parked. Core 0 only. Waits at most ~1 s for the UI to reach its park point
/// (a frame takes ~150 ms).
pub fn with_ui_parked<R>(f: impl FnOnce() -> R) -> R {
    if !UI_RUNNING.load(Acquire) {
        return f();
    }
    let t = embassy_time::Instant::now();
    // The UI core may still be on its way out of the previous park (it clears ACK after it sees REQ drop). Asking again
    // before that read the stale ACK, and the next write ran while the UI core was back in flash code: a hang.
    while PARK_ACK.load(Acquire) {
        core::hint::spin_loop();
    }
    PARK_REQ.store(true, Release);
    while !PARK_ACK.load(Acquire) {
        if t.elapsed() > Duration::from_secs(1) {
            warn!("ui core did not park, writing anyway");
            break;
        }
        core::hint::spin_loop();
    }
    let r = f();
    PARK_REQ.store(false, Release);
    r
}
// ---- saved settings ----

/// The ship filter survives reboots: 8 bytes in the (unused) `phy_init` partition at 0x11000: "FLT1", the mask, and its
/// complement as a check. The C firmware never writes there either.
const SETTINGS_ADDR: u32 = 0x11000;

pub async fn load_filter() -> Option<u16> {
    let mut guard = FLASH.lock().await;
    let mut b = [0u8; 8];
    guard.as_mut()?.read(SETTINGS_ADDR, &mut b).ok()?;
    let (mask, check) = (u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]));
    (&b[..4] == b"FLT1" && mask == !check).then_some(mask)
}

/// A filter mask to save, set by the UI (core 1): bit 31 = pending. `filter_save_task` on core 0 polls it, so core 1 never
/// wakes a core-0 task (see `shared`).
static FILTER_SAVE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn request_filter_save(mask: u16) {
    FILTER_SAVE.store(1 << 31 | mask as u32, Release);
}

#[embassy_executor::task]
pub async fn filter_save_task() {
    loop {
        embassy_time::Timer::after(Duration::from_millis(500)).await;
        let v = FILTER_SAVE.swap(0, Acquire);
        if v & 1 << 31 != 0 {
            save_filter(v as u16).await;
        }
    }
}

async fn save_filter(mask: u16) {
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(b"FLT1");
    b[4..6].copy_from_slice(&mask.to_le_bytes());
    b[6..8].copy_from_slice(&(!mask).to_le_bytes());
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        match with_ui_parked(|| flash.write(SETTINGS_ADDR, &b)) {
            Ok(()) => info!("filter saved: {mask:#x}"),
            Err(e) => warn!("filter save failed: {e:?}"),
        }
    }
}
