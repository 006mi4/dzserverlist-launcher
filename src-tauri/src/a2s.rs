//! Eigene, parallele A2S_INFO-Abfrage.
//!
//! Steams Serverliste liefert DayZ mit etwa 60 Servern pro Sekunde, die
//! komplette Liste dauert so über zwei Minuten. Die Adressen kennen wir aber
//! schon vom letzten Lauf: Diese Abfrage schickt allen bekannten Servern über
//! einen einzigen UDP-Socket gleichzeitig ein A2S_INFO und hat die ganze
//! Liste in wenigen Sekunden aktuell. Steam ergänzt danach nur neue Server.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::dayz_rules::{parse_keywords, pretty_map};
use crate::steam::ServerDto;

const REQ: &[u8] = b"\xFF\xFF\xFF\xFFTSource Engine Query\0";
/// Gesendet wird in Takten von 20 ms, höchstens 150 Anfragen pro Takt
/// (7 500 pro Sekunde), reihum über die IPs verteilt.
///
/// Gemessen: Rund ein Viertel der Server beantwortet die erste Anfrage nicht,
/// die zweite aber schon, unabhängig vom Tempo und von der Größe des Hosters
/// (vermutlich Schutzfilter vor dem Server). Deshalb bekommt jeder Server
/// 0,4 s nach der Anfrage ohne Antwort sofort eine neue, bis zu dreimal,
/// parallel zu den ersten Anfragen der übrigen.
const PER_TICK: usize = 150;
const CHUNK_PAUSE: Duration = Duration::from_millis(20);
const RETRY_AFTER: Duration = Duration::from_millis(400);
const MAX_TRIES: u8 = 3;
/// So lange wird nach dem letzten gesendeten Paket noch auf Antworten gewartet.
const TAIL: Duration = Duration::from_millis(900);

/// Verteilt die Adressen reihum über die IPs.
struct Sched {
    groups: Vec<VecDeque<SocketAddrV4>>,
    left: usize,
    /// Hier fängt der nächste Takt an: so kommt jede IP gleich oft dran.
    cursor: usize,
}

impl Sched {
    fn new(addrs: impl IntoIterator<Item = SocketAddrV4>) -> Self {
        let mut by_ip: HashMap<std::net::Ipv4Addr, VecDeque<SocketAddrV4>> = HashMap::new();
        let mut left = 0;
        for a in addrs {
            by_ip.entry(*a.ip()).or_default().push_back(a);
            left += 1;
        }
        // Innerhalb einer Gruppe bleibt die Reihenfolge des Aufrufers.
        let mut groups: Vec<_> = by_ip.into_values().collect();
        groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
        Sched { groups, left, cursor: 0 }
    }

    /// Bis zu `cap` Adressen, je IP eine und dann wieder von vorn, so dass
    /// aufeinanderfolgende Pakete möglichst an verschiedene IPs gehen.
    fn tick(&mut self, cap: usize) -> Vec<SocketAddrV4> {
        let mut out = Vec::with_capacity(cap);
        while out.len() < cap && !self.groups.is_empty() {
            if self.cursor >= self.groups.len() {
                self.cursor = 0;
            }
            let g = &mut self.groups[self.cursor];
            if let Some(a) = g.pop_front() {
                out.push(a);
            }
            if g.is_empty() {
                self.groups.swap_remove(self.cursor);
            } else {
                self.cursor += 1;
            }
        }
        self.left -= out.len();
        out
    }
}

struct Pending {
    sent: Instant,
    tries: u8,
}

pub struct ProbeResult {
    pub answered: usize,
    /// Adressen, die auf keine der Anfragen geantwortet haben
    pub dead: Vec<SocketAddrV4>,
}

