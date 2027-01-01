//! Laufzeit bis zur IP eines Servers (ICMP-Echo, das normale "ping").
//!
//! Der Ping in der Serverliste ist die Antwortzeit der Serverabfrage (A2S).
//! Manche Hoster beantworten diese Abfrage aus einem Zwischenspeicher in der
//! Nähe des Spielers. Gemessen am 01.01.2027: "Ground Zero US2" steht in den
//! USA und antwortet in 5 ms, bis zur IP sind es 100 ms. Deshalb misst der
//! Launcher zusätzlich die Laufzeit und zeigt den höheren Wert, wenn er
//! deutlich darüber liegt (`honest`).

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const WORKERS: usize = 64;
const TIMEOUT_MS: u32 = 800;

/// Passt die Antwortzeit der Abfrage nicht zur Laufzeit bis zur IP? Kleine
/// Unterschiede sind normal, weil beide Messungen schwanken.
pub fn cached_reply(query_ms: u32, route_ms: u32) -> bool {
    query_ms > 0 && route_ms >= query_ms + 15 && route_ms * 2 >= query_ms * 3
}

/// Misst alle IPs, 64 gleichzeitig. Jede kommt mit der schnellsten Antwortzeit
/// ihrer Server. Passt die erste Messung nicht dazu, zählt das Minimum aus
/// dreien, damit ein einzelner Ausreißer keinen Ping verfälscht.
/// None: Die IP beantwortet kein ICMP. Blockiert, bis alle fertig sind.
pub fn measure(ips: &[(Ipv4Addr, u32)], on_result: impl Fn(Ipv4Addr, Option<u32>) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(ips.len()) {
            let _ = std::thread::Builder::new().stack_size(128 * 1024).spawn_scoped(s, || {
                let Some(sock) = Icmp::open() else { return };
                while let Some((ip, query_ms)) = ips.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut best = sock.echo(*ip);
                    if best.is_some_and(|b| cached_reply(*query_ms, b)) {
                        for _ in 0..2 {
                            best = [best, sock.echo(*ip)].into_iter().flatten().min();
                        }
                    }
                    on_result(*ip, best);
                }
            });
        }
    });
}

/// Wie `measure`, sammelt aber und gibt alles auf einmal zurück (für Tests).
#[allow(dead_code)]
pub fn measure_all(ips: &[(Ipv4Addr, u32)]) -> Vec<(Ipv4Addr, Option<u32>)> {
    let out = Mutex::new(Vec::new());
    measure(ips, |ip, ms| {
        if let Ok(mut o) = out.lock() {
            o.push((ip, ms));
        }
    });
    out.into_inner().unwrap_or_default()
}

#[cfg(windows)]
struct Icmp(isize);

#[cfg(windows)]
#[link(name = "iphlpapi")]
extern "system" {
    fn IcmpCreateFile() -> isize;
    fn IcmpCloseHandle(h: isize) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn IcmpSendEcho(
        h: isize,
        dest: u32,
        data: *const u8,
        size: u16,
        options: *const u8,
        reply: *mut u8,
        reply_size: u32,
        timeout: u32,
    ) -> u32;
}

#[cfg(windows)]
impl Icmp {
    fn open() -> Option<Self> {
        let h = unsafe { IcmpCreateFile() };
        (h != 0 && h != -1).then_some(Icmp(h))
    }

    fn echo(&self, ip: Ipv4Addr) -> Option<u32> {
        let data = [0u8; 32];
        // ICMP_ECHO_REPLY: Adresse, Status, Laufzeit (je u32), dann Daten.
        // u64 sorgt für die Ausrichtung, die Windows verlangt.
        let mut reply = [0u64; 32];
        let n = unsafe {
            IcmpSendEcho(
                self.0,
                u32::from_ne_bytes(ip.octets()),
                data.as_ptr(),
                data.len() as u16,
                std::ptr::null(),
                reply.as_mut_ptr().cast(),
                std::mem::size_of_val(&reply) as u32,
                TIMEOUT_MS,
            )
        };
        let status = (reply[0] >> 32) as u32;
        let ms = reply[1] as u32;
        (n > 0 && status == 0).then_some(ms.max(1))
    }
}

#[cfg(windows)]
impl Drop for Icmp {
    fn drop(&mut self) {
        unsafe { IcmpCloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct Icmp;

#[cfg(not(windows))]
impl Icmp {
    fn open() -> Option<Self> {
        None
    }
    fn echo(&self, _: Ipv4Addr) -> Option<u32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clear_gaps_count() {
        assert!(cached_reply(5, 100));
        assert!(cached_reply(20, 35));
        // Schwankung, nicht Zwischenspeicher
        assert!(!cached_reply(20, 34));
        assert!(!cached_reply(100, 120));
        assert!(!cached_reply(259, 246));
        // Noch keine Antwortzeit bekannt
        assert!(!cached_reply(0, 100));
    }

    #[cfg(windows)]
    #[test]
    fn localhost_answers() {
        let got = measure_all(&[(Ipv4Addr::LOCALHOST, 1)]);
        assert_eq!(got.len(), 1);
        assert!(got[0].1.is_some_and(|ms| ms < 50), "{got:?}");
    }
}
