//! AIS ship tracker, bare-metal Rust (esp-hal + Embassy) for the Waveshare ESP32-S3-Touch-LCD-3.5-C.
//! Step 2: board bring-up. I2C, LCD reset through the TCA9554 expander, ST7796 over SPI, FT6336 touch.
#![no_std]
#![no_main]

use alloc::{vec, vec::Vec};
use core::cell::RefCell;

use aiscore::{
    draw::{self, rgb565},
    raster::{self, Colors, Scratch},
    region::*,
    view::View,
};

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
    *web::FRAME.lock().await = vec![0u16; (W * H) as usize];
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::http_task(stack).unwrap());
    spawner.spawn(web::mark_valid_task().unwrap());
    *feed::SHIPS.lock().await = Some(aiscore::ships::ShipTable::new());
    spawner.spawn(feed::stream_task(stack).unwrap());
    spawner.spawn(feed::snapshot_task(stack).unwrap());

    let mut app = App::new();
    app.render_map();
    app.present(&mut display).await;
    let mut last_refresh = Instant::now();

    let mut touch_dev = CriticalSectionDevice::new(bus);
    let mut down: Option<(i32, i32)> = None; // where the finger went down
    let mut last = (0, 0);
    let mut dragging = false;
    let mut last_present = Instant::now();
    loop {
        match read_touch(&mut touch_dev) {
            Some((x, y)) => {
                let (x, y) = (x as i32, y as i32);
                let (x0, y0) = *down.get_or_insert((x, y));
                last = (x, y);
                let (dx, dy) = (x - x0, y - y0);
                if (dx.abs() + dy.abs() >= DRAG_PX || dragging) && last_present.elapsed() >= Duration::from_millis(60) {
                    dragging = true;
                    app.present_shifted(&mut display, dx, dy).await;
                    last_present = Instant::now();
                }
            }
            None => {
                if let Some((x0, y0)) = down.take() {
                    dragging = false;
                    let (dx, dy) = (last.0 - x0, last.1 - y0);
                    if dx.abs() + dy.abs() < DRAG_PX {
                        app.tap(last.0, last.1);
                    } else {
                        app.pan(dx, dy);
                    }
                    app.present(&mut display).await;
                }
            }
        }
        if down.is_none() && last_refresh.elapsed() >= Duration::from_secs(2) {
            last_refresh = Instant::now();
            app.refresh_ships().await;
            app.present(&mut display).await;
        }
        Timer::after(Duration::from_millis(5)).await;
    }
}

const W: i32 = 320;
const H: i32 = 480;
const DRAG_PX: i32 = 10;
const COLORS: Colors = Colors { water: rgb565(0xDCEBF7), land: rgb565(0xE2EED6), shore: rgb565(0x7E9C8A) };
const SHIP: u16 = rgb565(0x1565C0);
const BUTTON: u16 = rgb565(0x42A5F5);

/// Map state: view, cached base map and the frame that goes to the display.
struct App {
    view: View,
    base: Vec<u16>,
    cross: Vec<i16>,
    count: Vec<u8>,
    /// (lat, lon, speed over ground kn, course deg) of the ships to draw, refreshed from the ship table
    ships: Vec<(f32, f32, f32, f32)>,
}

impl App {
    fn new() -> Self {
        let mut view = View::new(W, H, PORTRAIT_LAT, PORTRAIT_LON);
        view.set_scale(PORTRAIT_SCALE);
        view.clamp();
        App {
            view,
            base: vec![0; (W * H) as usize],
            cross: vec![0; H as usize * raster::MAX_CROSS],
            count: vec![0; H as usize],
            ships: Vec::new(),
        }
    }

    async fn refresh_ships(&mut self) {
        let guard = feed::SHIPS.lock().await;
        if let Some(table) = guard.as_ref() {
            self.ships.clear();
            self.ships.extend(table.iter_fresh(feed::now_us()).map(|s| (s.lat, s.lon, s.sog, s.cog)));
        }
    }