/// Fragt alle Adressen ab. `on_batch` bekommt die Antworten paketweise
/// (höchstens alle 150 ms).
pub async fn probe(addrs: Vec<SocketAddrV4>, on_batch: impl Fn(Vec<ServerDto>) + Send + Clone) -> ProbeResult {
    let Ok(sock) = bind() else {
        return ProbeResult { answered: 0, dead: Vec::new() };
    };
    let t0 = Instant::now();
    let total = addrs.len();
    let mut queue = Sched::new(addrs);
    let mut retry: VecDeque<(Instant, SocketAddrV4)> = VecDeque::new();
    let mut pending: HashMap<SocketAddrV4, Pending> = HashMap::with_capacity(total);
    let mut answered = 0usize;
    let mut out: Vec<ServerDto> = Vec::new();
    let mut last_flush = Instant::now();
    let mut buf = [0u8; 1400];
    let mut next_send = Instant::now();
    let mut last_send = Instant::now();
    let mut logged_first_pass = false;

    loop {
        // Windows weckt nur etwa alle 15,6 ms: verpasste Takte nachholen.
        while Instant::now() >= next_send && (queue.left > 0 || !retry.is_empty()) {
            let now = Instant::now();
            let mut budget = PER_TICK;
            // Fällige Nachfragen zuerst
            while budget > 0 && retry.front().is_some_and(|(due, _)| *due <= now) {
                let (_, a) = retry.pop_front().unwrap();
                if let Some(p) = pending.get_mut(&a) {
                    let _ = sock.try_send_to(REQ, SocketAddr::V4(a));
                    p.sent = now;
                    p.tries += 1;
                    if p.tries < MAX_TRIES {
                        retry.push_back((now + RETRY_AFTER, a));
                    }
                    budget -= 1;
                    last_send = now;
                }
            }
            for a in queue.tick(budget) {
                let _ = sock.try_send_to(REQ, SocketAddr::V4(a));
                pending.insert(a, Pending { sent: now, tries: 1 });
                retry.push_back((now + RETRY_AFTER, a));
                last_send = now;
            }
            next_send += CHUNK_PAUSE;
            if queue.left == 0 && !logged_first_pass {
                logged_first_pass = true;
                crate::perf(&format!("a2s first pass of {total} sent after {:?}, {answered} answered", t0.elapsed()));
            }
        }

        let busy = queue.left > 0 || !retry.is_empty();
        let wait = if busy { CHUNK_PAUSE } else { Duration::from_millis(50) };
        if let Ok(Ok((n, SocketAddr::V4(from)))) = tokio::time::timeout(wait, sock.recv_from(&mut buf)).await {
            let data = &buf[..n];
            if data.len() >= 9 && data[..4] == [0xff; 4] && data[4] == 0x41 {
                // Challenge: Anfrage mit den 4 Bytes wiederholen. Der Ping zählt ab hier.
                if let Some(p) = pending.get_mut(&from) {
                    let mut req = REQ.to_vec();
                    req.extend_from_slice(&data[5..9]);
                    let _ = sock.try_send_to(&req, SocketAddr::V4(from));
                    p.sent = Instant::now();
                }
            } else if let Some(p) = pending.remove(&from) {
                if let Some(s) = parse_info(data, from, p.sent.elapsed()) {
                    out.push(s);
                    answered += 1;
                }
            }
        }

        if !out.is_empty() && last_flush.elapsed() > Duration::from_millis(150) {
            on_batch(std::mem::take(&mut out));
            last_flush = Instant::now();
        }
        let busy = queue.left > 0 || !retry.is_empty();
        if pending.is_empty() && queue.left == 0 || (!busy && last_send.elapsed() > TAIL) {
            break;
        }
    }
    if !out.is_empty() {
        on_batch(out);
    }
    crate::perf(&format!("a2s done after {:?}: {answered} of {total}", t0.elapsed()));
    ProbeResult { answered, dead: pending.into_keys().collect() }
}

fn bind() -> std::io::Result<UdpSocket> {
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
    // Großer Empfangspuffer: tausende Antworten kommen fast gleichzeitig.
    let _ = s.set_recv_buffer_size(8 * 1024 * 1024);
    s.set_nonblocking(true)?;
    s.bind(&"0.0.0.0:0".parse::<SocketAddr>().unwrap().into())?;
    UdpSocket::from_std(s.into())
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> R<'a> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        let s = self.b.get(self.p..self.p + 2)?;
        self.p += 2;
        Some(u16::from_le_bytes([s[0], s[1]]))
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(())
    }
    fn str(&mut self) -> Option<String> {
        let rest = self.b.get(self.p..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        let s = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.p += end + 1;
        Some(s)
    }
}

