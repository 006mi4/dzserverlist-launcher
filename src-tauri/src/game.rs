//! Was macht DayZ gerade? Startet, verbindet sich, läuft auf einem Server.
//!
//! DayZ meldet seinen Fortschritt nirgends, schreibt aber ein Skript-Log
//! (%LOCALAPPDATA%\DayZ\script_*.log) mit immer gleichen Marken:
//!
//! 1. Das Log entsteht, sobald die Engine und die Mod-Pakete geladen sind.
//! 2. "Module: World;" steht darin, sobald die Skripte übersetzt sind. Danach
//!    verbindet sich DayZ und lädt die Karte.
//! 3. "Creating Mission: mpmissions\__cur_mp…" heißt: auf dem Server.
//!    Jede andere Mission (intro) ist das Hauptmenü.
//!
//! 4. "~DayZGame()" steht am Schluss, wenn DayZ sich normal beendet.
//!
//! Aus 3 und 4 ergeben sich die Besuche auf Servern für die Spielzeit
//! (playtime.rs).
//!
//! Zwischen den Marken läuft der Balken nach der Zeit, die derselbe Abschnitt
//! beim letzten Start auf diesem PC gebraucht hat.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Sekunden je Abschnitt (Engine, Skripte, Verbinden), solange nichts gemessen ist
pub const DEFAULT_TIMES: [u32; 3] = [35, 28, 40];
/// So lange darf es dauern, bis der DayZ-Prozess auftaucht (BattlEye-Update)
const NO_START: Duration = Duration::from_secs(120);
/// DayZ gilt erst als beendet, wenn der Prozess so lange fehlt
const GONE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServerRef {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
}

/// Serveradresse: ip, gamePort, queryPort. Unbekannte Ports sind 0.
pub type Addr = (std::net::Ipv4Addr, u16, u16);

/// Ein Besuch auf einem Server, `end` fehlt, solange er läuft
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Visit {
    pub start: SystemTime,
    pub end: Option<SystemTime>,
}

