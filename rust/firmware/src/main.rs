//! AIS ship tracker, bare-metal Rust (esp-hal + Embassy) for the Waveshare ESP32-S3-Touch-LCD-3.5-C.
//!
//! Core 0 runs the network: Wi-Fi (`net`), the Open Waters feed (`feed`, `tls`, `ws`), HTTP (`http`, `ota`), mDNS and all
//! flash writes (`flash`). Core 1 runs the UI (`ui_task`, `ui`, `text`) on the panel and touch from `board`. A TLS
//! handshake computes for ~2 s without yielding, so on one shared executor it froze the screen and the HTTP server.
//! Cross-core state lives in `shared` (UI <-> HTTP), `feed::SHIPS` (the ship table) and `status` (counters).
#![no_std]
#![no_main]
#![feature(asm_experimental_arch)] // Xtensa inline asm: flash::park_in_ram masks interrupts on its own core only

extern crate alloc;

use alloc::vec;
use core::cell::RefCell;

use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use embedded_hal_bus::i2c::CriticalSectionDevice;
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    gpio::{Level, Output, OutputConfig},
    i2c::master::{Config as I2cConfig, I2c},
    system::Stack,
    time::Rate,
    timer::timg::TimerGroup,
};
use log::info;
use static_cell::ConstStaticCell;

use board::{Bus, I2C_BUS};

esp_bootloader_esp_idf::esp_app_desc!();

// macros first: `open_tls!` is used by `feed`
#[macro_use]
mod tls;
mod board;
mod feed;
mod flash;
mod http;
mod mem;
mod net;
mod ota;
mod rng;
mod shared;
mod status;
mod text;
mod ui;
mod ui_task;
mod ws;

/// The UI core's stack. It sits right above the Wi-Fi blob's static data, so an overflow would silently corrupt it;
/// `GET /status` reports the headroom (`ui_stack_headroom`).
pub const UI_STACK_SIZE: usize = 24 * 1024; // measured peak ~12 KB (all pages and the card)
static UI_CORE_STACK: ConstStaticCell<Stack<UI_STACK_SIZE>> = ConstStaticCell::new(Stack::new());

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    esp_println::logger::init_logger_from_env();
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The reclaimed segment overlaps the ROM stack by 8 KB on the S3: when core 1 is released the ROM writes the top 64 bytes,
    // corrupting whatever heap object sits there (a Wi-Fi timer: the Wi-Fi task jumped to address 0, ~1 boot in 3). Leave
    // those 8 KB out. esp-hal issue #6973, fixed in esp-hal 1.3 (PR #6986); drop the "- 8192" after upgrading.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 73744 - 8192);
    // more internal heap for the Wi-Fi driver; core 0's stack is the internal RAM left over after this and the UI stack
    esp_alloc::heap_allocator!(size: 96 * 1024);
    esp_alloc::psram_allocator!(p.PSRAM, esp_hal::psram); // 8 MB: frame buffers and the raster scratch live here
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    // board
    let i2c = I2c::new(p.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400))).unwrap().with_sda(p.GPIO8).with_scl(p.GPIO7);
    let bus: &'static Bus = I2C_BUS.init(critical_section::Mutex::new(RefCell::new(i2c)));
    board::lcd_reset(&mut CriticalSectionDevice::new(bus));
    let display = board::init_display(p.SPI2, p.GPIO5, p.GPIO1, p.GPIO2, p.GPIO3);
    let _backlight = Output::new(p.GPIO6, Level::High, OutputConfig::default()); // on/off only
    info!("display up");

    // shared state, before any task reads it
    // flash writes park the UI core cooperatively (flash::with_ui_parked), so esp-storage must not stall it itself
    *flash::FLASH.lock().await = Some(unsafe { esp_storage::FlashStorage::new(p.FLASH).multicore_ignore() });
    *shared::lock(&shared::FRAME).await = vec![0u16; (ui::MAX_DIM * ui::MAX_DIM) as usize];
    *shared::lock(&feed::SHIPS).await = Some(aiscore::ships::ShipTable::new());
    let saved_filter = flash::load_filter().await; // read on core 0, before the UI core runs

    // core 0: network
    let controller = esp_radio::wifi::WifiController::new(p.WIFI, Default::default()).expect("wifi");
    let rng = esp_hal::rng::Rng::new();
    let stack = net::start(spawner, controller, (u64::from(rng.random()) << 32) | u64::from(rng.random()));
    spawner.spawn(http::http_task(stack).unwrap());
    spawner.spawn(http::http_task(stack).unwrap());
    spawner.spawn(ota::mark_valid_task(stack).unwrap());
    spawner.spawn(feed::snapshot_task(stack).unwrap());
    spawner.spawn(feed::stream_task(stack).unwrap());
    spawner.spawn(net::mdns_task(stack).unwrap());
    spawner.spawn(flash::filter_save_task().unwrap());

    // core 1: UI
    let ui_stack = UI_CORE_STACK.take();
    status::watch_ui_stack(ui_stack.bottom() as usize, UI_STACK_SIZE);
    // a plain loop on core 1, outside esp-rtos: see ui_task.rs
    let mut cpu = esp_hal::system::CpuControl::new(p.CPU_CTRL);
    let _ui_core = cpu.start_app_core(ui_stack, move || ui_task::ui_loop(display, bus, saved_filter)).expect("start UI core");
    loop {
        Timer::after(Duration::from_secs(3600)).await;
    }
}
