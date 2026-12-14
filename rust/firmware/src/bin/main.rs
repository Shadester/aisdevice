//! AIS ship tracker, bare-metal Rust (esp-hal + Embassy) for the Waveshare ESP32-S3-Touch-LCD-3.5-C.
//! Step 2: board bring-up. I2C, LCD reset through the TCA9554 expander, ST7796 over SPI, FT6336 touch.
#![no_std]
#![no_main]

use core::cell::RefCell;

use embassy_executor::Spawner;
use embassy_time::{Duration, Timer};
use embedded_graphics::{
    pixelcolor::Rgb565,
    prelude::*,
    primitives::{Circle, PrimitiveStyle, Rectangle},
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

const TCA_ADDR: u8 = 0x20;
const TCA_LCD_RST_BIT: u8 = 1; // expander pin 1 (LCD Wizard claims 0; Waveshare demo uses 1)
const TOUCH_ADDR: u8 = 0x38;

type Bus = critical_section::Mutex<RefCell<I2c<'static, Blocking>>>;
static I2C_BUS: StaticCell<Bus> = StaticCell::new();
static DI_BUF: StaticCell<[u8; 1024]> = StaticCell::new();

/// Debug: turn the backlight off and on `n` times, so the stage reached is visible without a serial log.
fn blink(bl: &mut Output<'_>, n: u32) {
    let d = Delay::new();
    d.delay_millis(600);
    for _ in 0..n {
        bl.set_low();
        d.delay_millis(250);
        bl.set_high();
        d.delay_millis(250);
    }
}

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
async fn main(_spawner: Spawner) -> ! {
    esp_println::logger::init_logger_from_env();
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut bl = Output::new(p.GPIO6, Level::High, OutputConfig::default()); // backlight on straight away: debug signal
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 73744);
    esp_println::println!("hal+heap up");
    blink(&mut bl, 1);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    esp_println::println!("rtos up");
    blink(&mut bl, 2);
    let i2c = I2c::new(p.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400))).unwrap().with_sda(p.GPIO8).with_scl(p.GPIO7);
    let bus: &'static Bus = I2C_BUS.init(critical_section::Mutex::new(RefCell::new(i2c)));
    esp_println::println!("i2c up");
    blink(&mut bl, 3);
    lcd_reset(&mut CriticalSectionDevice::new(bus));

    esp_println::println!("lcd reset done");
    blink(&mut bl, 4);
    let spi = Spi::new(p.SPI2, SpiConfig::default().with_frequency(Rate::from_mhz(40)).with_mode(Mode::_0))
        .unwrap()
        .with_sck(p.GPIO5)
        .with_mosi(p.GPIO1)
        .with_miso(p.GPIO2);
    esp_println::println!("spi up");
    blink(&mut bl, 5);
    let dc = Output::new(p.GPIO3, Level::Low, OutputConfig::default());
    let spi_dev = ExclusiveDevice::new_no_delay(spi, NoCs).unwrap();
    let di = SpiInterface::new(spi_dev, dc, DI_BUF.init([0; 1024]));
    esp_println::println!("spi dev ready");
    blink(&mut bl, 6);
    let mut display = Builder::new(ST7796, di)
        .display_size(320, 480)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .orientation(Orientation::new().flip_horizontal()) // the panel is mirrored in x at rotation 0
        .init(&mut Delay::new())
        .unwrap();
    esp_println::println!("display init done");
    blink(&mut bl, 7);
    esp_println::println!("display up");

    display.clear(Rgb565::new(0x1b, 0x2b, 0x1b)).unwrap(); // pale blue-green
    for (i, c) in [Rgb565::RED, Rgb565::GREEN, Rgb565::BLUE].into_iter().enumerate() {
        Rectangle::new(Point::new(10 + i as i32 * 60, 10), Size::new(50, 50)).into_styled(PrimitiveStyle::with_fill(c)).draw(&mut display).unwrap();
    }

    let mut touch_dev = CriticalSectionDevice::new(bus);
    let mut n = 0u32;
    loop {
        if let Some((x, y)) = read_touch(&mut touch_dev) {
            info!("touch {x},{y}");
            Circle::with_center(Point::new(x as i32, y as i32), 12).into_styled(PrimitiveStyle::with_fill(Rgb565::BLACK)).draw(&mut display).unwrap();
        }
        Timer::after(Duration::from_millis(20)).await;
        n += 1;
        if n % 50 == 0 {
            esp_println::println!("alive {n}");
        }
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
