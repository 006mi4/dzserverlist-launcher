//! Spielzeit je Server und Steam-Konto (playtime.json im App-Datenordner).
//!
//! Die Zeiten kommen aus dem DayZ-Skript-Log (game.rs), nicht aus einer
//! mitlaufenden Stoppuhr: Jeder Besuch auf einem Server hat dort einen Anfang
//! und ein Ende. Ein Besuch wird über seinen Anfang erkannt, dasselbe Log
//! mehrfach zu lesen zählt also nie doppelt. Fällt der Launcher mitten im Spiel
//! aus (Update, Absturz, Neustart des PCs), wird der offene Besuch beim
//! nächsten Start aus dem Log fertig gerechnet.
//!
//! Was die Uhr des Logs nicht kennt: Standby. Bleibt die Überwachung länger als
//! `SLEEP` stehen, hat der PC geschlafen, und diese Zeit zählt nicht.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::game::{self, ServerRef, Track, Visit};

/// Längere Pausen zwischen zwei Durchgängen sind Standby (Sekunden)
const SLEEP: u64 = 120;
/// So oft wird während des Spielens gespeichert
const SAVE_EVERY: Duration = Duration::from_secs(15);
/// Ein Besuch ohne Log gilt als derselbe, wenn er vor so kurzer Zeit noch lief
const LOOSE_GAP: u64 = 60;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// SteamID64
    pub account: String,
    /// Unix-Sekunden, zugleich die Kennung des Besuchs
    pub start: u64,
    /// Ende, bei einem offenen Besuch der letzte beobachtete Zeitpunkt
    pub end: u64,
    /// Davon Standby
    #[serde(default, skip_serializing_if = "is_zero")]
    pub paused: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub open: bool,
    /// Bleibt stehen, bis Ende und Server feststehen
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
}

impl Session {
    fn secs(&self) -> u64 {
        self.end.saturating_sub(self.start).saturating_sub(self.paused)
    }
    fn set_server(&mut self, s: ServerRef) {
        self.key = Some(s.key);
        self.name = s.name.or(self.name.take());
        self.map = s.map.or(self.map.take());
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Book {
    /// Zuletzt angemeldetes Konto: seine Zeiten zeigt die Oberfläche ohne Steam
    account: Option<String>,
    sessions: Vec<Session>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTime {
    pub key: String,
    pub name: Option<String>,
    pub map: Option<String>,
    pub secs: u64,
    pub sessions: u32,
    pub longest: u64,
    /// Unix-Sekunden, wann zuletzt gespielt
    pub last: u64,
    pub open: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Ist ein Steam-Konto bekannt? Ohne wird nichts gezählt.
    pub known: bool,
    pub servers: Vec<ServerTime>,
    pub total: u64,
    /// Auf Servern, die sich nicht bestimmen ließen
    pub unknown: u64,
    /// Läuft gerade ein Besuch? Stand von `asOf`, die Oberfläche zählt weiter.
    pub open: bool,
    pub as_of: u64,
}

struct State {
    book: Book,
    last_tick: Option<u64>,
    saved: Instant,
}

pub struct Ledger {
    path: PathBuf,
    state: Mutex<State>,
}

/// Was ein Durchgang geändert hat
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    None,
    /// Nur die laufende Zeit wurde gespeichert
    Saved,
    /// Besuch begonnen, beendet oder zugeordnet
    Sessions,
}

impl Ledger {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("playtime.json");
        let read = |p: &Path| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Book>(&b).ok());
        let bak = path.with_extension("json.bak");
        let book = match read(&path) {
            Some(b) => {
                // Letzter lesbarer Stand, falls die Datei einmal beschädigt wird
                let _ = std::fs::copy(&path, &bak);
                b
            }
            None => {
                if path.exists() {
                    let _ = std::fs::rename(&path, path.with_extension(format!("json.defekt-{}", unix(SystemTime::now()))));
                }
                read(&bak).unwrap_or_default()
            }
        };
        Ledger { path, state: Mutex::new(State { book, last_tick: None, saved: Instant::now() }) }
    }

