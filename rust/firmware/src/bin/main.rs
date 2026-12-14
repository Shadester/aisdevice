//! AIS ship tracker, bare-metal Rust (esp-hal + Embassy) for the Waveshare ESP32-S3-Touch-LCD-3.5-C.
//! Core 0 runs the network (Wi-Fi, TLS feed, HTTP, mDNS); core 1 runs the UI (display, touch, rotation). A TLS handshake
//! computes for ~2 s without yielding, so on one shared executor it froze the screen and the HTTP server.
#![no_std]
#![no_main]
#![feature(asm_experimental_arch)] // Xtensa inline asm: web::park_in_ram masks interrupts on its own core only

use alloc::vec;
use core::cell::RefCell;


use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::{
    pixelcolor::{raw::RawU16, Rgb565},
    prelude::*,
};
use embedded_hal_bus::{i2c::CriticalSectionDevice, spi::{ExclusiveDevice, NoDelay}};
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    i2c::master::{Config as I2cConfig, I2c},
    spi::{master::{Config as SpiConfig, Spi}, Mode},
    time::Rate,
    timer::timg::TimerGroup,
    system::Stack,
    Blocking,
};
use log::info;
use mipidsi::{
    interface::SpiInterface,
    models::ST7796,
    options::{ColorInversion, ColorOrder, Orientation, Rotation},
    Builder,
};
use static_cell::{ConstStaticCell, StaticCell};

extern crate alloc;

esp_bootloader_esp_idf::esp_app_desc!();

#[path = "../net.rs"]
mod net;
#[path = "../feed.rs"]
mod feed;
#[path = "../rng.rs"]
mod rng;
#[path = "../mem.rs"]
mod mem;
#[path = "../web.rs"]
mod web;
#[path = "../ui.rs"]
mod ui;
#[path = "../text.rs"]
mod text;

const TCA_ADDR: u8 = 0x20;
const TCA_LCD_RST_BIT: u8 = 1; // expander pin 1 (LCD Wizard claims 0; Waveshare demo uses 1)
const TOUCH_ADDR: u8 = 0x38;

type Bus = critical_section::Mutex<RefCell<I2c<'static, Blocking>>>;
static I2C_BUS: StaticCell<Bus> = StaticCell::new();
static DI_BUF: StaticCell<[u8; 4096]> = StaticCell::new();
static UI_CORE_STACK: ConstStaticCell<Stack<32768>> = ConstStaticCell::new(Stack::new());
static UI_EXECUTOR: StaticCell<esp_rtos::embassy::Executor> = StaticCell::new();

type Display = mipidsi::Display<
    SpiInterface<'static, ExclusiveDevice<Spi<'static, Blocking>, NoCs, NoDelay>, Output<'static>>,
    ST7796,
    mipidsi::NoResetPin,
>;

/// TCA9554: reg 1 = output, reg 3 = direction (0 = output). The first I2C transaction can fail, so retry.
fn lcd_reset(i2c: &mut impl embedded_hal::i2c::I2c) {
    for _ in 0..5 {
        if i2c.write(TCA_ADDR, &[3, !(1 << TCA_LCD_RST_BIT)]).is_ok() {
            break;
        }
        Delay::new().delay_millis(10);
    }
    for level in [1u8, 0, 1] {
        let _ = i2c.write(TCA_ADDR, &[1, level << TCA_LCD_RST_BIT]);
        Delay::new().delay_millis(20);
    }
}

/// One reading of the FT6336 (native 320x480 frame).
struct Touch {
    x: i32,
    y: i32,
    /// distance between two fingers, 0 with fewer than two (rotation independent)
    pinch: i32,
}

