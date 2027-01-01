//! Eigene, parallele A2S_INFO-Abfrage.
//!
//! Steams Serverliste liefert DayZ mit etwa 60 Servern pro Sekunde, die
//! komplette Liste dauert so über zwei Minuten. Die Adressen kennen wir aber
//! schon vom letzten Lauf: Diese Abfrage schickt allen bekannten Servern über
//! einen einzigen UDP-Socket gleichzeitig ein A2S_INFO und hat die ganze
//! Liste in wenigen Sekunden aktuell. Steam ergänzt danach nur neue Server.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::dayz_rules::{parse_keywords, pretty_map};
use crate::steam::{Rules, ServerDto, EXP_APP_ID};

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

/// Einzelne Server direkt fragen. Wer nicht antwortet, fehlt.
pub async fn infos(addrs: Vec<SocketAddrV4>) -> Vec<ServerDto> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let o = out.clone();
    probe(addrs, move |b| {
        if let Ok(mut o) = o.lock() {
            o.extend(b);
        }
    })
    .await;
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *o)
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

const LIST_REQ: &[u8] = b"\xFF\xFF\xFF\xFFU";
const RULES_REQ: &[u8] = b"\xFF\xFF\xFF\xFFV";
/// Modlisten sind bis zu 5 KB groß, schneller ginge zu viel verloren.
const RULES_PER_TICK: usize = 25;
const LIST_TRIES: usize = 4;
const LIST_WAIT: Duration = Duration::from_millis(700);

/// Wie viele Spieler stehen auf der Spielerliste (A2S_PLAYER) der Server?
/// Wer nicht antwortet, fehlt im Ergebnis. Gedacht für einige hundert Adressen.
pub async fn player_lists(addrs: Vec<SocketAddrV4>) -> HashMap<SocketAddrV4, usize> {
    ask_all(addrs, LIST_REQ, PER_TICK, |_, data| parse_list_len(data)).await
}

/// Regeln (A2S_RULES) vieler Server auf einmal, darin steckt die Modliste.
/// Wer nicht antwortet, fehlt im Ergebnis.
pub async fn rules(addrs: Vec<SocketAddrV4>) -> HashMap<SocketAddrV4, Rules> {
    let mut parts = Parts::default();
    ask_all(addrs, RULES_REQ, RULES_PER_TICK, move |from, data| parse_rules(&parts.join(from, data)?)).await
}

/// Stellt allen Adressen dieselbe Frage und sammelt, was `read` daraus liest.
async fn ask_all<T>(
    addrs: Vec<SocketAddrV4>,
    req: &[u8],
    per_tick: usize,
    mut read: impl FnMut(SocketAddrV4, &[u8]) -> Option<T>,
) -> HashMap<SocketAddrV4, T> {
    let mut out = HashMap::new();
    let Ok(sock) = bind() else { return out };
    // Ohne gültige Challenge (hier -1) schickt der Server erst eine.
    let mut open: HashMap<SocketAddrV4, [u8; 4]> = addrs.into_iter().map(|a| (a, [0xff; 4])).collect();
    let ask = |a: SocketAddrV4, challenge: [u8; 4]| {
        let _ = sock.try_send_to(&[req, &challenge].concat(), SocketAddr::V4(a));
    };
    // DayZ schickt lange Modlisten in einem einzigen, von IP zerlegten Paket.
    let mut buf = vec![0u8; 64 * 1024];
    for _ in 0..LIST_TRIES {
        let todo: Vec<_> = open.iter().map(|(a, c)| (*a, *c)).collect();
        let mut chunks = todo.chunks(per_tick).peekable();
        // Zwischen den Paketen schon Antworten lesen, sonst läuft der Puffer voll.
        while let Some(part) = chunks.next() {
            part.iter().for_each(|(a, c)| ask(*a, *c));
            let pause = if chunks.peek().is_some() { CHUNK_PAUSE } else { LIST_WAIT };
            let until = tokio::time::Instant::now() + pause;
            while !open.is_empty() {
                let Ok(got) = tokio::time::timeout_at(until, sock.recv_from(&mut buf)).await else { break };
                // Fehler heißt unter Windows nur: Ein Port war zu. Weiter mit den übrigen.
                let Ok((n, SocketAddr::V4(from))) = got else { continue };
                let Some(challenge) = open.get_mut(&from) else { continue };
                let data = &buf[..n];
                if data.len() >= 9 && data[..5] == *b"\xFF\xFF\xFF\xFFA" {
                    challenge.copy_from_slice(&data[5..9]);
                    let c = *challenge;
                    ask(from, c);
                } else if let Some(v) = read(from, data) {
                    open.remove(&from);
                    out.insert(from, v);
                }
            }
        }
    }
    out
}