/// Das laufende Spiel für die Spielzeit
#[derive(Debug, Clone)]
pub struct Track {
    /// Ohne Log ist nur bekannt, dass gerade auf einem Server gespielt wird
    pub log: Option<PathBuf>,
    pub visits: Vec<Visit>,
    /// Server des ersten Besuchs, wenn DayZ ohne Umweg dort ankam:
    /// vom Launcher gestartet oder aus der Kommandozeile
    pub launched: Option<ServerRef>,
    pub target: Option<Addr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    /// Engine und Skripte laden
    Starting,
    /// Verbinden (auch Warteschlange) und Karte laden
    Joining,
    Playing,
    Menu,
    /// DayZ läuft, mehr ist nicht bekannt (kein Log gefunden)
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Ended {
    /// Der Prozess ist nie aufgetaucht
    NoStart,
    /// Beendet, bevor der Server erreicht war
    Early,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameState {
    pub phase: Phase,
    /// 0 bis 99 beim Starten, sonst 100
    pub pct: u8,
    pub server: Option<ServerRef>,
    /// Unix-Sekunden, seit wann auf dem Server
    pub since: Option<u64>,
    pub ended: Option<Ended>,
}

impl GameState {
    pub fn idle(ended: Option<Ended>) -> Self {
        GameState { phase: Phase::Idle, pct: 0, server: None, since: None, ended }
    }
}

/// Vom Launcher ausgelöster Start
#[derive(Debug, Clone)]
pub struct Launch {
    pub server: ServerRef,
    pub at: SystemTime,
}

/// Gemeinsamer Stand für Befehle und Überwachung
pub struct Shared {
    pub launch: Mutex<Option<Launch>>,
    pub state: Mutex<GameState>,
}

impl Default for Shared {
    fn default() -> Self {
        Shared { launch: Mutex::new(None), state: Mutex::new(GameState::idle(None)) }
    }
}

/* ------------------------------------------------------------------ Log */

#[derive(Debug, Clone, Copy, PartialEq)]
struct Mission {
    online: bool,
    /// Sekunden nach der ersten Logzeile
    at: u32,
}

/// Liest das Skript-Log fortlaufend und merkt sich die Marken.
#[derive(Debug, Default)]
struct Marks {
    first: Option<u32>,
    world: Option<u32>,
    mission: Option<Mission>,
    /// Erste Mission überhaupt: nur sie gehört sicher zum Startziel
    initial: Option<Mission>,
    /// Besuche auf Servern: Anfang und Ende
    visits: Vec<(u32, Option<u32>)>,
    /// Letzte Uhrzeit und wie oft es seitdem Mitternacht war
    prev: u32,
    days: u32,
}

/// "00:31:08.267 SCRIPT …" oder " 0:31:08.267 …": Sekunden seit Mitternacht
fn clock(line: &str) -> Option<u32> {
    let mut p = line.trim_start().splitn(3, ':');
    let h: u32 = p.next()?.parse().ok()?;
    let m: u32 = p.next()?.parse().ok()?;
    let s: u32 = p.next()?.get(..2)?.parse().ok()?;
    (h < 24 && m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)
}

impl Marks {
    fn leave(&mut self, at: u32) {
        if let Some((start, end @ None)) = self.visits.last_mut() {
            *end = Some(at.max(*start));
        }
    }

    fn line(&mut self, line: &str) {
        let Some(t) = clock(line) else { return };
        let first = *self.first.get_or_insert(t);
        // Über Mitternacht hinweg. Ein kleiner Sprung zurück ist die Uhr (Winterzeit).
        if t + 43200 < self.prev {
            self.days += 1;
        }
        self.prev = t;
        let at = (self.days * 86400 + t).saturating_sub(first);
        let Some((_, rest)) = line.split_once(" SCRIPT ") else { return };
        let Some(text) = rest.trim_start().strip_prefix(':').map(str::trim) else { return };
        if text.starts_with("Module: World;") {
            self.world.get_or_insert(at);
        } else if let Some(path) = text.strip_prefix("Creating Mission:") {
            let m = Mission { online: path.to_ascii_lowercase().contains("__cur_mp"), at };
            self.initial.get_or_insert(m);
            self.mission = Some(m);
            self.leave(at);
            if m.online {
                self.visits.push((at, None));
            }
        } else if text.starts_with("~DayZGame()") {
            self.leave(at);
        }
    }
}

struct LogReader {
    path: PathBuf,
    born: SystemTime,
    pos: u64,
    rest: Vec<u8>,
    marks: Marks,
}

impl LogReader {
    fn open(path: PathBuf, born: SystemTime) -> Self {
        LogReader { path, born, pos: 0, rest: Vec::new(), marks: Marks::default() }
    }

    /// Neue Zeilen lesen; eine angefangene Zeile bleibt für das nächste Mal liegen.
    fn poll(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return };
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return;
        }
        let Ok(n) = f.read_to_end(&mut self.rest) else { return };
        self.pos += n as u64;
        let Some(end) = self.rest.iter().rposition(|&b| b == b'\n') else { return };
        let done: Vec<u8> = self.rest.drain(..=end).collect();
        for l in String::from_utf8_lossy(&done).lines() {
            self.marks.line(l);
        }
    }

    fn at(&self, secs: u32) -> SystemTime {
        self.born + Duration::from_secs(secs as u64)
    }

    fn visits(&self) -> Vec<Visit> {
        self.marks.visits.iter().map(|&(a, b)| Visit { start: self.at(a), end: b.map(|b| self.at(b)) }).collect()
    }
}

/// Alle Besuche aus einem abgeschlossenen Log
pub fn read_visits(path: &Path) -> Vec<Visit> {
    let Some(born) = std::fs::metadata(path).and_then(|m| m.created()).ok() else { return Vec::new() };
    let mut r = LogReader::open(path.to_path_buf(), born);
    r.poll();
    r.visits()
}

