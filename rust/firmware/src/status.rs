//! Health counters for `GET /status`: the serial log is not always readable, so every part of the firmware leaves its state
//! here. Times are seconds since boot + 1 (0 = never); there are no 64-bit atomics on Xtensa.
use core::cell::RefCell;
use core::sync::atomic::AtomicU32;

use embassy_sync::blocking_mutex::{raw::CriticalSectionRawMutex, Mutex};

// ---- feed ----
pub static WS_CONNECTS: AtomicU32 = AtomicU32::new(0);
pub static WS_EVENTS: AtomicU32 = AtomicU32::new(0);
/// seconds since boot + 1 of the last event (0 = never); no 64-bit atomics on Xtensa
pub static WS_LAST_S: AtomicU32 = AtomicU32::new(0);
/// last thing the websocket task did, as a short code (see `stream_task`)
pub static WS_STEP: AtomicU32 = AtomicU32::new(0);
pub static SNAP_OK: AtomicU32 = AtomicU32::new(0);
pub static SNAP_FAIL: AtomicU32 = AtomicU32::new(0);
pub static SNAP_LAST_S: AtomicU32 = AtomicU32::new(0);
pub static SNAP_VESSELS: AtomicU32 = AtomicU32::new(0);
pub static SNAP_STEP: AtomicU32 = AtomicU32::new(0);
/// duration of the last TLS handshake incl. certificate verification, ms
pub static TLS_MS: AtomicU32 = AtomicU32::new(0);
pub static TLS_FAIL: AtomicU32 = AtomicU32::new(0);
/// last frame: drawing into the buffer and sending it to the panel, ms
pub static DRAW_MS: AtomicU32 = AtomicU32::new(0);
pub static BLIT_MS: AtomicU32 = AtomicU32::new(0);
pub static RENDER_MS: AtomicU32 = AtomicU32::new(0);

// ---- Wi-Fi ----
pub static WIFI_ATTEMPTS: AtomicU32 = AtomicU32::new(0);
/// seconds since boot when DHCP gave an address (0 = not yet)
pub static IP_S: AtomicU32 = AtomicU32::new(0);
/// seconds since boot when the last join succeeded (0 = never)
pub static WIFI_JOINED_S: AtomicU32 = AtomicU32::new(0);
pub static WIFI_LAST_FAIL: Mutex<CriticalSectionRawMutex, RefCell<heapless::String<48>>> = Mutex::new(RefCell::new(heapless::String::new()));

static UI_STACK_BOTTOM: AtomicU32 = AtomicU32::new(0);
static UI_STACK_SIZE: AtomicU32 = AtomicU32::new(0);
const PAINT: u32 = 0xA5A5_A5A5;

/// Paint the UI core's stack before it starts, so the untouched words show the headroom later.
pub fn watch_ui_stack(bottom: usize, size: usize) {
    let words = unsafe { core::slice::from_raw_parts_mut(bottom as *mut u32, size / 4) };
    words.fill(PAINT);
    UI_STACK_BOTTOM.store(bottom as u32, core::sync::atomic::Ordering::Relaxed);
    UI_STACK_SIZE.store(size as u32, core::sync::atomic::Ordering::Relaxed);
}

/// Bytes of the UI stack that were never written (the stack grows down from the top; esp-hal puts a guard word and the
/// core's start closure at the very bottom, so skip those first).
fn ui_stack_headroom() -> u32 {
    let (bottom, size) = (UI_STACK_BOTTOM.load(core::sync::atomic::Ordering::Relaxed), UI_STACK_SIZE.load(core::sync::atomic::Ordering::Relaxed));
    if bottom == 0 {
        return 0;
    }
    let words = unsafe { core::slice::from_raw_parts(bottom as *const u32, size as usize / 4) };
    // the longest untouched run is the gap between the bottom block and the deepest the stack has grown
    let mut best = 0;
    let mut run = 0;
    for &w in words {
        run = if w == PAINT { run + 1 } else { 0 };
        best = best.max(run);
    }
    best as u32 * 4
}

/// Seconds since boot + 1, the format of the `*_S` counters.
pub fn stamp() -> u32 {
    embassy_time::Instant::now().as_secs() as u32 + 1
}

/// The whole status as JSON.
pub async fn json() -> alloc::string::String {
    use core::sync::atomic::Ordering::Relaxed;
    let now = crate::feed::now_us();
    let age = |t: u32| if t == 0 { -1 } else { now / 1_000_000 + 1 - t as i64 };
    let ships = crate::shared::lock(&crate::feed::SHIPS).await.as_ref().map_or(0, |t| t.count(now));
    alloc::format!(
        "{{\"uptime_s\":{},\"ships\":{},\"ws_step\":{},\"ws_connects\":{},\"ws_events\":{},\"ws_last_s\":{},\"snap_step\":{},\"snap_ok\":{},\"snap_fail\":{},\"snap_vessels\":{},\"snap_last_s\":{},\"heap_free\":{},\"heap_internal_free\":{},\"wifi_attempts\":{},\"wifi_joined_s\":{},\"ip_s\":{},\"wifi_last_fail\":\"{}\",\"tls_ms\":{},\"tls_fail\":{},\"draw_ms\":{},\"blit_ms\":{},\"map_render_ms\":{},\"ui_stack_headroom\":{}}}\n",
        now / 1_000_000, ships, WS_STEP.load(Relaxed), WS_CONNECTS.load(Relaxed), WS_EVENTS.load(Relaxed), age(WS_LAST_S.load(Relaxed)),
        SNAP_STEP.load(Relaxed), SNAP_OK.load(Relaxed), SNAP_FAIL.load(Relaxed), SNAP_VESSELS.load(Relaxed), age(SNAP_LAST_S.load(Relaxed)),
        esp_alloc::HEAP.free(), esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into()),
        WIFI_ATTEMPTS.load(Relaxed), WIFI_JOINED_S.load(Relaxed), IP_S.load(Relaxed), WIFI_LAST_FAIL.lock(|s| s.borrow().clone()),
        TLS_MS.load(Relaxed), TLS_FAIL.load(Relaxed), DRAW_MS.load(Relaxed), BLIT_MS.load(Relaxed), RENDER_MS.load(Relaxed), ui_stack_headroom()
    )
}
