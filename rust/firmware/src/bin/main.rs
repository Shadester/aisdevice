//! AIS ship tracker, bare-metal Rust (esp-hal + Embassy) for the Waveshare ESP32-S3-Touch-LCD-3.5-C.
//! Step 2: board bring-up. I2C, LCD reset through the TCA9554 expander, ST7796 over SPI, FT6336 touch.
#![no_std]
#![no_main]

use alloc::vec;
use core::cell::RefCell;


use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics::{
    pixelcolor::{raw::RawU16, Rgb565},
    prelude::*,
    primitives::Rectangle,
};
use embedded_hal_bus::{i2c::CriticalSectionDevice, spi::{ExclusiveDevice}};
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    i2c::master::{Config as I2cConfig, I2c},
    spi::{master::{Config as SpiConfig, Spi}, Mode},
    time::Rate,
    timer::timg::TimerGroup,
    Blocking,
};
use log::info;
use mipidsi::{
    interface::SpiInterface,
    models::ST7796,
    options::{ColorInversion, ColorOrder, Orientation},
    Builder,
};
use static_cell::StaticCell;

extern crate alloc;

esp_bootloader_esp_idf::esp_app_desc!();

#[path = "../net.rs"]
mod net;
#[path = "../feed.rs"]
mod feed;
#[path = "../rng.rs"]
mod rng;
#[path = "../web.rs"]
mod web;
#[path = "../ui.rs"]
mod ui;

const TCA_ADDR: u8 = 0x20;
const TCA_LCD_RST_BIT: u8 = 1; // expander pin 1 (LCD Wizard claims 0; Waveshare demo uses 1)
const TOUCH_ADDR: u8 = 0x38;

type Bus = critical_section::Mutex<RefCell<I2c<'static, Blocking>>>;
static I2C_BUS: StaticCell<Bus> = StaticCell::new();
static DI_BUF: StaticCell<[u8; 4096]> = StaticCell::new();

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

/// FT6336: reg 2 = number of touches, then 6 bytes per point (x hi/lo, y hi/lo, ...). Native 320x480 frame.
fn read_touch(i2c: &mut impl embedded_hal::i2c::I2c) -> Option<(u16, u16)> {
    let mut b = [0u8; 5];
    i2c.write_read(TOUCH_ADDR, &[2], &mut b).ok()?;
    (b[0] & 0x0f != 0).then(|| ((u16::from(b[1] & 0x0f) << 8) | u16::from(b[2]), (u16::from(b[3] & 0x0f) << 8) | u16::from(b[4])))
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
    let mut display = Builder::new(ST7796, di)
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
    *web::FLASH.lock().await = Some(esp_storage::FlashStorage::new(p.FLASH));
    *web::FRAME.lock().await = vec![0u16; (ui::MAX_DIM * ui::MAX_DIM) as usize];
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::mark_valid_task().unwrap());
    *feed::SHIPS.lock().await = Some(aiscore::ships::ShipTable::new());
    spawner.spawn(feed::stream_task(stack).unwrap());
    spawner.spawn(feed::snapshot_task(stack).unwrap());

    let mut app = ui::App::new(W, H);
    refresh_ships(&mut app).await;
    present(&mut app, &mut display).await;

    let mut touch_dev = CriticalSectionDevice::new(bus);
    let mut pressed = false;
    let mut last = (0, 0);
    let mut last_present = Instant::now();
    let mut last_refresh = Instant::now();
    loop {
        match read_touch(&mut touch_dev) {
            Some((x, y)) => {
                let (x, y) = (x as i32, y as i32);
                if pressed {
                    app.moved(x, y);
                } else {
                    app.down(x, y);
                    pressed = true;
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
            refresh_ships(&mut app).await;
        }
        if last_refresh.elapsed() >= Duration::from_secs(2) && !pressed {
            last_refresh = Instant::now();
            refresh_ships(&mut app).await;
        }
        // while a finger is down, redraw at most every 60 ms (a full frame takes ~120 ms to send)
        if app.dirty && (!pressed || last_present.elapsed() >= Duration::from_millis(60)) {
            present(&mut app, &mut display).await;
            last_present = Instant::now();
        }
        Timer::after(Duration::from_millis(5)).await;
    }
}

const W: i32 = 320;
const H: i32 = 480;

async fn refresh_ships(app: &mut ui::App) {
    let guard = feed::SHIPS.lock().await;
    if let Some(table) = guard.as_ref() {
        app.set_ships(table.iter_fresh(feed::now_us()));
    }
}

/// Draw the UI into the shared frame buffer and send it to the display.
async fn present<D: DrawTarget<Color = Rgb565>>(app: &mut ui::App, display: &mut D) {
    let t = Instant::now();
    let mut frame = web::FRAME.lock().await; // shared with /screenshot
    let n = (app.w * app.h) as usize;
    app.draw(&mut frame[..n]);
    let _ = display.fill_contiguous(&Rectangle::new(Point::zero(), Size::new(app.w as u32, app.h as u32)), frame[..n].iter().map(|&p| Rgb565::from(RawU16::new(p))));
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