    fn write(&self, st: &mut State) {
        use std::io::Write;
        st.saved = Instant::now();
        let Ok(json) = serde_json::to_vec(&st.book) else { return };
        let tmp = self.path.with_extension("json.tmp");
        // Erst auf die Platte, dann umbenennen: ein Stromausfall lässt so
        // entweder den alten oder den neuen Stand zurück, nie einen halben.
        let ok = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&json).and_then(|_| f.sync_all()));
        if ok.is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    pub fn save(&self) {
        if let Ok(mut st) = self.state.lock() {
            self.write(&mut st);
        }
    }

    /// Ein Durchgang der Überwachung. `track` ist das gerade laufende Spiel,
    /// `resolve` sucht zu einer Adresse (ip, gamePort, queryPort) den Server.
    pub fn step(
        &self,
        account: Option<&str>,
        track: Option<&Track>,
        docs: Option<&Path>,
        resolve: &dyn Fn(game::Addr) -> Option<ServerRef>,
        now: SystemTime,
    ) -> Change {
        let Ok(mut st) = self.state.lock() else { return Change::None };
        let now = unix(now);
        let gap = st.last_tick.map_or(0, |t| now.saturating_sub(t));
        st.last_tick = Some(now);
        let mut changed = false;
        if let Some(a) = account {
            if st.book.account.as_deref() != Some(a) {
                st.book.account = Some(a.to_string());
                changed = true;
            }
        }
        if gap > SLEEP {
            for s in st.book.sessions.iter_mut().filter(|s| s.open) {
                s.paused += gap;
            }
        }
        changed |= finish_old(&mut st.book, track, docs, resolve);
        if let (Some(t), Some(a)) = (track, account) {
            changed |= follow(&mut st.book, a, t, resolve, now);
        }
        if changed {
            self.write(&mut st);
            return Change::Sessions;
        }
        if st.saved.elapsed() >= SAVE_EVERY && st.book.sessions.iter().any(|s| s.open) {
            self.write(&mut st);
            return Change::Saved;
        }
        Change::None
    }

    /// Laufenden Besuch einem Server zuordnen (Antwort von Steam).
    pub fn assign_open(&self, server: ServerRef) -> bool {
        let Ok(mut st) = self.state.lock() else { return false };
        let Some(s) = st.book.sessions.iter_mut().find(|s| s.open && s.key.is_none()) else { return false };
        s.set_server(server);
        self.write(&mut st);
        true
    }

    /// Läuft ein Besuch, dessen Server noch unbekannt ist?
    pub fn needs_server(&self) -> bool {
        self.state.lock().is_ok_and(|st| st.book.sessions.iter().any(|s| s.open && s.key.is_none()))
    }

    /// Name des Servers, auf dem gerade gezählt wird
    pub fn current(&self) -> Option<String> {
        let st = self.state.lock().ok()?;
        let s = st.book.sessions.iter().find(|s| s.open)?;
        Some(s.name.clone().or(s.key.clone()).unwrap_or_else(|| "DayZ".into()))
    }

    pub fn summary(&self) -> Summary {
        let Ok(st) = self.state.lock() else {
            return Summary { known: false, servers: Vec::new(), total: 0, unknown: 0, open: false, as_of: 0 };
        };
        let mut by_key: HashMap<&str, ServerTime> = HashMap::new();
        let (mut total, mut unknown, mut open) = (0, 0, false);
        let mut as_of = unix(SystemTime::now());
        let mine = st.book.sessions.iter().filter(|s| Some(&s.account) == st.book.account.as_ref());
        for s in mine {
            let secs = s.secs();
            total += secs;
            if s.open {
                open = true;
                as_of = s.end;
            }
            let Some(key) = s.key.as_deref() else {
                unknown += secs;
                continue;
            };
            let e = by_key.entry(key).or_insert_with(|| ServerTime {
                key: key.to_string(),
                name: None,
                map: None,
                secs: 0,
                sessions: 0,
                longest: 0,
                last: 0,
                open: false,
            });
            e.secs += secs;
            e.sessions += 1;
            e.longest = e.longest.max(secs);
            e.open |= s.open;
            if s.end >= e.last {
                e.last = s.end;
                e.name = s.name.clone().or(e.name.take());
                e.map = s.map.clone().or(e.map.take());
            }
        }
        let mut servers: Vec<ServerTime> = by_key.into_values().collect();
        servers.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.key.cmp(&b.key)));
        Summary { known: st.book.account.is_some(), servers, total, unknown, open, as_of }
    }
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Besuche des laufenden Spiels übernehmen.
fn follow(
    book: &mut Book,
    account: &str,
    track: &Track,
    resolve: &dyn Fn(game::Addr) -> Option<ServerRef>,
    now: u64,
) -> bool {
    let Some(log) = &track.log else {
        return follow_loose(book, account, now);
    };
    let mut changed = false;
    for (i, v) in track.visits.iter().enumerate() {
        let start = unix(v.start);
        if start > now {
            continue;
        }
        let at = match book.sessions.iter().position(|s| s.start == start) {
            Some(at) => at,
            None => {
                changed = true;
                book.sessions.push(Session {
                    account: account.to_string(),
                    start,
                    end: start,
                    paused: 0,
                    open: true,
                    log: Some(log.clone()),
                    key: None,
                    name: None,
                    map: None,
                });
                book.sessions.len() - 1
            }
        };
        let s = &mut book.sessions[at];
        if s.key.is_none() && i == 0 {
            // Nur der erste Besuch gehört sicher zum Startziel
            if let Some(server) = track.launched.clone().or_else(|| track.target.and_then(resolve)) {
                s.set_server(server);
                changed = true;
            }
        }
        // Kurz für beendet gehalten, obwohl DayZ weiterläuft: wieder aufnehmen
        if !s.open && v.end.is_none() {
            s.open = true;
            s.log = Some(log.clone());
            changed = true;
        }
        if s.open {
            match v.end {
                Some(end) => {
                    close(s, unix(end).min(now));
                    changed = true;
                }
                None => s.end = s.end.max(now),
            }
        }
    }
    changed
}

