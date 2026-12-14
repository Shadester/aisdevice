#![no_std]
#![no_main]
use esp_backtrace as _;
use esp_hal::{delay::Delay, gpio::{Level, Output, OutputConfig}};
esp_bootloader_esp_idf::esp_app_desc!();

#[esp_hal::main]
fn main() -> ! {
    let p = unsafe { esp_hal::peripherals::Peripherals::steal() };
    let mut bl = Output::new(p.GPIO6, Level::High, OutputConfig::default());
    let d = Delay::new();
    loop {
        bl.toggle();
        esp_println::println!("tick");
        d.delay_millis(500);
    }
}
