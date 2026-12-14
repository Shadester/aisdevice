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
    /// seconds since boot when DHCP gave an address (0 = not yet)
    pub static IP_S: AtomicU32 = AtomicU32::new(0);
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
                    let clean: heapless::String<48> = s.chars().map(|c| if c == '"' { '\'' } else { c }).collect();
                    *s = clean;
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

// ---- mDNS: answer A queries for aisdevice.local, so tools can use the name instead of the DHCP address ----

const MDNS_NAME: &[&[u8]] = &[b"aisdevice", b"local"];

/// Reads a DNS name at `pos` (no compression: questions in mDNS queries are written in full) and compares it with
/// `MDNS_NAME`. Returns the position after the name and whether it matched.
fn read_name(msg: &[u8], mut pos: usize) -> Option<(usize, bool)> {
    let mut matched = true;
    let mut label = 0;
    loop {
        let len = *msg.get(pos)? as usize;
        if len & 0xc0 != 0 {
            return Some((pos + 2, false)); // a compressed name: not one of ours
        }
        pos += 1;
        if len == 0 {
            return Some((pos, matched && label == MDNS_NAME.len()));
        }
        let text = msg.get(pos..pos + len)?;
        matched &= MDNS_NAME.get(label).is_some_and(|l| l.eq_ignore_ascii_case(text));
        label += 1;
        pos += len;
    }
}

/// The answer to send for one query packet, if it asks for our A record.
fn mdns_answer(query: &[u8], ip: [u8; 4], out: &mut [u8; 64]) -> Option<usize> {
    if query.len() < 12 || query[2] & 0x80 != 0 {
        return None; // too short, or a response
    }
    let questions = u16::from_be_bytes([query[4], query[5]]);
    let mut pos = 12;
    let mut wanted = false;
    for _ in 0..questions {
        let (next, ours) = read_name(query, pos)?;
        let qtype = u16::from_be_bytes([*query.get(next)?, *query.get(next + 1)?]);
        pos = next + 4;
        wanted |= ours && (qtype == 1 || qtype == 255); // A or ANY
    }
    if !wanted {
        return None;
    }
    let mut n = 0;
    let mut put = |b: &[u8]| {
        out[n..n + b.len()].copy_from_slice(b);
        n += b.len();
    };
    put(&[0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0]); // id 0, authoritative response, 1 answer
    for l in MDNS_NAME {
        put(&[l.len() as u8]);
        put(l);
    }
    put(&[0, 0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4]); // A, cache-flush + IN, TTL 120 s, 4 bytes
    put(&ip);
    Some(n)
}

#[embassy_executor::task]
pub async fn mdns_task(stack: Stack<'static>) {
    use embassy_net::udp::{PacketMetadata, UdpSocket};
    use embassy_net::{IpAddress, IpEndpoint, Ipv4Address};
    stack.wait_config_up().await;
    let Some(cfg) = stack.config_v4() else { return };
    stats::IP_S.store((embassy_time::Instant::now().as_secs() as u32).max(1), core::sync::atomic::Ordering::Relaxed);
    let ip = cfg.address.address().octets();
    let group = Ipv4Address::new(224, 0, 0, 251);
    if stack.join_multicast_group(group).is_err() {
        warn!("mdns: cannot join the multicast group");
        return;
    }
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 4], [PacketMetadata::EMPTY; 4]);
    let (mut rx, mut tx) = ([0u8; 512], [0u8; 128]);
    let mut sock = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    if sock.bind(5353).is_err() {
        warn!("mdns: cannot bind port 5353");
        return;
    }
    info!("mdns: answering aisdevice.local");
    let mut buf = [0u8; 512];
    let mut out = [0u8; 64];
    loop {
        let Ok((n, meta)) = sock.recv_from(&mut buf).await else { continue };
        if let Some(len) = mdns_answer(&buf[..n], ip, &mut out) {
            // queries from port 5353 get the multicast answer; one-shot queries (e.g. dig -p 5353) a direct one
            let to = if meta.endpoint.port == 5353 { IpEndpoint::new(IpAddress::Ipv4(group), 5353) } else { meta.endpoint };
            let _ = sock.send_to(&out[..len], to).await;
        }
    }
}