/// Zuletzt besuchter Server aus dem DayZ-Profil. DayZ schreibt ihn beim
/// Beenden; er gilt nur, wenn das zur selben Zeit war wie das Ende des Logs.
pub fn last_server(docs: &Path, log_end: SystemTime) -> Option<(Addr, Option<String>)> {
    let near = |t: SystemTime| t.duration_since(log_end).or_else(|e| Ok::<_, ()>(e.duration())).is_ok_and(|d| d.as_secs() <= 60);
    let mut dirs = vec![docs.join("DayZ")];
    dirs.extend(std::fs::read_dir(docs.join("DayZ Other Profiles")).into_iter().flatten().flatten().map(|e| e.path()));
    dirs.iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.file_name().to_string_lossy().ends_with("_settings.DayZProfile"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| near(*t))
        .max_by_key(|(t, _)| *t)
        .and_then(|(_, p)| parse_profile(&String::from_utf8_lossy(&std::fs::read(p).ok()?)))
}

/// lastMPServer="1.2.3.4:150863872": der Port steht in den oberen 16 Bit.
fn parse_profile(text: &str) -> Option<(Addr, Option<String>)> {
    let value = |key: &str| {
        text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix("=\"")?.strip_suffix("\";").map(str::to_string))
    };
    let addr = value("lastMPServer")?;
    let (ip, port) = addr.split_once(':')?;
    let port: u32 = port.parse().ok()?;
    let port = u16::try_from(port).unwrap_or((port >> 16) as u16);
    Some(((ip.parse().ok()?, port, 0), value("lastMPServerName").filter(|n| !n.is_empty())))
}

/// Neueste Datei `prefix*suffix`, die nach dem Prozessstart entstanden ist.
/// Ältere gehören zu einer früheren Sitzung.
fn newest(dir: &Path, prefix: &str, suffix: &str, started: SystemTime) -> Option<(PathBuf, SystemTime)> {
    let from = started - Duration::from_secs(2);
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.starts_with(prefix) && n.ends_with(suffix)
        })
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.created().ok()?)))
        .filter(|(_, born)| *born >= from)
        .max_by_key(|(_, born)| *born)
}

/// Adresse aus der Kommandozeile, die DayZ an den Anfang des RPT-Logs schreibt:
/// (ip, gamePort, queryPort), fehlende Ports sind 0.
fn connect_target(head: &str) -> Option<Addr> {
    let value = |key: &str| {
        let i = head.find(key)? + key.len();
        head[i..].split(|c: char| c.is_whitespace() || c == '"').next()
    };
    let mut p = value("-connect=")?.split(':');
    let ip = p.next()?.parse().ok()?;
    let gp = p.next().or_else(|| value("-port=")).and_then(|v| v.parse().ok()).unwrap_or(0);
    let qp = p.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    Some((ip, gp, qp))
}

/// Log-Ordner: -profiles=<Ordner> aus den eigenen Parametern, sonst der übliche.
pub fn log_dir(custom: &[String], dayz_dir: &Path) -> Option<PathBuf> {
    custom
        .iter()
        .flat_map(|c| c.split_whitespace())
        .find_map(|c| c.strip_prefix("-profiles="))
        .filter(|p| !p.is_empty())
        .map(|p| dayz_dir.join(p))
        .or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("DayZ")))
}

/* ----------------------------------------------------------- Fortschritt */

/// Fertige Abschnitte zählen voll, der laufende nach Zeit. Dauert er länger als
/// erwartet, wird der Balken immer langsamer, bleibt aber unter der Marke.
fn percent(times: [u32; 3], step: usize, elapsed: Duration) -> u8 {
    let t = times.map(|x| x.clamp(3, 180) as f64);
    let x = elapsed.as_secs_f64() / t[step];
    let part = if x < 1.0 { 0.85 * x } else { 0.85 + 0.15 * (1.0 - (1.0 - x).exp()) };
    let done: f64 = t[..step].iter().sum::<f64>() + t[step] * part;
    ((done / t.iter().sum::<f64>()) * 100.0).min(99.0) as u8
}

