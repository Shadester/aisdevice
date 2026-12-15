//! The Waveshare ESP32-S3-Touch-LCD-3.5-C: I2C bus (expander, touch, IMU), LCD reset through the TCA9554, the ST7796 panel
//! over SPI. Pins and quirks: CLAUDE.md.
use core::cell::RefCell;

use embedded_graphics::pixelcolor::Rgb565;
use embedded_hal_bus::spi::{ExclusiveDevice, NoDelay};
use esp_hal::{
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    i2c::master::I2c,
    spi::{master::{Config as SpiConfig, Spi}, Mode},
    time::Rate,
    Blocking,
};
use mipidsi::{
    interface::SpiInterface,
    models::ST7796,
    options::{ColorInversion, ColorOrder, Orientation},
    Builder,
};
use static_cell::StaticCell;

const TCA_ADDR: u8 = 0x20;
const TCA_LCD_RST_BIT: u8 = 1; // expander pin 1 (LCD Wizard claims 0; Waveshare demo uses 1)
const TOUCH_ADDR: u8 = 0x38;

pub type Bus = critical_section::Mutex<RefCell<I2c<'static, Blocking>>>;
pub static I2C_BUS: StaticCell<Bus> = StaticCell::new();
static DI_BUF: StaticCell<[u8; 4096]> = StaticCell::new();

pub type Display = mipidsi::Display<
    SpiInterface<'static, ExclusiveDevice<Spi<'static, Blocking>, NoCs, NoDelay>, Output<'static>>,
    ST7796,
    mipidsi::NoResetPin,
>;

/// Bring up the panel (after `lcd_reset`): 80 MHz SPI, BGR, inverted colours, mirrored in x at rotation 0.
pub fn init_display(spi2: esp_hal::peripherals::SPI2<'static>, sck: esp_hal::peripherals::GPIO5<'static>, mosi: esp_hal::peripherals::GPIO1<'static>,
                    miso: esp_hal::peripherals::GPIO2<'static>, dc: esp_hal::peripherals::GPIO3<'static>) -> Display {
    let spi = Spi::new(spi2, SpiConfig::default().with_frequency(Rate::from_mhz(80)).with_mode(Mode::_0))
        .unwrap()
        .with_sck(sck)
        .with_mosi(mosi)
        .with_miso(miso);
    let dc = Output::new(dc, Level::Low, OutputConfig::default());
    let spi_dev = ExclusiveDevice::new_no_delay(spi, NoCs).unwrap();
    let di = SpiInterface::new(spi_dev, dc, DI_BUF.init([0; 4096]));
    Builder::new(ST7796, di)
        .display_size(320, 480)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .orientation(Orientation::new().flip_horizontal()) // the panel is mirrored in x at rotation 0
        .init(&mut Delay::new())
        .unwrap()
}

/// TCA9554: reg 1 = output, reg 3 = direction (0 = output). The first I2C transaction can fail, so retry.
pub fn lcd_reset(i2c: &mut impl embedded_hal::i2c::I2c) {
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
pub struct Touch {
    pub x: i32,
    pub y: i32,
    /// distance between two fingers, 0 with fewer than two (rotation independent)
    pub pinch: i32,
}

/// FT6336: reg 2 = number of touches, then 6 bytes per point (x hi/lo, y hi/lo, 2 more); the chip tracks two points.
pub fn read_touch(i2c: &mut impl embedded_hal::i2c::I2c) -> Option<Touch> {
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

const IMU_ADDR: u8 = 0x6B;

/// QMI8658 accelerometer: +-2 g, 125 Hz. Returns false when the chip does not answer.
pub fn imu_init(i2c: &mut impl embedded_hal::i2c::I2c) -> bool {
    let mut id = [0u8];
    if i2c.write_read(IMU_ADDR, &[0], &mut id).is_err() || id[0] != 0x05 {
        return false;
    }
    [[0x02, 0x40], [0x03, 0x06], [0x08, 0x01]].iter().all(|w| i2c.write(IMU_ADDR, w).is_ok())
}

pub fn imu_read(i2c: &mut impl embedded_hal::i2c::I2c) -> Option<(f32, f32)> {
    let mut b = [0u8; 4];
    i2c.write_read(IMU_ADDR, &[0x35], &mut b).ok()?;
    Some((i16::from_le_bytes([b[0], b[1]]) as f32 / 16384.0, i16::from_le_bytes([b[2], b[3]]) as f32 / 16384.0))
}

/// What `present` needs from the display. mipidsi's own `size()` stays at the size it was built with after `set_orientation`,
/// so drawing through embedded-graphics would clip landscape frames; `set_pixels` has no such clipping.
pub trait Blit {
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

/// The display has no chip-select pin: a SpiDevice that never selects anything.
pub struct NoCs;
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