/// Ohne Log weiß nur Steam, dass gespielt wird: gezählt wird ab jetzt.
fn follow_loose(book: &mut Book, account: &str, now: u64) -> bool {
    if let Some(s) = book.sessions.iter_mut().find(|s| s.open && s.log.is_none() && now.saturating_sub(s.end) <= LOOSE_GAP + s.paused) {
        s.end = now;
        return false;
    }
    book.sessions.push(Session {
        account: account.to_string(),
        start: now,
        end: now,
        paused: 0,
        open: true,
        log: None,
        key: None,
        name: None,
        map: None,
    });
    true
}

/// Das Log kennt das genaue Ende. Vor dem letzten Zeitpunkt, an dem der Besuch
/// noch lief, kann es nicht liegen (Umstellung auf Winterzeit).
fn close(s: &mut Session, end: u64) {
    s.end = end.max(s.end);
    s.open = false;
    if s.key.is_some() {
        s.log = None;
    }
}

/// Besuche aus Spielen abschließen, die nicht mehr laufen.
fn finish_old(
    book: &mut Book,
    track: Option<&Track>,
    docs: Option<&Path>,
    resolve: &dyn Fn(game::Addr) -> Option<ServerRef>,
) -> bool {
    let live = track.map(|t| t.log.as_deref());
    let mut changed = false;
    for s in book.sessions.iter_mut().filter(|s| s.open || s.log.is_some()) {
        if live == Some(s.log.as_deref()) {
            continue;
        }
        changed = true;
        let Some(log) = s.log.take() else {
            s.open = false;
            continue;
        };
        let written = std::fs::metadata(&log).and_then(|m| m.modified()).ok();
        let visits: Vec<Visit> = game::read_visits(&log);
        if s.open {
            let found = visits.iter().find(|v| unix(v.start) == s.start);
            // Ohne Schlusszeile (DayZ abgestürzt) zählt die letzte Zeile im Log
            let end = found.and_then(|v| v.end.or(written)).map_or(s.end, unix);
            close(s, end);
        }
        if s.key.is_none() && visits.last().is_some_and(|v| unix(v.start) == s.start) {
            // Den zuletzt besuchten Server schreibt DayZ beim Beenden ins Profil
            if let (Some(w), Some(d)) = (written, docs) {
                if let Some((addr, name)) = game::last_server(d, w) {
                    s.name = name;
                    if let Some(server) = resolve(addr) {
                        s.set_server(server);
                    }
                }
            }
        }
        s.log = None;
    }
    changed
}

/// Angemeldetes Steam-Konto (SteamID64) laut Steam-Client. Geht ohne
/// Steamworks, deshalb auch im Hintergrundprozess.
#[cfg(windows)]
pub fn steam_account() -> Option<String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam\\ActiveProcess").ok()?;
    let id: u32 = k.get_value("ActiveUser").ok()?;
    (id != 0).then(|| (76_561_197_960_265_728u64 + id as u64).to_string())
}