/// FT6336: reg 2 = number of touches, then 6 bytes per point (x hi/lo, y hi/lo, 2 more); the chip tracks two points.
fn read_touch(i2c: &mut impl embedded_hal::i2c::I2c) -> Option<Touch> {
    let mut b = [0u8; 12];
    i2c.write_read(TOUCH_ADDR, &[2], &mut b).ok()?;
    let n = b[0] & 0x0f;
    if n == 0 || n > 2 {
        return None;
    }
    let pt = |o: usize| ((i32::from(b[o] & 0x0f) << 8) | i32::from(b[o + 1]), (i32::from(b[o + 2] & 0x0f) << 8) | i32::from(b[o + 3]));
    let (x, y) = pt(1);
    let pinch = if n == 2 {
        let (x2, y2) = pt(7);
        libm::sqrtf(((x2 - x) * (x2 - x) + (y2 - y) * (y2 - y)) as f32) as i32
    } else {
        0
    };
    Some(Touch { x, y, pinch })
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    esp_println::logger::init_logger_from_env();
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 73744);
    esp_alloc::heap_allocator!(size: 128 * 1024); // more internal RAM: Wi-Fi buffers and TLS records must not starve
    esp_alloc::psram_allocator!(p.PSRAM, esp_hal::psram); // 8 MB: frame buffers and the raster scratch live here
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    let i2c = I2c::new(p.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400))).unwrap().with_sda(p.GPIO8).with_scl(p.GPIO7);
    let bus: &'static Bus = I2C_BUS.init(critical_section::Mutex::new(RefCell::new(i2c)));
    lcd_reset(&mut CriticalSectionDevice::new(bus));

    let spi = Spi::new(p.SPI2, SpiConfig::default().with_frequency(Rate::from_mhz(40)).with_mode(Mode::_0))
        .unwrap()
        .with_sck(p.GPIO5)
        .with_mosi(p.GPIO1)
        .with_miso(p.GPIO2);
    let dc = Output::new(p.GPIO3, Level::Low, OutputConfig::default());
    let spi_dev = ExclusiveDevice::new_no_delay(spi, NoCs).unwrap();
    let di = SpiInterface::new(spi_dev, dc, DI_BUF.init([0; 4096]));
    let display: Display = Builder::new(ST7796, di)
        .display_size(320, 480)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .orientation(Orientation::new().flip_horizontal()) // the panel is mirrored in x at rotation 0
        .init(&mut Delay::new())
        .unwrap();
    let _bl = Output::new(p.GPIO6, Level::High, OutputConfig::default()); // backlight on/off only
    info!("display up");

    let controller = esp_radio::wifi::WifiController::new(p.WIFI, Default::default()).expect("wifi");
    let rng = esp_hal::rng::Rng::new();
    let stack = net::start(spawner, controller, (u64::from(rng.random()) << 32) | u64::from(rng.random()));
    // flash writes park the UI core cooperatively (web::with_ui_parked), so esp-storage must not stall it itself
    *web::FLASH.lock().await = Some(unsafe { esp_storage::FlashStorage::new(p.FLASH).multicore_ignore() });
    *web::FRAME.lock().await = vec![0u16; (ui::MAX_DIM * ui::MAX_DIM) as usize];
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::mark_valid_task(stack).unwrap());
    *feed::SHIPS.lock().await = Some(aiscore::ships::ShipTable::new());
    spawner.spawn(feed::stream_task(stack).unwrap());
    spawner.spawn(feed::snapshot_task(stack).unwrap());

    spawner.spawn(net::mdns_task(stack).unwrap());
    spawner.spawn(web::filter_save_task().unwrap());
    let saved_filter = web::load_filter().await; // read on core 0, before the UI core runs

    esp_rtos::start_second_core(p.CPU_CTRL, p.FROM_CPU_INTR1, UI_CORE_STACK.take(), move || {
        let executor = UI_EXECUTOR.init(esp_rtos::embassy::Executor::new());
        executor.run(|spawner| spawner.spawn(ui_task(display, bus, saved_filter).unwrap()));
    });
    loop {
        Timer::after(Duration::from_secs(3600)).await;
    }
}

