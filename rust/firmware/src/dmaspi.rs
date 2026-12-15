//! mipidsi `Interface` over SPI DMA with two transmit buffers: while one chunk goes out over the wire, the CPU converts the
//! next one (PSRAM read + byte order), so a frame takes about max(convert, wire) instead of their sum. The panel has no
//! chip-select pin, so there is nothing to toggle between transfers.
use esp_hal::{
    dma::DmaTxBuf,
    gpio::Output,
    spi::master::{SpiDma, SpiDmaTransfer},
    Blocking,
};
use mipidsi::interface::{Interface, InterfaceKind};

pub struct DmaSpiInterface {
    spi: Option<SpiDma<'static, Blocking>>,
    bufs: [Option<DmaTxBuf>; 2],
    dc: Output<'static>,
}

impl DmaSpiInterface {
    pub fn new(spi: SpiDma<'static, Blocking>, a: DmaTxBuf, b: DmaTxBuf, dc: Output<'static>) -> Self {
        Self { spi: Some(spi), bufs: [Some(a), Some(b)], dc }
    }

    /// Send `data` (any length) with one blocking transfer per buffer-full.
    fn write(&mut self, data: &[u8]) -> Result<(), esp_hal::spi::Error> {
        let mut spi = self.spi.take().unwrap();
        let mut buf = self.bufs[0].take().unwrap();
        let mut res = Ok(());
        for chunk in data.chunks(buf.len()) {
            buf.fill(chunk);
            match spi.write_buffer(chunk.len(), buf) {
                Ok(t) => (spi, buf) = t.wait(),
                Err((e, s, b)) => {
                    (spi, buf, res) = (s, b, Err(e));
                    break;
                }
            }
        }
        self.spi = Some(spi);
        self.bufs[0] = Some(buf);
        res
    }
}

impl Interface for DmaSpiInterface {
    type Word = u8;
    type Error = esp_hal::spi::Error;
    const KIND: InterfaceKind = InterfaceKind::Serial4Line;

    fn send_command(&mut self, command: u8, args: &[u8]) -> Result<(), Self::Error> {
        self.dc.set_low();
        self.write(&[command])?;
        self.dc.set_high();
        self.write(args)
    }

    fn send_pixels<const N: usize>(&mut self, pixels: impl IntoIterator<Item = [u8; N]>) -> Result<(), Self::Error> {
        let mut it = pixels.into_iter();
        let mut spi = self.spi.take(); // None while a transfer owns it
        let mut fill = self.bufs[0].take().unwrap();
        let mut spare = self.bufs[1].take();
        let mut inflight: Option<SpiDmaTransfer<'static, Blocking, DmaTxBuf>> = None;
        let mut res = Ok(());
        loop {
            // Convert the next chunk while the previous one is still being sent.
            let mut n = 0;
            for dst in fill.as_mut_slice().chunks_exact_mut(N) {
                match it.next() {
                    Some(px) => dst.copy_from_slice(&px),
                    None => break,
                }
                n += N;
            }
            if let Some(t) = inflight.take() {
                let (s, done) = t.wait();
                spi = Some(s);
                spare = Some(done);
            }
            if n == 0 {
                break;
            }
            fill.set_length(n); // the descriptors follow the buffer length, not the byte count passed below
            match spi.take().unwrap().write_buffer(n, fill) {
                Ok(t) => {
                    inflight = Some(t);
                    fill = spare.take().unwrap();
                }
                Err((e, s, b)) => {
                    (spi, fill, res) = (Some(s), b, Err(e));
                    break;
                }
            }
        }
        self.spi = spi;
        self.bufs = [Some(fill), spare];
        res
    }

    fn send_repeated_pixel<const N: usize>(&mut self, pixel: [u8; N], count: u32) -> Result<(), Self::Error> {
        self.send_pixels((0..count).map(|_| pixel))
    }
}
