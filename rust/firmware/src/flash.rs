//! The flash chip and the saved filter. Flash is only written on core 0 (OTA, rollback mark, filter); esp-hal's flash driver
//! parks the UI core in a RAM loop meanwhile (`MultiCoreStrategy::AutoPark`, an IPC interrupt, esp-hal 1.3).
use core::sync::atomic::Ordering::{Acquire, Release};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::Duration;
use esp_hal::{flash::Flash, Blocking};
use log::{info, warn};

pub static FLASH: Mutex<CriticalSectionRawMutex, Option<Flash<'static, Blocking>>> = Mutex::new(None);

// ---- saved settings ----

/// The ship filter survives reboots: 8 bytes in the (unused) `phy_init` partition at 0x11000: "FLT1", the mask, and its
/// complement as a check. The C firmware never writes there either.
const SETTINGS_ADDR: u32 = 0x11000;

pub async fn load_filter() -> Option<u16> {
    let mut guard = FLASH.lock().await;
    let mut w = [0u32; 2];
    guard.as_mut()?.read(SETTINGS_ADDR, &mut w).ok()?;
    let (mask, check) = (w[1] as u16, (w[1] >> 16) as u16);
    (w[0] == u32::from_le_bytes(*b"FLT1") && mask == !check).then_some(mask)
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
    let w = [u32::from_le_bytes(*b"FLT1"), mask as u32 | ((!mask as u32) << 16)];
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        // erase the sector, then write the 8 bytes
        // Safety: the settings sector holds no code or data the program runs from; the driver parks the UI core.
        let r = unsafe { flash.erase(SETTINGS_ADDR, SETTINGS_ADDR + 4096).and_then(|_| flash.write(SETTINGS_ADDR, &w)) };
        match r {
            Ok(()) => info!("filter saved: {mask:#x}"),
            Err(e) => warn!("filter save failed: {e:?}"),
        }
    }
}