#[embassy_executor::task]
async fn ui_task(mut display: Display, bus: &'static Bus, saved_filter: Option<u16>) {
    web::UI_RUNNING.store(true, core::sync::atomic::Ordering::Release);
    let mut app = ui::App::new(W, H);
    let mut fonts = text::Fonts::new();
    if let Some(mask) = saved_filter {
        app.filter = aiscore::filter::Filter(mask);
        info!("filter restored: {mask:#x}");
    }
    let mut save_at: Option<Instant> = None;
    refresh_ships(&mut app).await;
    present(&mut app, &mut fonts, &mut display).await;

    let mut touch_dev = CriticalSectionDevice::new(bus);
    let mut pressed = false;
    let mut last = (0, 0);
    let mut last_present = Instant::now();
    let mut last_refresh = Instant::now();
    let mut imu = CriticalSectionDevice::new(bus);
    let has_imu = imu_init(&mut imu);
    info!("imu: {}", if has_imu { "ok" } else { "not found, rotation disabled" });
    let (mut fx, mut fy, mut cand, mut stable) = (0.0f32, 0.0f32, 0u8, 0u32);
    let mut last_imu = Instant::now();
    loop {
        if has_imu && last_imu.elapsed() >= Duration::from_millis(100) {
            last_imu = Instant::now();
            if let Some((x, y)) = imu_read(&mut imu) {
                fx += 0.3 * (x - fx); // low-pass
                fy += 0.3 * (y - fy);
                let want = pick_rotation(fx, fy, app.rot);
                if want == app.rot {
                    stable = 0;
                } else {
                    stable = if want == cand { stable + 1 } else { 1 };
                    cand = want;
                    if stable >= 8 && !pressed {
                        // ~0.8 s steady before rotating
                        stable = 0;
                        let _ = display.set_orientation(orientation(want));
                        app.set_rotation(want);
                        web::DIMS.store((app.w as u32) << 16 | app.h as u32, core::sync::atomic::Ordering::Relaxed);
                        info!("rotation -> {want}");
                        refresh_ships(&mut app).await;
                    }
                }
            }
        }
        match read_touch(&mut touch_dev) {
            Some(t) => {
                let (x, y) = touch_to_ui(app.rot, t.x, t.y);
                if pressed {
                    app.moved(x, y, Instant::now().as_millis());
                } else {
                    app.down(x, y);
                    pressed = true;
                }
                if t.pinch > 0 {
                    app.pinch(t.pinch, Instant::now().as_millis());
                }
                last = (x, y);
            }
            None if pressed => {
                pressed = false;
                app.up(last.0, last.1);
            }
            None => {}
        }
        while let Ok(cmd) = web::CMDS.try_receive() {
            match cmd {
                web::Cmd::Select(m) => app.debug_select(m),
                web::Cmd::Page(p) => app.debug_page(p),
                web::Cmd::View(lat, lon, zf) => app.debug_view(lat, lon, zf),
                web::Cmd::Filter(c, on) => app.debug_filter(c, on),
            }
        }
        if app.filter_changed {
            app.filter_changed = false;
            save_at = Some(Instant::now()); // write to flash once the switching has settled
            refresh_ships(&mut app).await;
        }
        if save_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) && !pressed {
            save_at = None;
            web::FILTER_SAVE.signal(app.filter.0); // written on core 0
        }
        if last_refresh.elapsed() >= Duration::from_secs(2) && !pressed {
            last_refresh = Instant::now();
            refresh_ships(&mut app).await;
        }
        // while a finger is down, redraw at most every 60 ms (a full frame takes ~120 ms to send)
        if app.dirty && (!pressed || last_present.elapsed() >= Duration::from_millis(60)) {
            present(&mut app, &mut fonts, &mut display).await;
            last_present = Instant::now();
        }
        web::ui_park_point();
        Timer::after(Duration::from_millis(5)).await;
    }
}

const IMU_ADDR: u8 = 0x6B;

/// QMI8658 accelerometer: +-2 g, 125 Hz. Returns false when the chip does not answer.
fn imu_init(i2c: &mut impl embedded_hal::i2c::I2c) -> bool {
    let mut id = [0u8];
    if i2c.write_read(IMU_ADDR, &[0], &mut id).is_err() || id[0] != 0x05 {
        return false;
    }
    [[0x02, 0x40], [0x03, 0x06], [0x08, 0x01]].iter().all(|w| i2c.write(IMU_ADDR, w).is_ok())
}