/// A2S_INFO-Antwort (0x49) lesen.
pub fn parse_info(data: &[u8], from: SocketAddrV4, ping: Duration) -> Option<ServerDto> {
    if data.len() < 6 || data[..4] != [0xff; 4] || data[4] != 0x49 {
        return None;
    }
    let mut r = R { b: data, p: 5 };
    let _protocol = r.u8()?;
    let name = r.str()?;
    let map = r.str()?;
    let _folder = r.str()?;
    let _game = r.str()?;
    let _appid = r.u16()?;
    let players = r.u8()? as i32;
    let max_players = r.u8()? as i32;
    let _bots = r.u8()?;
    let _stype = r.u8()?;
    let _env = r.u8()?;
    let visibility = r.u8()?;
    let _vac = r.u8()?;
    let _version = r.str()?;
    let mut game_port = from.port();
    let mut keywords = String::new();
    if let Some(edf) = r.u8() {
        if edf & 0x80 != 0 {
            game_port = r.u16()?;
        }
        if edf & 0x10 != 0 {
            r.skip(8)?;
        }
        if edf & 0x40 != 0 {
            r.u16()?;
            r.str()?;
        }
        if edf & 0x20 != 0 {
            keywords = r.str()?;
        }
    }
    let ip = from.ip().to_string();
    Some(ServerDto {
        key: format!("{}:{}", ip, from.port()),
        ip,
        query_port: from.port(),
        game_port,
        name: name.trim().to_string(),
        map: pretty_map(&map),
        raw_map: map,
        players,
        max_players,
        ping: ping.as_millis().clamp(1, 9999) as u32,
        password: visibility == 1,
        version: 0,
        kw: parse_keywords(&keywords),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_over_ips() {
        let a: Vec<SocketAddrV4> = (0..12)
            .map(|i| SocketAddrV4::new(if i < 10 { [1, 1, 1, 1] } else { [2, 2, 2, 2] }.into(), 27000 + i))
            .collect();
        let mut s = Sched::new(a);
        // abwechselnd: die ersten vier Pakete gehen an beide IPs
        let t1 = s.tick(4);
        assert_eq!(t1.iter().filter(|x| x.ip().octets()[0] == 2).count(), 2);
        assert_eq!(s.tick(150).len(), 8);
        assert_eq!(s.left, 0);
        assert!(s.tick(150).is_empty());
    }

    #[test]
    fn small_hosts_are_not_starved() {
        // 400 IPs: zwei große mit je 1000 Servern, 398 kleine mit je 2
        let mut a = Vec::new();
        for ip in 0..400u32 {
            let n = if ip < 2 { 1000 } else { 2 };
            for port in 0..n {
                a.push(SocketAddrV4::new((0x0a00_0000 + ip).into(), 20000 + port as u16));
            }
        }
        let mut s = Sched::new(a);
        let mut ticks = 0;
        // alle kleinen Hosts müssen nach wenigen Takten durch sein
        while s.groups.len() > 2 {
            s.tick(150);
            ticks += 1;
        }
        assert!(ticks <= 8, "kleine Hosts brauchten {ticks} Takte");
        // danach läuft die volle Rate weiter, auch wenn nur noch zwei IPs übrig sind
        assert_eq!(s.tick(150).len(), 150);
    }

    #[test]
    fn parses_dayz_info() {
        let mut d = vec![0xff, 0xff, 0xff, 0xff, 0x49, 17];
        for s in ["My Server", "chernarusplus", "dayz", "DayZ"] {
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        }
        d.extend_from_slice(&221100u32.to_le_bytes()[..2]);
        d.extend_from_slice(&[42, 60, 0, b'd', b'w', 1, 1]);
        d.extend_from_slice(b"1.28.161464\0");
        d.push(0x80 | 0x20);
        d.extend_from_slice(&2302u16.to_le_bytes());
        d.extend_from_slice(b"battleye,no3rd,lqs4,12:30\0");
        let s = parse_info(&d, "1.2.3.4:27016".parse().unwrap(), Duration::from_millis(33)).unwrap();
        assert_eq!(s.key, "1.2.3.4:27016");
        assert_eq!(s.game_port, 2302);
        assert_eq!((s.players, s.max_players, s.ping), (42, 60, 33));
        assert_eq!(s.map, "Chernarus");
        assert!(s.password && s.kw.first_person && s.kw.battleye);
        assert_eq!(s.kw.queue, Some(4));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// cargo test a2s::live -- --ignored --nocapture
    /// Fragt die zwischengespeicherte Liste ab und die Ausfälle danach noch einmal einzeln.
    #[test]
    #[ignore]
    fn dead_are_really_dead() {
        let path = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("com.dzserverlist.launcher").join("servers.json");
        let list: Vec<ServerDto> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let addrs: Vec<SocketAddrV4> = list.iter().filter_map(|s| format!("{}:{}", s.ip, s.query_port).parse().ok()).collect();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let t = Instant::now();
        let r1 = rt.block_on(probe(addrs.clone(), |_| {}));
        println!("fast: {} of {} in {:?}, dead {}", r1.answered, addrs.len(), t.elapsed(), r1.dead.len());
        let t = Instant::now();
        let r2 = rt.block_on(probe(r1.dead.clone(), |_| {}));
        println!("dead again: {} of {} answered in {:?}", r2.answered, r1.dead.len(), t.elapsed());
    }
}