/// Setzt geteilte Antworten zusammen (Kopf: -2, Kennung, Anzahl, Nummer, Größe).
#[derive(Default)]
struct Parts(HashMap<(SocketAddrV4, [u8; 4]), Vec<Option<Vec<u8>>>>);

impl Parts {
    fn join(&mut self, from: SocketAddrV4, data: &[u8]) -> Option<Vec<u8>> {
        if data.get(..4)? != b"\xFE\xFF\xFF\xFF" {
            return Some(data.to_vec());
        }
        let id: [u8; 4] = data.get(4..8)?.try_into().ok()?;
        let (total, nr) = (*data.get(8)? as usize, *data.get(9)? as usize);
        let slots = self.0.entry((from, id)).or_insert_with(|| vec![None; total]);
        *slots.get_mut(nr)? = Some(data.get(12..)?.to_vec());
        if slots.iter().any(Option::is_none) {
            return None;
        }
        Some(self.0.remove(&(from, id))?.into_iter().flatten().flatten().collect())
    }
}

/// A2S_RULES-Antwort (0x45): Anzahl, dann Paare aus Name und Wert.
fn parse_rules(data: &[u8]) -> Option<Rules> {
    let body = data.strip_prefix(b"\xFF\xFF\xFF\xFFE")?;
    let count = u16::from_le_bytes(body.get(..2)?.try_into().ok()?) as usize;
    let mut words = body[2..].split(|b| *b == 0).map(<[u8]>::to_vec);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push((words.next()?, words.next()?));
    }
    Some(out)
}