fn imu_read(i2c: &mut impl embedded_hal::i2c::I2c) -> Option<(f32, f32)> {
    let mut b = [0u8; 4];
    i2c.write_read(IMU_ADDR, &[0x35], &mut b).ok()?;
    Some((i16::from_le_bytes([b[0], b[1]]) as f32 / 16384.0, i16::from_le_bytes([b[2], b[3]]) as f32 / 16384.0))
}

/// Which way up the board is held. Portrait with USB-C at the bottom reads x = -1 g. Confirmed upright in all four holds on
/// the C firmware. Flat (both axes small): keep the current rotation.
fn pick_rotation(x: f32, y: f32, cur: u8) -> u8 {
    if x.abs() < 0.6 && y.abs() < 0.6 {
        cur
    } else if x.abs() >= y.abs() {
        if x < 0.0 { 0 } else { 2 }
    } else if y > 0.0 {
        1
    } else {
        3
    }
}

/// The panel is wired mirrored: at rotation 0 the ST7796 needs mirror-x. For the other holds the memory mapping that puts the
/// upright UI on the glass is the same mirror with the rotation reversed (worked out from the MADCTL bits).
fn orientation(rot: u8) -> Orientation {
    let rotation = match rot {
        0 => Rotation::Deg0,
        1 => Rotation::Deg270,
        2 => Rotation::Deg180,
        _ => Rotation::Deg90,
    };
    Orientation { rotation, mirrored: true }
}

/// Touch comes in the native 320x480 frame; map it into the rotated UI frame.
fn touch_to_ui(rot: u8, x: i32, y: i32) -> (i32, i32) {
    match rot {
        0 => (x, y),
        1 => (H - 1 - y, x),
        2 => (W - 1 - x, H - 1 - y),
        _ => (y, W - 1 - x),
    }
}

const W: i32 = 320; // native (portrait) size
const H: i32 = 480;

async fn refresh_ships(app: &mut ui::App) {
    let guard = feed::SHIPS.lock().await;
    if let Some(table) = guard.as_ref() {
        app.set_ships(table.iter_fresh(feed::now_us()));
    }
}

/// What `present` needs from the display. mipidsi's own `size()` stays at the size it was built with after `set_orientation`,
/// so drawing through embedded-graphics would clip landscape frames; `set_pixels` has no such clipping.
trait Blit {
    fn blit(&mut self, w: u16, h: u16, pixels: impl Iterator<Item = Rgb565>);
}

impl<DI, M, RST> Blit for mipidsi::Display<DI, M, RST>
where
    DI: mipidsi::interface::Interface,
    M: mipidsi::models::Model<ColorFormat = Rgb565>,
    Rgb565: mipidsi::interface::InterfacePixelFormat<DI::Word>,
    RST: embedded_hal::digital::OutputPin,
{
    fn blit(&mut self, w: u16, h: u16, pixels: impl Iterator<Item = Rgb565>) {
        let _ = self.set_pixels(0, 0, w - 1, h - 1, pixels);
    }
}

/// Draw the UI into the shared frame buffer and send it to the display.
async fn present(app: &mut ui::App, fonts: &mut text::Fonts, display: &mut impl Blit) {
    let t = Instant::now();
    let mut frame = web::FRAME.lock().await; // shared with /screenshot
    let n = (app.w * app.h) as usize;
    app.draw(&mut frame[..n], fonts);
    display.blit(app.w as u16, app.h as u16, frame[..n].iter().map(|&p| Rgb565::from(RawU16::new(p))));
    *web::VIEW_JSON.lock().await = app.view_json();
    web::FILTER_MASK.store(app.filter.0, core::sync::atomic::Ordering::Relaxed);
    info!("presented in {} ms", t.elapsed().as_millis());
}

/// The display has no chip-select pin: a SpiDevice that never selects anything.
struct NoCs;
impl embedded_hal::digital::ErrorType for NoCs {
    type Error = core::convert::Infallible;
}
impl embedded_hal::digital::OutputPin for NoCs {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}
