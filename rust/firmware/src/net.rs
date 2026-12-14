//! Wi-Fi station + embassy-net stack. `start` returns once the tasks are running; wait for `stack.wait_config_up()`.
use embassy_executor::Spawner;
use embassy_futures::select::{select, Either};
use embassy_net::{Runner, Stack, StackResources};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Timer};
use esp_radio::wifi::{sta::StationConfig, AuthenticationMethodConfig, Config, Interface, WifiController};
use log::{info, warn};
use static_cell::StaticCell;

const SSID: &str = env!("WIFI_SSID");
const PASS: &str = env!("WIFI_PASS");

/// Asked for before a deliberate reboot (OTA): leave the access point cleanly, so it does not keep a stale association and
/// refuse the next join (the ESP-IDF restart path does the same through its shutdown hooks).
pub static LEAVE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub static LEFT: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Join diagnostics for `GET /status`.
pub mod stats {
    use core::sync::atomic::AtomicU32;
    pub static ATTEMPTS: AtomicU32 = AtomicU32::new(0);
    /// seconds since boot when the last join succeeded (0 = never)
    pub static JOINED_S: AtomicU32 = AtomicU32::new(0);
    pub static LAST_FAIL: embassy_sync::blocking_mutex::Mutex<embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex, core::cell::RefCell<heapless::String<48>>> =
        embassy_sync::blocking_mutex::Mutex::new(core::cell::RefCell::new(heapless::String::new()));
}

static RESOURCES: StaticCell<StackResources<8>> = StaticCell::new();

pub fn start(spawner: Spawner, mut controller: WifiController<'static>, seed: u64) -> Stack<'static> {
    let config = Config::Station(
        StationConfig::default()
            .with_ssid(SSID.try_into().expect("ssid too long"))
            .with_authentication(AuthenticationMethodConfig::Wpa2Personal(PASS.try_into().expect("password too long"))),
    );
    controller.set_config(&config).expect("wifi config");
    let (stack, runner) = embassy_net::new(Interface::station(), embassy_net::Config::dhcpv4(Default::default()), RESOURCES.init(StackResources::new()), seed);
    spawner.spawn(wifi_task(controller).unwrap());
    spawner.spawn(net_task(runner).unwrap());
    stack
}

/// Keeps the station connected: reconnect with backoff 1, 2, 4 ... 30 s.
#[embassy_executor::task]
async fn wifi_task(mut controller: WifiController<'static>) {
    let mut failures = 0u32;
    loop {
        stats::ATTEMPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        match controller.connect_async().await {
            Ok(info) => {
                failures = 0;
                stats::JOINED_S.store((embassy_time::Instant::now().as_secs() as u32).max(1), core::sync::atomic::Ordering::Relaxed);
                info!("wifi connected to {:?}", info.ssid);
                match select(controller.wait_for_disconnect_async(), LEAVE.wait()).await {
                    Either::First(_) => warn!("wifi disconnected"),
                    Either::Second(()) => {
                        let _ = controller.disconnect_async().await;
                        LEFT.signal(());
                        core::future::pending::<()>().await; // stay disconnected until the reset
                    }
                }
            }
            Err(e) => {
                stats::LAST_FAIL.lock(|s| {
                    use core::fmt::Write;
                    let mut s = s.borrow_mut();
                    s.clear();
                    let _ = write!(s, "{:?}", e);
                });
                let delay = 1u64 << failures.min(5);
                failures += 1;
                warn!("wifi connect failed ({e:?}), retrying in {}s", delay.min(30));
                Timer::after(Duration::from_secs(delay.min(30))).await;
            }
        }
    }
}

#[embassy_executor::task]
async fn net_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}