fn since(t: SystemTime, now: SystemTime) -> Duration {
    now.duration_since(t).unwrap_or_default()
}

/* ----------------------------------------------------------- Überwachung */

struct Session {
    pid: u32,
    started: SystemTime,
    log: Option<LogReader>,
    /// Ziel aus dem RPT-Kopf: None = noch nicht gelesen
    target: Option<Option<Addr>>,
}

/// Was ein Durchgang ergeben hat
pub struct Tick {
    pub state: GameState,
    /// Verbindungsziel aus dem Log, falls DayZ nicht von hier gestartet wurde
    pub target: Option<Addr>,
    /// Auf einem Server, der nicht aus dem Start hervorgeht: Steam fragen
    pub ask_steam: bool,
    /// Gemessene Zeiten, sobald der Server erreicht ist
    pub measured: Option<[u32; 3]>,
    /// Für die Spielzeit, sobald DayZ läuft und mehr darüber bekannt ist
    pub track: Option<Track>,
}

#[derive(Default)]
pub struct Monitor {
    session: Option<Session>,
    missing: Option<Instant>,
}

impl Monitor {
    pub fn tick(&mut self, launch: Option<&Launch>, dir: Option<&Path>, times: [u32; 3]) -> Tick {
        self.step(find_dayz(), launch, dir, times, SystemTime::now())
    }

    fn step(
        &mut self,
        proc: Option<(u32, Option<SystemTime>)>,
        launch: Option<&Launch>,
        dir: Option<&Path>,
        times: [u32; 3],
        now: SystemTime,
    ) -> Tick {
        let plain = |state| Tick { state, target: None, ask_steam: false, measured: None, track: None };
        let boot = |t0| GameState {
            phase: Phase::Starting,
            pct: percent(times, 0, since(t0, now)),
            server: launch.map(|l| l.server.clone()),
            since: None,
            ended: None,
        };
        match proc {
            Some((pid, started)) => {
                self.missing = None;
                if self.session.as_ref().map(|s| s.pid) != Some(pid) {
                    let started = started.unwrap_or_else(|| launch.map_or(now, |l| l.at));
                    self.session = Some(Session { pid, started, log: None, target: None });
                }
            }
            None if self.session.is_some() => {
                // DayZ beendet und gleich neu gestartet: die alte Sitzung zählt nicht mehr
                if let Some(l) = launch.filter(|l| self.session.as_ref().is_some_and(|s| s.started < l.at)) {
                    self.session = None;
                    self.missing = None;
                    return plain(boot(l.at));
                }
                if self.missing.get_or_insert_with(Instant::now).elapsed() >= GONE {
                    let reached = self.session.take().and_then(|s| s.log).is_some_and(|l| l.marks.mission.is_some());
                    self.missing = None;
                    return plain(GameState::idle((launch.is_some() && !reached).then_some(Ended::Early)));
                }
            }
            None => {
                return plain(match launch {
                    Some(l) if since(l.at, now) < NO_START => boot(l.at),
                    Some(_) => GameState::idle(Some(Ended::NoStart)),
                    None => GameState::idle(None),
                });
            }
        }
        let Some(s) = self.session.as_mut() else { return plain(GameState::idle(None)) };
        if s.log.is_none() {
            s.log = dir.and_then(|d| newest(d, "script_", ".log", s.started)).map(|(p, b)| LogReader::open(p, b));
        }
        if launch.is_none() && s.target.is_none() && s.log.is_some() {
            if let Some((p, _)) = dir.and_then(|d| newest(d, "dayz_x64_", ".rpt", s.started)) {
                let mut head = Vec::new();
                if std::fs::File::open(p).and_then(|f| f.take(65536).read_to_end(&mut head)).is_ok_and(|n| n > 0) {
                    s.target = Some(connect_target(&String::from_utf8_lossy(&head)));
                }
            }
        }
        let t0 = launch.map_or(s.started, |l| l.at.min(s.started));
        let target = s.target.flatten();
        let Some(log) = s.log.as_mut() else {
            // Ohne Log nach drei Minuten: DayZ läuft, mehr weiß nur Steam
            if since(s.started, now) > Duration::from_secs(180) {
                let state = GameState { phase: Phase::Running, pct: 100, server: None, since: None, ended: None };
                return Tick { state, target, ask_steam: true, measured: None, track: None };
            }
            return plain(boot(t0));
        };
        log.poll();
        let m = &log.marks;
        let first = m.initial.is_some_and(|x| x.online);
        let track = Track {
            log: Some(log.path.clone()),
            visits: log.visits(),
            launched: launch.filter(|_| first).map(|l| l.server.clone()),
            target: target.filter(|_| first),
        };
        let (phase, pct, at) = match (m.mission, m.world) {
            (Some(x), _) if x.online => (Phase::Playing, 100, Some(x.at)),
            (Some(_), _) => (Phase::Menu, 100, None),
            (None, Some(w)) => (Phase::Joining, percent(times, 2, since(log.at(w), now)), None),
            (None, None) => (Phase::Starting, percent(times, 1, since(log.born, now)), None),
        };
        // Das Startziel gilt nur, wenn DayZ ohne Umweg über das Menü dort ankam.
        let direct = m.initial.is_none() || (m.initial == m.mission && m.initial.is_some_and(|x| x.online));
        let measured = match (direct, m.mission, m.world) {
            (true, Some(x), Some(w)) => Some([since(t0, log.born).as_secs() as u32, w, x.at.saturating_sub(w)]),
            _ => None,
        };
        Tick {
            state: GameState {
                phase,
                pct,
                server: launch.filter(|_| direct).map(|l| l.server.clone()),
                since: at.map(|a| since(UNIX_EPOCH, log.at(a)).as_secs()),
                ended: None,
            },
            target: target.filter(|_| direct),
            ask_steam: phase == Phase::Playing && (!direct || (launch.is_none() && target.is_none())),
            measured,
            track: Some(track),
        }
    }
}