#[cfg(not(windows))]
pub fn steam_account() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const ME: &str = "76561197960265729";

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("dzl-time-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn at(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }
    fn server(n: u8) -> ServerRef {
        ServerRef { key: format!("1.2.3.{n}:27016"), name: Some(format!("Server {n}")), map: Some("Livonia".into()) }
    }
    fn track(log: &Path, visits: &[(u64, Option<u64>)]) -> Track {
        Track {
            log: Some(log.to_path_buf()),
            visits: visits.iter().map(|(a, b)| Visit { start: at(*a), end: b.map(at) }).collect(),
            launched: Some(server(1)),
            target: None,
        }
    }
    fn none(_: game::Addr) -> Option<ServerRef> {
        None
    }

    #[test]
    fn counts_exactly_and_never_twice() {
        let d = tmp("exact");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        // Die Überwachung bemerkt den Beitritt erst nach 40 Sekunden: zählt trotzdem ab Beitritt
        for t in (1040..1100).step_by(2) {
            l.step(Some(ME), Some(&track(&log, &[(1000, None)])), None, &none, at(t));
        }
        assert_eq!(l.summary().servers[0].secs, 98);
        assert!(l.summary().open);
        // Ende 3 s vor dem nächsten Durchgang: das Log ist maßgeblich
        let done = track(&log, &[(1000, Some(1101))]);
        assert_eq!(l.step(Some(ME), Some(&done), None, &none, at(1104)), Change::Sessions);
        for t in 1105..1200 {
            assert_eq!(l.step(Some(ME), Some(&done), None, &none, at(t)), Change::None);
        }
        let s = l.summary();
        assert_eq!((s.total, s.servers[0].secs, s.servers[0].sessions, s.servers[0].last, s.open), (101, 101, 1, 1101, false));
        assert_eq!(s.servers[0].key, "1.2.3.1:27016");
    }

    #[test]
    fn handover_to_another_process() {
        let d = tmp("handover");
        let log = d.0.join("script_a.log");
        let a = Ledger::load(&d.0);
        a.step(Some(ME), Some(&track(&log, &[(1000, None)])), None, &none, at(1010));
        a.save();
        drop(a);
        // Der nächste Prozess liest dasselbe Log von vorn, ohne den Start zu kennen
        let b = Ledger::load(&d.0);
        let mut t = track(&log, &[(1000, None)]);
        t.launched = None;
        // 10 Minuten Lücke zwischen den Prozessen sind Spielzeit, kein Standby
        b.step(Some(ME), Some(&t), None, &none, at(1610));
        let s = b.summary();
        assert_eq!((s.servers.len(), s.servers[0].sessions, s.total), (1, 1, 610));
    }

    #[test]
    fn standby_does_not_count() {
        let d = tmp("sleep");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        let t = track(&log, &[(1000, None)]);
        l.step(Some(ME), Some(&t), None, &none, at(1100));
        l.step(Some(ME), Some(&t), None, &none, at(1100 + 8 * 3600));
        assert_eq!(l.summary().total, 100);
        // Beim Aufwachen getrennt: das Ende im Log liegt nach dem Schlaf
        l.step(Some(ME), Some(&track(&log, &[(1000, Some(1100 + 8 * 3600 + 5))])), None, &none, at(1100 + 8 * 3600 + 6));
        assert_eq!(l.summary().total, 105);
    }

    #[test]
    fn accounts_are_separate_and_required() {
        let d = tmp("accounts");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        let t = track(&log, &[(1000, None)]);
        // Ohne Steam-Konto wird nichts angelegt, danach zählt der ganze Besuch
        l.step(None, Some(&t), None, &none, at(1050));
        assert!(!l.summary().known && l.summary().servers.is_empty());
        l.step(Some(ME), Some(&t), None, &none, at(1060));
        assert_eq!(l.summary().total, 60);
        l.step(Some("2"), Some(&track(&d.0.join("script_b.log"), &[(5000, None)])), None, &none, at(5010));
        assert_eq!(l.summary().total, 10);
    }

    #[test]
    fn second_server_waits_for_steam() {
        let d = tmp("second");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        l.step(Some(ME), Some(&track(&log, &[(1000, Some(1100)), (1200, None)])), None, &none, at(1230));
        assert!(l.needs_server());
        assert_eq!((l.summary().total, l.summary().unknown), (130, 30));
        assert!(l.assign_open(server(2)));
        let s = l.summary();
        assert_eq!((s.unknown, s.servers.len(), s.servers[0].secs, s.servers[1].secs), (0, 2, 30, 100));
    }

    #[test]
    fn resumes_when_dayz_was_only_missing_for_a_moment() {
        let d = tmp("resume");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        let t = track(&log, &[(1000, None)]);
        l.step(Some(ME), Some(&t), None, &none, at(1010));
        l.step(Some(ME), None, None, &none, at(1014));
        assert!(!l.summary().open);
        l.step(Some(ME), Some(&t), None, &none, at(1030));
        let s = l.summary();
        assert_eq!((s.open, s.total, s.servers[0].sessions), (true, 30, 1));
    }

    #[test]
    fn damaged_file_falls_back_to_the_last_good_one() {
        let d = tmp("damaged");
        let log = d.0.join("script_a.log");
        let l = Ledger::load(&d.0);
        l.step(Some(ME), Some(&track(&log, &[(1000, Some(1100))])), None, &none, at(1110));
        drop(Ledger::load(&d.0)); // legt die Sicherung an
        std::fs::write(d.0.join("playtime.json"), [0u8; 64]).unwrap();
        assert_eq!(Ledger::load(&d.0).summary().total, 100);
        // Die beschädigte Datei bleibt zum Nachsehen liegen
        assert!(std::fs::read_dir(&d.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("defekt")));
    }

    /// DayZ-Sitzung als echte Datei: der Launcher war beim Beenden nicht da.
    #[test]
    fn finishes_from_the_log_after_a_crash() {
        use std::io::Write;
        let d = tmp("crash");
        let log = d.0.join("script_a.log");
        let mut f = std::fs::File::create(&log).unwrap();
        let born = std::fs::metadata(&log).unwrap().created().unwrap();
        write!(
            f,
            "10:00:00.000 SCRIPT       : Module: GameLib;\r\n10:01:00.000  SCRIPT       : Creating Mission: mpmissions\\__cur_mp.enoch\\mission.c\r\n"
        )
        .unwrap();
        let l = Ledger::load(&d.0);
        let visits = game::read_visits(&log);
        assert_eq!((visits.len(), visits[0].end), (1, None));
        let t = Track { log: Some(log.clone()), visits, launched: Some(server(1)), target: None };
        l.step(Some(ME), Some(&t), None, &none, born + Duration::from_secs(90));
        drop(l);
        // Danach noch eine Stunde gespielt, zum Menü, auf einen zweiten Server, beendet
        write!(
            f,
            "11:01:00.000 SCRIPT       : Creating Mission: dz\\Worlds\\ChernarusPlus\\data\\scenes\\intro.ChernarusPlus\\mission.c\r\n11:05:00.000  SCRIPT       : ~DayZGame()\r\n"
        )
        .unwrap();
        drop(f);
        let l = Ledger::load(&d.0);
        l.step(Some(ME), None, None, &none, born + Duration::from_secs(90_000));
        let s = l.summary();
        assert_eq!((s.total, s.open), (3600, false));
    }

    #[test]
    fn last_visit_gets_its_server_from_the_dayz_profile() {
        use std::io::Write;
        let d = tmp("profile");
        let log = d.0.join("script_a.log");
        let mut f = std::fs::File::create(&log).unwrap();
        write!(
            f,
            "10:00:00.000 SCRIPT       : Module: GameLib;\r\n10:01:00.000 SCRIPT       : Creating Mission: dz\\scenes\\intro.x\\mission.c\r\n10:02:00.000  SCRIPT       : Creating Mission: mpmissions\\__cur_mp.enoch\\mission.c\r\n"
        )
        .unwrap();
        let l = Ledger::load(&d.0);
        let t = Track { log: Some(log.clone()), visits: game::read_visits(&log), launched: None, target: None };
        let born = std::fs::metadata(&log).unwrap().created().unwrap();
        l.step(Some(ME), Some(&t), None, &none, born + Duration::from_secs(130));
        assert!(l.needs_server());
        writeln!(f, "10:12:00.000  SCRIPT       : ~DayZGame()").unwrap();
        drop(f);
        // Neuer Prozess: sonst sähe die Lücke zwischen den Durchgängen wie Standby aus
        drop(l);
        let l = Ledger::load(&d.0);
        let docs = d.0.join("docs");
        std::fs::create_dir_all(docs.join("DayZ")).unwrap();
        std::fs::write(docs.join("DayZ").join("x_settings.DayZProfile"), "lastMPServer=\"9.8.7.6:150863872\";\r\nlastMPServerName=\"Neun\";\r\n").unwrap();
        let find = |a: game::Addr| (a == (Ipv4Addr::new(9, 8, 7, 6), 2302, 0)).then(|| ServerRef { key: "9.8.7.6:27016".into(), name: None, map: None });
        l.step(Some(ME), None, Some(&docs), &find, born + Duration::from_secs(800));
        let s = l.summary();
        assert_eq!((s.servers[0].key.as_str(), s.servers[0].name.as_deref(), s.servers[0].secs), ("9.8.7.6:27016", Some("Neun"), 600));
    }
}
