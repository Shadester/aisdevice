//! Over-the-air update into the inactive app slot, and the rollback guard.
use alloc::{vec, vec::Vec};

use embassy_net::{tcp::TcpSocket, Stack};
use embassy_time::{Duration, Timer};
use esp_bootloader_esp_idf::{ota::OtaImageState, ota_updater::OtaUpdater, partitions::PARTITION_TABLE_MAX_LEN};
use log::{info, warn};

use crate::flash::{with_ui_parked, FLASH};
use crate::http::{respond, Request};

const SECTOR: usize = 4096;
const ERASE_BLOCK: usize = 64 * 1024;

/// Write the uploaded image to the inactive OTA slot, switch to it and reboot. The new image must call `mark_valid` within
/// 15 s of booting or the bootloader rolls back to the old one.
pub async fn ota(sock: &mut TcpSocket<'_>, req: &Request, buf: &mut [u8]) -> Result<(), &'static str> {
    let len = req.content_length;
    let mut guard = FLASH.lock().await;
    let flash = guard.as_mut().ok_or("flash busy")?;
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let mut updater = OtaUpdater::new(flash, &mut table).map_err(|_| "no ota partitions")?;
    {
        let (mut region, slot) = updater.next_partition().map_err(|_| "no next partition")?;
        if len < SECTOR || len > region.partition_size() {
            drop(region);
            return respond(sock, "400 Bad Request", "text/plain", b"bad image size\n").await;
        }
        info!("ota: {len} bytes -> {slot:?}");
        // erase 64 KB at a time just ahead of the writes: one erase of the whole image took ~15 s with this core busy and
        // the UI core parked, long enough for Wi-Fi and the upload to fail
        let erase_to = len.div_ceil(SECTOR) * SECTOR;
        let mut erased = 0usize;
        let mut block = vec![0xffu8; SECTOR];
        let mut fill = 0usize;
        let mut written = 0usize;
        let mut first = true;
        // the part of the body that came in with the headers, then the rest from the socket
        let mut pending: Vec<u8> = buf[req.body_start..req.filled].to_vec();
        while written + fill < len {
            if pending.is_empty() {
                let mut chunk = [0u8; 1024];
                let n = sock.read(&mut chunk).await.map_err(|_| "read body")?;
                if n == 0 {
                    return Err("upload ended early");
                }
                pending.extend_from_slice(&chunk[..n]);
            }
            let take = pending.len().min(SECTOR - fill).min(len - written - fill);
            block[fill..fill + take].copy_from_slice(&pending[..take]);
            pending.drain(..take);
            fill += take;
            if fill == SECTOR || written + fill == len {
                if first && block[0] != 0xE9 {
                    drop(region);
                    return respond(sock, "400 Bad Request", "text/plain", b"not an ESP image\n").await;
                }
                first = false;
                if written >= erased {
                    let to = (erased + ERASE_BLOCK).min(erase_to);
                    with_ui_parked(|| region.erase(erased as u32, to as u32)).map_err(|_| "erase")?;
                    erased = to;
                    info!("ota: {} KB erased, {} KB written", erased / 1024, written / 1024);
                    embassy_futures::yield_now().await; // let Wi-Fi and the TCP stack run between blocks
                }
                with_ui_parked(|| region.write(written as u32, &block[..fill.div_ceil(4) * 4])).map_err(|_| "flash write")?;
                written += fill;
                fill = 0;
                block.fill(0xff);
            }
        }
    }
    info!("ota: image written, activating");
    with_ui_parked(|| updater.activate_next_partition()).map_err(|_| "activate")?;
    with_ui_parked(|| updater.set_current_ota_state(OtaImageState::New)).map_err(|_| "ota state")?;
    drop(updater);
    drop(guard);
    respond(sock, "200 OK", "text/plain", b"ok, rebooting\n").await?;
    info!("ota ok, rebooting");
    crate::net::LEAVE.signal(());
    let _ = embassy_time::with_timeout(Duration::from_secs(3), crate::net::LEFT.wait()).await; // deauth reaches the AP first
    esp_hal::system::software_reset()
}

/// Rollback guard: a freshly flashed OTA image is kept only once it has a network address and has run 15 s more, so an image
/// that boots but cannot reach the network (and so could never be replaced over Wi-Fi) rolls back on the next reset.
#[embassy_executor::task]
pub async fn mark_valid_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    Timer::after(Duration::from_secs(15)).await;
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
        if let Ok(mut updater) = OtaUpdater::new(flash, &mut table) {
            match with_ui_parked(|| updater.set_current_ota_state(OtaImageState::Valid)) {
                Ok(()) => info!("ota: image marked valid"),
                Err(e) => warn!("ota: could not mark valid: {e:?}"),
            }
        }
    }
}

