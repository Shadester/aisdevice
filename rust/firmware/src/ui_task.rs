//! The UI core's loop: touch and IMU in, debug commands from HTTP, frames out to the panel.
//!
//! Core 1 runs this as a plain blocking loop (started with esp-hal's `CpuControl`, outside esp-rtos): it needs no async, and
//! it keeps esp-rtos's scheduler on one core. Locks shared with core 0 are taken with `try_lock` spins, waits are busy waits.
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::{Mutex, MutexGuard}};
// esp-hal's clock, not embassy-time: embassy-time's clock belongs to esp-rtos, which does not run on this core.
use esp_hal::time::{Duration, Instant};
use esp_hal::delay::Delay;
use embedded_graphics::pixelcolor::{raw::RawU16, Rgb565};
use embedded_hal_bus::i2c::CriticalSectionDevice;
use log::info;
use mipidsi::options::{Orientation, Rotation};

use crate::board::{imu_init, imu_read, read_touch, Blit, Bus, Display};
use crate::{feed, flash, shared, text, ui};

/// Take an async mutex from this non-async core: spin until core 0 releases it (it holds these only briefly).
fn lock<T>(m: &'static Mutex<CriticalSectionRawMutex, T>) -> MutexGuard<'static, CriticalSectionRawMutex, T> {
    loop {
        if let Ok(g) = m.try_lock() {
            return g;
        }
        core::hint::spin_loop();
    }
}

pub fn ui_loop(mut display: Display, bus: &'static Bus, saved_filter: Option<u16>) -> ! {
    let mut app = ui::App::new(W, H);
    let mut fonts = text::Fonts::new();
    if let Some(mask) = saved_filter {
        app.filter = aiscore::filter::Filter(mask);
        info!("filter restored: {mask:#x}");
    }
    let mut save_at: Option<Instant> = None;
    refresh_ships(&mut app);
    present(&mut app, &mut fonts, &mut display);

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
    let mut forced = false; // debug: GET /rotate holds a rotation
    loop {
        if has_imu && !forced && last_imu.elapsed() >= Duration::from_millis(100) {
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
                        rotate(&mut display, &mut app, want);
                    }
                }
            }
        }
        match read_touch(&mut touch_dev) {
            Some(t) => {
                let (x, y) = touch_to_ui(app.rot, t.x, t.y);
                if pressed {
                    app.moved(x, y, Instant::now().duration_since_epoch().as_millis());
                } else {
                    app.down(x, y);
                    pressed = true;
                }
                if t.pinch > 0 {
                    app.pinch(t.pinch, Instant::now().duration_since_epoch().as_millis());
                }
                last = (x, y);
            }
            None if pressed => {
                pressed = false;
                app.up(last.0, last.1);
            }
            None => {}
        }
        while let Ok(cmd) = shared::CMDS.try_receive() {
            match cmd {
                shared::Cmd::Select(m) => app.debug_select(m),
                shared::Cmd::Page(p) => app.debug_page(p),
                shared::Cmd::View(lat, lon, zf) => app.debug_view(lat, lon, zf),
                shared::Cmd::Filter(c, on) => app.debug_filter(c, on),
                shared::Cmd::Rotate(r) => {
                    forced = r.is_some();
                    if let Some(r) = r.filter(|&r| r != app.rot) {
                        rotate(&mut display, &mut app, r);
                    }
                }
            }
        }
        if app.filter_changed {
            app.filter_changed = false;
            save_at = Some(Instant::now()); // write to flash once the switching has settled
            refresh_ships(&mut app);
        }
        if save_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) && !pressed {
            save_at = None;
            flash::request_filter_save(app.filter.0); // written on core 0
        }
        if last_refresh.elapsed() >= Duration::from_secs(2) && !pressed {
            last_refresh = Instant::now();
            refresh_ships(&mut app);
        }
        // while a finger is down, redraw at most every 60 ms (a full frame takes ~120 ms to send)
        if app.dirty && (!pressed || last_present.elapsed() >= Duration::from_millis(60)) {
            present(&mut app, &mut fonts, &mut display);
            last_present = Instant::now();
        }
        Delay::new().delay_millis(5);
    }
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


/// Turn the panel and the UI to rotation `r` (0..3).
fn rotate(display: &mut Display, app: &mut ui::App, r: u8) {
    let _ = display.set_orientation(orientation(r));
    app.set_rotation(r);
    shared::DIMS.store((app.w as u32) << 16 | app.h as u32, core::sync::atomic::Ordering::Relaxed);
    info!("rotation -> {r}");
    refresh_ships(app);
}

fn refresh_ships(app: &mut ui::App) {
    let guard = lock(&feed::SHIPS);
    if let Some(table) = guard.as_ref() {
        app.set_ships(table.iter_fresh(feed::now_us()));
    }
}

/// Draw the UI into the shared frame buffer and send it to the display.
fn present(app: &mut ui::App, fonts: &mut text::Fonts, display: &mut impl Blit) {
    let t = Instant::now();
    let mut frame = lock(&shared::FRAME); // shared with /screenshot
    let n = (app.w * app.h) as usize;
    app.draw(&mut frame[..n], fonts);
    let t_draw = t.elapsed().as_millis() as u32;
    display.blit(app.w as u16, app.h as u16, frame[..n].iter().map(|&p| Rgb565::from(RawU16::new(p))));
    crate::status::DRAW_MS.store(t_draw, core::sync::atomic::Ordering::Relaxed);
    crate::status::BLIT_MS.store(t.elapsed().as_millis() as u32 - t_draw, core::sync::atomic::Ordering::Relaxed);
    *lock(&shared::VIEW_JSON) = app.view_json();
    shared::FILTER_MASK.store(app.filter.0, core::sync::atomic::Ordering::Relaxed);
    info!("presented in {} ms", t.elapsed().as_millis());
}


const W: i32 = 320; // native (portrait) size
const H: i32 = 480;