    fn render_map(&mut self) {
        let t = Instant::now();
        raster::coast(&mut self.base, &self.view, &mut Scratch { cross: &mut self.cross, count: &mut self.count }, COLORS);
        info!("map rendered in {} ms", t.elapsed().as_millis());
    }

    fn pan(&mut self, dx: i32, dy: i32) {
        self.view.lat += dy as f32 / self.view.scale;
        self.view.lon -= dx as f32 / (self.view.scale * COS_LAT);
        self.view.clamp();
        self.render_map();
    }

    fn zoom(&mut self, by: f32) {
        let zf = (self.view.zf + 0.5) as i32 as f32 + by; // zf is never negative
        if (0.0..=aiscore::view::ZOOM_MAX).contains(&zf) {
            self.view.set_zoom(zf);
            self.view.clamp();
            self.render_map();
        }
    }

    fn tap(&mut self, x: i32, y: i32) {
        if x >= W - 52 && x < W - 8 {
            match y {
                8..=51 => self.zoom(1.0),
                58..=101 => self.zoom(-1.0),
                _ => {}
            }
        }
    }

    /// Compose the base map, ships and buttons into `frame` and push it to the display.
    async fn present<D: DrawTarget<Color = Rgb565>>(&mut self, display: &mut D) {
        self.present_shifted(display, 0, 0).await;
    }

    /// Like `present`, with the cached map slid by (dx, dy) px: live feedback while the finger drags.
    async fn present_shifted<D: DrawTarget<Color = Rgb565>>(&mut self, display: &mut D, dx: i32, dy: i32) {
        let t = Instant::now();
        let mut guard = web::FRAME.lock().await; // shared with /screenshot
        let frame: &mut Vec<u16> = &mut guard;
        if (dx, dy) == (0, 0) {
            frame.copy_from_slice(&self.base);
        } else {
            let w = W as usize;
            for y in 0..H {
                let row = &mut frame[y as usize * w..(y as usize + 1) * w];
                let sy = y - dy;
                if !(0..H).contains(&sy) {
                    row.fill(COLORS.water);
                    continue;
                }
                let src = &self.base[sy as usize * w..(sy as usize + 1) * w];
                row.fill(COLORS.water);
                let (x0, x1) = (dx.max(0), (W + dx).min(W));
                if x0 < x1 {
                    row[x0 as usize..x1 as usize].copy_from_slice(&src[(x0 - dx) as usize..(x1 - dx) as usize]);
                }
            }
        }
        for &(lat, lon, sog, cog) in &self.ships {
            let (x, y) = (self.view.x(lon) as i32 + dx, self.view.y(lat) as i32 + dy);
            if sog < 0.5 {
                draw::square(frame, W, H, x, y, SHIP);
            } else {
                draw::arrow(frame, W, H, x, y, cog, SHIP);
            }
        }
        for (y0, plus) in [(8, true), (58, false)] {
            for y in y0..y0 + 44 {
                for x in W - 52..W - 8 {
                    frame[(y * W + x) as usize] = BUTTON;
                }
            }
            let (cx, cy) = (W - 30, y0 + 22);
            for k in -10..=10 {
                frame[((cy + k / 5 * 0) * W + cx + k) as usize] = 0xFFFF;
                frame[((cy + 1) * W + cx + k) as usize] = 0xFFFF;
                if plus {
                    frame[((cy + k) * W + cx) as usize] = 0xFFFF;
                    frame[((cy + k) * W + cx + 1) as usize] = 0xFFFF;
                }
            }
        }
        let _ = display.fill_contiguous(&Rectangle::new(Point::zero(), Size::new(W as u32, H as u32)), frame.iter().map(|&p| Rgb565::from(RawU16::new(p))));
        info!("presented in {} ms", t.elapsed().as_millis());
    }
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