/* -------------------------------------------------------------- Prozess */

/// Läuft DayZ? Prozess-ID und, wenn Windows sie verrät, die Startzeit.
#[cfg(windows)]
pub fn find_dayz() -> Option<(u32, Option<SystemTime>)> {
    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        prio: i32,
        flags: u32,
        exe: [u16; 260],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snap: isize, e: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: isize, e: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn GetProcessTimes(h: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    const TH32CS_SNAPPROCESS: u32 = 2;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == -1 {
            return None;
        }
        let mut e: ProcessEntry32W = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut pid = None;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.exe.iter().position(|&c| c == 0).unwrap_or(e.exe.len());
            if String::from_utf16_lossy(&e.exe[..len]).eq_ignore_ascii_case("DayZ_x64.exe") {
                pid = Some(e.pid);
                break;
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        let pid = pid?;
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return Some((pid, None));
        }
        // FILETIME: zwei u32, Wert in 100 ns seit 1601
        let (mut c, mut x, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        let ok = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u);
        CloseHandle(h);
        let unix = c.checked_sub(116_444_736_000_000_000).filter(|_| ok != 0);
        Some((pid, unix.map(|t| UNIX_EPOCH + Duration::from_micros(t / 10))))
    }
}

#[cfg(not(windows))]
pub fn find_dayz() -> Option<(u32, Option<SystemTime>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAMELIB: &str = "23:59:40.267 SCRIPT       : Module: GameLib; loaded 36x files\r\n";
    const WORLD: &str = "00:00:08.930 SCRIPT       : Module: World; loaded 3758x files\r\n";
    const ONLINE: &str = "00:00:53.942  SCRIPT       : Creating Mission: mpmissions\\__cur_mp.chernarusplus\\mission.c\r\n";
    const INTRO: &str = "00:10:00.000 SCRIPT       : Creating Mission: dz\\Worlds\\ChernarusPlus\\data\\scenes\\intro.ChernarusPlus\\mission.c\r\n";
    const AGAIN: &str = "00:12:00.000 SCRIPT       : Creating Mission: mpmissions\\__cur_mp.enoch\\mission.c\r\n";

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("dzl-game-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn append(p: &Path, s: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap().write_all(s.as_bytes()).unwrap();
    }
    fn launch(at: SystemTime) -> Launch {
        Launch { server: ServerRef { key: "1.2.3.4:27016".into(), name: Some("Test".into()), map: None }, at }
    }

    #[test]
    fn full_session() {
        let d = tmp("full");
        let now = SystemTime::now();
        let l = launch(now);
        let p = Some((7, Some(now)));
        let mut m = Monitor::default();
        let mut go = |proc, secs| m.step(proc, Some(&l), Some(&d.0), DEFAULT_TIMES, now + Duration::from_secs(secs));

        assert_eq!(go(None, 1).state.phase, Phase::Starting);
        let a = go(p, 20).state;
        assert_eq!(a.phase, Phase::Starting);
        let log = d.0.join("script_x.log");
        append(&log, GAMELIB);
        let b = go(p, 40).state;
        assert_eq!(b.phase, Phase::Starting);
        assert!(b.pct > a.pct);
        // halbe Zeile zählt erst, wenn sie fertig ist
        append(&log, &WORLD[..40]);
        assert_eq!(go(p, 41).state.phase, Phase::Starting);
        append(&log, &WORLD[40..]);
        let c = go(p, 60).state;
        assert_eq!(c.phase, Phase::Joining);
        assert!(c.pct > b.pct && c.pct < 100);
        append(&log, ONLINE);
        let t = go(p, 80);
        assert_eq!((t.state.phase, t.state.pct), (Phase::Playing, 100));
        assert_eq!(t.state.server.as_ref().unwrap().key, "1.2.3.4:27016");
        assert!(!t.ask_steam);
        // über Mitternacht gerechnet: 28 s Skripte, 45 s Verbinden
        assert_eq!(t.measured.unwrap()[1..], [28, 45]);
        append(&log, INTRO);
        let t = go(p, 90);
        assert_eq!((t.state.phase, t.state.server), (Phase::Menu, None));
        append(&log, AGAIN);
        let t = go(p, 95);
        assert_eq!((t.state.phase, t.state.server.is_none(), t.ask_steam), (Phase::Playing, true, true));
        // kurz weg heißt noch nicht beendet
        assert_eq!(go(None, 96).state.phase, Phase::Playing);
        std::thread::sleep(GONE + Duration::from_millis(50));
        assert_eq!(go(None, 100).state, GameState::idle(None));
    }

    #[test]
    fn old_logs_do_not_count() {
        let d = tmp("old");
        append(&d.0.join("script_old.log"), &format!("{GAMELIB}{WORLD}{ONLINE}"));
        let now = SystemTime::now() + Duration::from_secs(60);
        let t = Monitor::default().step(Some((7, Some(now))), None, Some(&d.0), DEFAULT_TIMES, now);
        assert_eq!(t.state.phase, Phase::Starting);
    }

    #[test]
    fn failures() {
        let now = SystemTime::now();
        let l = launch(now);
        let mut m = Monitor::default();
        let t = m.step(None, Some(&l), None, DEFAULT_TIMES, now + NO_START);
        assert_eq!(t.state.ended, Some(Ended::NoStart));
        m.step(Some((7, Some(now))), Some(&l), None, DEFAULT_TIMES, now);
        m.step(None, Some(&l), None, DEFAULT_TIMES, now);
        std::thread::sleep(GONE + Duration::from_millis(50));
        assert_eq!(m.step(None, Some(&l), None, DEFAULT_TIMES, now).state.ended, Some(Ended::Early));
    }

    #[test]
    fn restart_right_after_quit() {
        let now = SystemTime::now();
        let mut m = Monitor::default();
        m.step(Some((7, Some(now - Duration::from_secs(600)))), None, None, DEFAULT_TIMES, now);
        let l = launch(now);
        m.step(None, Some(&l), None, DEFAULT_TIMES, now);
        std::thread::sleep(GONE + Duration::from_millis(50));
        let t = m.step(None, Some(&l), None, DEFAULT_TIMES, now + Duration::from_secs(4));
        assert_eq!((t.state.phase, t.state.ended), (Phase::Starting, None));
    }

    #[test]
    fn percent_only_grows() {
        let mut last = 0;
        for step in 0..3 {
            for s in 0..600 {
                let p = percent(DEFAULT_TIMES, step, Duration::from_secs(s));
                assert!(p >= last || s == 0, "{step} {s}");
                assert!(p <= 99);
                if s == 0 {
                    assert!(p + 1 >= last, "Sprung zurück bei {step}: {last} -> {p}");
                }
                last = p;
            }
        }
    }

    #[test]
    fn connect_from_command_line() {
        let ip = std::net::Ipv4Addr::new(203, 0, 113, 7);
        assert_eq!(connect_target("== \"E:\\DayZ_x64.exe\" \"-mod=a b;c\" -connect=203.0.113.7:2302:27016 -name=x"), Some((ip, 2302, 27016)));
        assert_eq!(connect_target("-connect=203.0.113.7 -port=2402"), Some((ip, 2402, 0)));
        assert_eq!(connect_target("DayZ_x64.exe"), None);
    }

    #[test]
    fn visits_over_midnight_and_several_servers() {
        let mut m = Marks::default();
        for l in [GAMELIB, WORLD, ONLINE, INTRO, AGAIN] {
            m.line(l.trim_end());
        }
        // 23:59:40 bis 00:00:53, dann Menü um 00:10:00, zweiter Server ab 00:12:00
        assert_eq!(m.visits, [(73, Some(620)), (740, None)]);
        m.line("23:50:00.000 SCRIPT       : x");
        m.line("00:30:00.000  SCRIPT       : [DayZ Expansion] ~DayZGame");
        assert_eq!(m.visits[1].1, None);
        // Länger als einen Tag gespielt
        m.line("00:30:01.000  SCRIPT       : ~DayZGame()");
        assert_eq!(m.visits[1], (740, Some(86400 + 1821)));
        // Die Schlusszeile steht in manchen Logs doppelt
        m.line("00:30:09.000  SCRIPT       : ~DayZGame()");
        assert_eq!(m.visits[1], (740, Some(86400 + 1821)));
    }

    #[test]
    fn last_server_from_profile() {
        let ip = std::net::Ipv4Addr::new(203, 0, 113, 7);
        let t = "version=1;\r\nlastMPServer=\"203.0.113.7:150863872\";\r\nlastMPServerName=\"One | PvP\";\r\n";
        assert_eq!(parse_profile(t), Some(((ip, 2302, 0), Some("One | PvP".into()))));
        assert_eq!(parse_profile("lastMPServer=\"\";"), None);
        assert_eq!(parse_profile("x"), None);
    }

    /// Nur lesend gegen die echten Logs: cargo test live_visits -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_visits() {
        let dir = log_dir(&[], Path::new("")).unwrap();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("script_") {
                let v: Vec<_> = read_visits(&e.path())
                    .iter()
                    .map(|v| v.end.map(|x| x.duration_since(v.start).unwrap().as_secs()))
                    .collect();
                println!("{n} {v:?}");
            }
        }
    }

    /// Nur lesend gegen ein echt laufendes DayZ: cargo test live_game -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_game() {
        println!("Prozess: {:?}", find_dayz());
        let dir = log_dir(&[], Path::new("")).unwrap();
        let t = Monitor::default().tick(None, Some(&dir), DEFAULT_TIMES);
        println!("{:?}\nZiel {:?}, Steam fragen {}, gemessen {:?}", t.state, t.target, t.ask_steam, t.measured);
    }
}