/// Anzahl der Einträge einer A2S_PLAYER-Antwort. Lange Listen kommen geteilt,
/// dann steht die Anzahl im ersten Teil.
fn parse_list_len(data: &[u8]) -> Option<usize> {
    let body = match data.get(..4)? {
        [0xfe, 0xff, 0xff, 0xff] if data.get(9) == Some(&0) => data.get(12..)?,
        _ => data,
    };
    body.strip_prefix(b"\xFF\xFF\xFF\xFFD")?.first().map(|n| *n as usize)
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
    fn u32(&mut self) -> Option<u32> {
        let s = self.b.get(self.p..self.p + 4)?;
        self.p += 4;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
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

/// "1.30.164484" → 130164484, so wie Steam die Version in der Serverliste angibt.
/// 0 heißt unbekannt.
pub fn parse_version(v: &str) -> i32 {
    let mut n = v.trim().split('.').map(|p| p.parse::<i32>().ok().filter(|n| *n >= 0));
    let (Some(Some(major)), Some(Some(minor))) = (n.next(), n.next()) else { return 0 };
    let build = n.next().flatten().unwrap_or(0);
    if major > 20 || minor > 99 || build > 999_999 {
        return 0;
    }
    major * 100_000_000 + minor * 1_000_000 + build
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
    let bots = r.u8()? as i32;
    let _stype = r.u8()?;
    let _env = r.u8()?;
    let visibility = r.u8()?;
    let _vac = r.u8()?;
    let version = parse_version(&r.str()?);
    let mut game_port = from.port();
    let mut keywords = String::new();
    let mut exp = false;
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
        // Spielkennung: nur sie unterscheidet DayZ Experimental von DayZ
        if edf & 0x01 != 0 {
            exp = r.u32() == Some(EXP_APP_ID);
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
        bots: Some(bots),
        ping: ping.as_millis().clamp(1, 9999) as u32,
        password: visibility == 1,
        query_ping: None,
        version,
        exp,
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
    fn reads_player_list_length() {
        let whole = b"\xFF\xFF\xFF\xFFD\x02\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0";
        assert_eq!(parse_list_len(whole), Some(2));
        assert_eq!(parse_list_len(b"\xFF\xFF\xFF\xFFD\0"), Some(0));
        // geteilt: Kennung, 2 Teile, Teil 0 oder 1, Größe
        let first = [b"\xFE\xFF\xFF\xFF\x07\0\0\0\x02\0\xE0\x04".as_slice(), b"\xFF\xFF\xFF\xFFD\x7F\0"].concat();
        assert_eq!(parse_list_len(&first), Some(127));
        assert_eq!(parse_list_len(b"\xFE\xFF\xFF\xFF\x07\0\0\0\x02\x01\xE0\x04rest of the list"), None);
        // Challenge, Müll und zu kurze Pakete
        for bad in [b"\xFF\xFF\xFF\xFFA\x01\x02\x03\x04".as_slice(), b"", b"\xFF\xFF", b"\xFF\xFF\xFF\xFFD", b"\xFE\xFF\xFF\xFF\x07\0\0\0\x01\0"] {
            assert_eq!(parse_list_len(bad), None);
        }
    }

    #[test]
    fn reads_versions() {
        assert_eq!(parse_version("1.30.164484"), 130164484);
        assert_eq!(parse_version("1.9.4"), 109000004);
        for bad in ["", "abc", "1", "-1.2.3", "99.1.1", "1.100.0"] {
            assert_eq!(parse_version(bad), 0, "{bad}");
        }
    }

    #[test]
    fn reads_rules_whole_and_split() {
        let whole = b"\xFF\xFF\xFF\xFFE\x02\0island\0enoch\0\x01\x01\0\x02\x03\0".to_vec();
        let want: Rules = vec![(b"island".to_vec(), b"enoch".to_vec()), (vec![1, 1], vec![2, 3])];
        assert_eq!(parse_rules(&whole), Some(want.clone()));
        // abgeschnitten, andere Antwort, leer
        for bad in [&whole[..20], b"\xFF\xFF\xFF\xFFD\x02\0".as_slice(), b""] {
            assert_eq!(parse_rules(bad), None);
        }
        let a: SocketAddrV4 = "1.2.3.4:27016".parse().unwrap();
        let part = |nr: u8, body: &[u8]| [b"\xFE\xFF\xFF\xFF\x07\0\0\0\x02".as_slice(), &[nr, 0xe0, 0x04], body].concat();
        let mut p = Parts::default();
        assert_eq!(p.join(a, &part(1, &whole[10..])), None);
        let joined = p.join(a, &part(0, &whole[..10])).unwrap();
        assert_eq!(parse_rules(&joined), Some(want));
        // Nummer außerhalb der angekündigten Anzahl
        assert_eq!(p.join(a, &part(9, b"x")), None);
    }

    /// Ein Server mit Challenge, einer ohne, einer schweigt.
    #[tokio::test]
    async fn asks_for_player_lists() {
        async fn fake(challenge: bool, n: u8) -> SocketAddrV4 {
            let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let SocketAddr::V4(a) = s.local_addr().unwrap() else { unreachable!() };
            tokio::spawn(async move {
                let mut b = [0u8; 64];
                while let Ok((len, from)) = s.recv_from(&mut b).await {
                    assert_eq!(&b[..5], LIST_REQ);
                    let known = !challenge || &b[5..len] == b"abcd";
                    let reply = if known { [b"\xFF\xFF\xFF\xFFD".as_slice(), &[n]].concat() } else { b"\xFF\xFF\xFF\xFFAabcd".to_vec() };
                    s.send_to(&reply, from).await.unwrap();
                }
            });
            a
        }
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(c) = silent.local_addr().unwrap() else { unreachable!() };
        let (a, b) = (fake(true, 74).await, fake(false, 0).await);
        assert_eq!(player_lists(vec![a, b, c]).await, HashMap::from([(a, 74), (b, 0)]));
    }

    #[test]
    fn parses_dayz_info() {
        let mut d = vec![0xff, 0xff, 0xff, 0xff, 0x49, 17];
        for s in ["My Server", "chernarusplus", "dayz", "DayZ"] {
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        }
        d.extend_from_slice(&221100u32.to_le_bytes()[..2]);
        d.extend_from_slice(&[42, 60, 7, b'd', b'w', 1, 1]);
        d.extend_from_slice(b"1.28.161464\0");
        d.push(0x80 | 0x20 | 0x01);
        d.extend_from_slice(&2302u16.to_le_bytes());
        d.extend_from_slice(b"battleye,no3rd,lqs4,12:30\0");
        let mut x = d.clone();
        d.extend_from_slice(&221100u64.to_le_bytes());
        x.extend_from_slice(&1024020u64.to_le_bytes());
        let read = |d: &[u8]| parse_info(d, "1.2.3.4:27016".parse().unwrap(), Duration::from_millis(33)).unwrap();
        assert!(read(&x).exp);
        let s = read(&d);
        assert!(!s.exp);
        assert_eq!(s.version, 128161464);
        assert_eq!(s.key, "1.2.3.4:27016");
        assert_eq!(s.game_port, 2302);
        assert_eq!((s.players, s.max_players, s.bots, s.ping), (42, 60, Some(7), 33));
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
