mod a2s;
mod account;
mod background;
mod dayz;
mod dayz_rules;
mod game;
mod icmp;
mod instance;
mod link;
mod listing;
mod mods;
mod passwords;
mod playtime;
mod slots;
mod steam;
mod store;
mod update;

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

use dayz_rules::ModRef;
use steam::{Cmd, ModState, ServerDto, SteamHandle, SteamStatus};
use store::{Data, HistoryEntry, Settings, Store, Watch};

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Meldung für die Oberfläche: deutsche Vorlage mit {0}, {1} … und dahinter die
/// Werte, jeweils durch U+001F getrennt. Die Oberfläche übersetzt die Vorlage
/// (errText in i18n.ts) und setzt die Werte ein. Ohne Werte bleibt es die Vorlage.
pub(crate) fn msg(tpl: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut s = tpl.to_string();
    for a in args {
        s.push('\u{1f}');
        s.push_str(&a.to_string());
    }
    s
}

/// Zeitmessung für Entwicklung und Tests (DZ_PERF=1).
pub(crate) fn perf(msg: &str) {
    if std::env::var_os("DZ_PERF").is_some() {
        let t = START.get_or_init(std::time::Instant::now).elapsed().as_millis();
        eprintln!("[perf {t:>6} ms] {msg}");
    }
}

#[tauri::command]
fn perf_mark(msg: String) {
    perf(&format!("ui: {msg}"));
}

/// Alle bekannten Server. Liegt zwischen zwei Starts in servers.json, damit
/// die Liste sofort da ist und die eigene A2S-Abfrage sie in Sekunden
/// auffrischen kann, statt auf Steams langsame Liste zu warten.
struct Known {
    map: Mutex<HashMap<String, ServerDto>>,
    path: PathBuf,
    probing: AtomicBool,
    last_probe: Mutex<Option<Instant>>,
    /// Laufzeit je IP in ms (icmp.rs) und wann gemessen; None = beim letzten Start
    routes: Mutex<HashMap<Ipv4Addr, (Option<u32>, Option<Instant>)>>,
    measuring: AtomicBool,
}

/// So lange gilt eine gemessene Laufzeit
const ROUTE_AGE: Duration = Duration::from_secs(30 * 60);

/// Setzt den Ping auf die Laufzeit bis zur IP, wenn die Serverabfrage
/// offensichtlich aus einem näheren Zwischenspeicher kommt.
fn honest_ping(s: &mut ServerDto, route: Option<u32>) {
    let query = s.query_ping.take().unwrap_or(s.ping);
    s.ping = query;
    if let Some(r) = route.filter(|r| icmp::cached_reply(query, *r)) {
        s.ping = r;
        s.query_ping = Some(query);
    }
}

impl Known {
    fn load(dir: &std::path::Path) -> Self {
        let path = dir.join("servers.json");
        let list: Vec<ServerDto> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        perf(&format!("cache loaded {}", list.len()));
        let routes = list
            .iter()
            .filter(|s| s.query_ping.is_some())
            .filter_map(|s| Some((s.ip.parse().ok()?, (Some(s.ping), None))))
            .collect();
        Known {
            map: Mutex::new(list.into_iter().map(|s| (s.key.clone(), s)).collect()),
            path,
            probing: AtomicBool::new(false),
            last_probe: Mutex::new(None),
            routes: Mutex::new(routes),
            measuring: AtomicBool::new(false),
        }
    }

    fn honest(&self, batch: &mut [ServerDto]) {
        if let Ok(r) = self.routes.lock() {
            for s in batch {
                let route = s.ip.parse().ok().and_then(|ip: Ipv4Addr| r.get(&ip)?.0);
                honest_ping(s, route);
            }
        }
    }

    /// Neue Antworten übernehmen. Zurück kommen sie mit ehrlichem Ping.
    fn take(&self, mut batch: Vec<ServerDto>) -> Vec<ServerDto> {
        self.honest(&mut batch);
        self.insert(&batch);
        batch
    }

    fn insert(&self, batch: &[ServerDto]) {
        if let Ok(mut m) = self.map.lock() {
            for s in batch {
                m.insert(s.key.clone(), s.clone());
            }
        }
    }

    /// Im Hintergrund speichern (atomar über eine Zwischendatei).
    fn save(self: &Arc<Self>) {
        let k = self.clone();
        std::thread::spawn(move || {
            let list: Vec<ServerDto> = match k.map.lock() {
                Ok(m) => m.values().cloned().collect(),
                Err(_) => return,
            };
            if list.is_empty() {
                return;
            }
            let Ok(bytes) = serde_json::to_vec(&list) else { return };
            if let Some(dir) = k.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = k.path.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &k.path);
            }
        });
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Probed {
    answered: usize,
    dead: Vec<String>,
}

/// Fragt alle bekannten Server selbst ab. Gibt false zurück, wenn gerade eine
/// Abfrage läuft oder die letzte keine 10 Sekunden her ist.
fn start_probe(h: AppHandle, k: Arc<Known>) -> bool {
    if k.probing.swap(true, Ordering::SeqCst) {
        return false;
    }
    let recent = k.last_probe.lock().ok().and_then(|t| *t).is_some_and(|t| t.elapsed() < Duration::from_secs(10));
    // Server mit Spielern zuerst: die stehen oben in der Liste. Wer Bots
    // meldet, steht dort nicht (src/plausible.ts) und kommt danach dran.
    let mut by_players: Vec<((bool, i32), SocketAddrV4)> = k
        .map
        .lock()
        .map(|m| m.values().filter_map(|s| Some(((s.bots.unwrap_or(0) == 0, s.players), steam::parse_key(&s.key)?))).collect())
        .unwrap_or_default();
    by_players.sort_by(|a, b| b.0.cmp(&a.0));
    let addrs: Vec<SocketAddrV4> = by_players.into_iter().map(|(_, a)| a).collect();
    if recent || addrs.is_empty() {
        k.probing.store(false, Ordering::SeqCst);
        return false;
    }
    tauri::async_runtime::spawn(async move {
        let total = addrs.len();
        perf(&format!("probe start {total}"));
        let (h2, k2) = (h.clone(), k.clone());
        let emit_batch = move |batch: Vec<ServerDto>| {
            let _ = h2.emit("servers:batch", k2.take(batch));
        };
        let first = a2s::probe(addrs, emit_batch.clone()).await;
        perf(&format!("probe done {} of {total}, {} silent", first.answered, first.dead.len()));
        // Manche Hoster antworten nur verzögert: die Stillen nach einer Pause
        // noch einmal fragen, erst wer dann schweigt, gilt als offline.
        let mut answered = first.answered;
        let mut dead = first.dead;
        // Für die Oberfläche ist die Liste jetzt aktuell.
        let _ = h.emit("servers:probed", Probed { answered, dead: Vec::new() });
        measure_routes(h.clone(), k.clone());
        if !dead.is_empty() {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let again = a2s::probe(dead, emit_batch).await;
            answered += again.answered;
            dead = again.dead;
            perf(&format!("late probe: {} more, {} offline", again.answered, dead.len()));
        }
        // Ohne Netz antwortet keiner: dann nichts aus der Liste werfen.
        let dead: Vec<String> = if answered * 5 >= total {
            dead.iter().map(|a| a.to_string()).collect()
        } else {
            Vec::new()
        };
        if let Ok(mut m) = k.map.lock() {
            for d in &dead {
                m.remove(d);
            }
        }
        if let Ok(mut t) = k.last_probe.lock() {
            *t = Some(Instant::now());
        }
        k.probing.store(false, Ordering::SeqCst);
        let _ = h.emit("servers:probed", Probed { answered, dead });
        k.save();
    });
    true
}

/// Misst im Hintergrund die Laufzeit zu allen IPs, die noch keine frische
/// haben, und schickt die Server, deren Ping sich dadurch ändert.
fn measure_routes(h: AppHandle, k: Arc<Known>) {
    if k.measuring.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        // Je IP die schnellste Antwort; volle Server zuerst
        let mut ips: HashMap<Ipv4Addr, (u32, i32)> = HashMap::new();
        if let Ok(m) = k.map.lock() {
            for s in m.values() {
                let query = s.query_ping.unwrap_or(s.ping);
                let Some(ip) = s.ip.parse().ok().filter(|_| query > 0) else { continue };
                let e = ips.entry(ip).or_insert((query, 0));
                e.0 = e.0.min(query);
                if s.bots.unwrap_or(0) == 0 {
                    e.1 = e.1.max(s.players);
                }
            }
        }
        if let Ok(r) = k.routes.lock() {
            ips.retain(|ip, _| !r.get(ip).is_some_and(|(_, at)| at.is_some_and(|t| t.elapsed() < ROUTE_AGE)));
        }
        let mut list: Vec<_> = ips.into_iter().collect();
        list.sort_by_key(|(_, (_, players))| std::cmp::Reverse(*players));
        let list: Vec<_> = list.into_iter().map(|(ip, (query, _))| (ip, query)).collect();

        // Geänderte Server sammeln und höchstens alle 500 ms melden
        let apply = |done: &std::collections::HashSet<Ipv4Addr>| {
            let (Ok(mut m), Ok(r)) = (k.map.lock(), k.routes.lock()) else { return 0 };
            let mut changed = Vec::new();
            for s in m.values_mut() {
                let Some(ip) = s.ip.parse().ok().filter(|ip| done.contains(ip)) else { continue };
                let old = s.ping;
                honest_ping(s, r.get(&ip).and_then(|x| x.0));
                if s.ping != old {
                    changed.push(s.clone());
                }
            }
            drop((m, r));
            let n = changed.len();
            if n > 0 {
                let _ = h.emit("servers:batch", changed);
            }
            n
        };
        let t = Instant::now();
        let fresh = Mutex::new((std::collections::HashSet::new(), Instant::now(), 0));
        icmp::measure(&list, |ip, ms| {
            if let Ok(mut r) = k.routes.lock() {
                let e = r.entry(ip).or_default();
                // Ein verlorenes Paket löscht keinen bekannten Wert
                *e = (ms.or(e.0), Some(Instant::now()));
            }
            let Ok(mut f) = fresh.lock() else { return };
            f.0.insert(ip);
            if f.1.elapsed() > Duration::from_millis(500) {
                let done = std::mem::take(&mut f.0);
                f.1 = Instant::now();
                f.2 += apply(&done);
            }
        });
        let changed = fresh.into_inner().map(|f| f.2 + apply(&f.0)).unwrap_or(0);
        k.measuring.store(false, Ordering::SeqCst);
        let silent = k.routes.lock().map(|r| r.values().filter(|x| x.0.is_none()).count()).unwrap_or(0);
        perf(&format!("routes: {} ips in {:?}, {changed} pings corrected, {silent} without icmp", list.len(), t.elapsed()));
        if changed > 0 {
            k.save();
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Cached {
    servers: Vec<ServerDto>,
    probing: bool,
}

/// Die zuletzt bekannte Liste, sofort beim Start.
#[tauri::command]
fn cached_servers(app: State<'_, App>) -> Cached {
    let servers = app.known.map.lock().map(|m| m.values().cloned().collect()).unwrap_or_default();
    Cached { servers, probing: app.known.probing.load(Ordering::SeqCst) }
}

struct App {
    account: account::Account,
    known: Arc<Known>,
    steam: SteamHandle,
    store: Store,
    cancel: AtomicBool,
    busy: AtomicBool,
    game: game::Shared,
    ledger: playtime::Ledger,
    docs: Option<PathBuf>,
    mods: mods::Index,
    /// Ordner von DayZ Experimental, falls installiert
    exp: Option<PathBuf>,
    /// Server aus einem Beitritts-Link, den die Oberfläche noch nicht geholt hat
    join: Mutex<Option<String>>,
    /// Fenster geschlossen, der Wechsel in den Hintergrund steht an
    leaving: AtomicBool,
}

/// Schickt einen Befehl an den Steam-Thread und wartet auf die Antwort.
async fn ask<T>(
    h: &SteamHandle,
    secs: u64,
    make: impl FnOnce(oneshot::Sender<T>) -> Cmd,
) -> Result<T, String> {
    let (tx, rx) = oneshot::channel();
    h.send(make(tx))?;
    tokio::time::timeout(Duration::from_secs(secs), rx)
        .await
        .map_err(|_| msg("Steam antwortet nicht rechtzeitig", &[]))?
        .map_err(|_| msg("Steam-Antwort verloren", &[]))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusDto {
    steam: SteamStatus,
    /// Gültiger DayZ-Ordner oder None, dann fragt die Oberfläche danach
    dayz_dir: Option<String>,
    version: &'static str,
    /// Installierte DayZ-Version, z. B. "1.30.164484"
    game_version: Option<String>,
    /// Ist DayZ Experimental installiert, und in welcher Version?
    exp: bool,
    exp_version: Option<String>,
}

/// Eingetragener Ordner, wenn er gültig ist; sonst selbst suchen (Steam,
/// Registry, Steam-Bibliotheken) und das Ergebnis eintragen.
fn resolve_dayz_dir(app: &App, from_steam: Option<&str>) -> Option<PathBuf> {
    let custom = app.store.data.lock().ok()?.settings.dayz_dir.trim().to_string();
    if !custom.is_empty() && dayz::is_dayz_dir(std::path::Path::new(&custom)) {
        return Some(PathBuf::from(custom));
    }
    let found = from_steam
        .map(PathBuf::from)
        .filter(|p| dayz::is_dayz_dir(p))
        .or_else(dayz::find_dayz_dir)?;
    remember_dayz_dir(&app.store, &found);
    Some(found)
}

fn remember_dayz_dir(store: &Store, dir: &std::path::Path) {
    let changed = store
        .data
        .lock()
        .map(|mut d| {
            let v = dir.to_string_lossy().into_owned();
            let c = d.settings.dayz_dir != v;
            d.settings.dayz_dir = v;
            c
        })
        .unwrap_or(false);
    if changed {
        let _ = store.save();
    }
}

#[tauri::command]
async fn status(app: State<'_, App>) -> Result<StatusDto, String> {
    let steam = ask(&app.steam, 5, Cmd::Status).await.unwrap_or(SteamStatus {
        ready: false,
        error: Some(msg("Steam startet noch", &[])),
        persona: None,
        dayz_dir: None,
    });
    let dir = resolve_dayz_dir(&app, steam.dayz_dir.as_deref());
    Ok(StatusDto {
        steam,
        game_version: dir.as_deref().and_then(dayz::game_version),
        exp: app.exp.is_some(),
        exp_version: app.exp.as_deref().and_then(dayz::game_version),
        dayz_dir: dir.map(|d| d.to_string_lossy().into_owned()),
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// Vom Nutzer gewählten Ordner prüfen und eintragen. Nimmt auch einen
/// Unterordner oder die Datei DayZ_x64.exe selbst.
#[tauri::command]
fn set_dayz_dir(app: State<'_, App>, path: String) -> Result<String, String> {
    let mut p = PathBuf::from(path.trim());
    if p.is_file() {
        p.pop();
    }
    let dir = p
        .ancestors()
        .find(|d| dayz::is_dayz_dir(d))
        .map(PathBuf::from)
        .ok_or_else(|| msg("In diesem Ordner liegt kein DayZ (DayZ_x64.exe fehlt).", &[]))?;
    remember_dayz_dir(&app.store, &dir);
    Ok(dir.to_string_lossy().into_owned())
}

/// Ordner neu suchen lassen, unabhängig vom eingetragenen.
#[tauri::command]
fn detect_dayz_dir(app: State<'_, App>) -> Option<String> {
    let found = dayz::find_dayz_dir()?;
    remember_dayz_dir(&app.store, &found);
    Some(found.to_string_lossy().into_owned())
}

/// Steam-Liste neu anfordern (findet neue Server) und alle bekannten Server
/// direkt abfragen. Gibt zurück, ob die direkte Abfrage gestartet wurde.
#[tauri::command]
fn refresh_servers(handle: AppHandle, app: State<'_, App>) -> Result<bool, String> {
    app.steam.send(Cmd::RefreshList(app.exp.is_some()))?;
    Ok(start_probe(handle, app.known.clone()))
}

#[tauri::command]
async fn ping_server(app: State<'_, App>, key: String) -> Result<Option<ServerDto>, String> {
    let addr = steam::parse_key(&key).ok_or_else(|| msg("Ungültige Adresse", &[]))?;
    // Erst selbst fragen: das geht schneller und auch ohne Steam
    let mut s = a2s::infos(vec![addr]).await;
    if s.is_empty() {
        s.extend(ask(&app.steam, 8, |tx| Cmd::Ping(addr, tx)).await?);
    }
    app.known.honest(&mut s);
    Ok(s.pop())
}

/// Länge der Spielerliste je Server. Wer nicht antwortet, fehlt.
#[tauri::command]
async fn player_lists(keys: Vec<String>) -> HashMap<String, usize> {
    let addrs = keys.iter().filter_map(|k| steam::parse_key(k)).collect();
    a2s::player_lists(addrs).await.into_iter().map(|(a, n)| (a.to_string(), n)).collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModInfo {
    workshop_id: String,
    name: String,
    title: Option<String>,
    preview: Option<String>,
    size: Option<u64>,
    installed: bool,
    subscribed: bool,
    needs_update: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    mods: Vec<ModInfo>,
    rules: Vec<(String, String)>,
    /// Summe der Mods, die noch geladen werden müssen (Bytes)
    missing_bytes: u64,
}

async fn server_mods(app: &App, key: &str) -> Result<(Vec<ModRef>, Vec<(String, String)>), String> {
    let addr = steam::parse_key(key).ok_or_else(|| msg("Ungültige Adresse", &[]))?;
    let rules = ask(&app.steam, 10, |tx| Cmd::Rules(addr, tx)).await??;
    let mods = dayz_rules::parse_mods(&rules);
    app.mods.learn(key, &mods);
    let text = rules
        .iter()
        .filter(|(k, _)| k.len() > 2 && k.iter().all(|b| b.is_ascii_graphic()))
        .map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), String::from_utf8_lossy(v).into_owned()))
        .collect();
    Ok((mods, text))
}

#[tauri::command]
async fn server_details(app: State<'_, App>, key: String) -> Result<Details, String> {
    let (mods, rules) = server_mods(&app, &key).await?;
    let ids: Vec<u64> = mods.iter().map(|m| m.workshop_id).collect();
    let states = ask(&app.steam, 5, |tx| Cmd::ModStates(ids.clone(), tx)).await.unwrap_or_default();
    let by_id: HashMap<String, ModState> = states.into_iter().map(|s| (s.workshop_id.clone(), s)).collect();
    let ready = |id: u64| by_id.get(&id.to_string()).is_some_and(|s| s.installed && !s.needs_update);
    let missing: Vec<u64> = ids.iter().copied().filter(|id| *id != 0 && !ready(*id)).collect();
    let (meta, sizes) = tokio::join!(ask(&app.steam, 15, |tx| Cmd::ModMeta(ids.clone(), tx)), mods::workshop_sizes(&missing));
    let meta = meta.unwrap_or_default();
    let mut missing_bytes = 0;
    let mods = mods
        .into_iter()
        .map(|m| {
            let st = by_id.get(&m.workshop_id.to_string());
            let (title, steam_size, preview) = match meta.get(&m.workshop_id) {
                Some(w) => (Some(w.title.clone()), Some(w.size), w.preview.clone()),
                None => (None, None, None),
            };
            let installed = ready(m.workshop_id);
            let size = if installed { st.and_then(|s| s.size) } else { sizes.get(&m.workshop_id).copied() }
                .or(steam_size)
                .filter(|n| *n > 0);
            if !installed {
                missing_bytes += size.unwrap_or(0);
            }
            ModInfo {
                workshop_id: m.workshop_id.to_string(),
                name: m.name,
                title,
                preview,
                size,
                installed,
                subscribed: st.map(|s| s.subscribed).unwrap_or(false),
                needs_update: st.map(|s| s.needs_update).unwrap_or(false),
            }
        })
        .collect();
    Ok(Details { mods, rules, missing_bytes })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    stage: &'static str,
    done: usize,
    total: usize,
    bytes: u64,
    bytes_total: u64,
    current: Option<String>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Mods laden, einbinden und DayZ starten.
#[tauri::command]
async fn play(
    handle: AppHandle,
    app: State<'_, App>,
    key: String,
    name: String,
    map: String,
    game_port: u16,
    password: Option<String>,
    remember: Option<bool>,
) -> Result<(), String> {
    let starting = app.game.state.lock().is_ok_and(|g| matches!(g.phase, game::Phase::Starting | game::Phase::Joining));
    if starting || app.busy.swap(true, Ordering::SeqCst) {
        return Err(msg("Es wird schon ein Server gestartet", &[]));
    }
    app.cancel.store(false, Ordering::SeqCst);
    // Nichts eingetippt: das gemerkte Passwort nehmen, falls es eines gibt
    let typed = password.filter(|p| !p.is_empty());
    let saved = app.store.data.lock().is_ok_and(|d| d.passwords.contains(&key));
    let password = typed.clone().or_else(|| passwords::get(&key).filter(|_| saved));
    let res = play_inner(&handle, &app, &key, &name, &map, game_port, password).await;
    if let (Ok(()), Some(p)) = (&res, typed) {
        remember_password(&app, &key, remember.unwrap_or(false).then_some(p.as_str()));
    }
    app.busy.store(false, Ordering::SeqCst);
    let _ = handle.emit("play:progress", Progress { stage: "idle", done: 0, total: 0, bytes: 0, bytes_total: 0, current: None });
    res
}

/// Passwort merken oder (None) vergessen.
fn remember_password(app: &App, key: &str, password: Option<&str>) {
    let stored = password.is_some_and(|p| passwords::set(key, p));
    if !stored {
        passwords::forget(key);
    }
    let _ = app.store.change(|d| {
        d.passwords.retain(|k| k != key);
        if stored {
            d.passwords.push(key.to_string());
        }
    });
}

#[tauri::command]
fn forget_password(app: State<'_, App>, key: String) {
    remember_password(&app, &key, None);
}

#[allow(clippy::too_many_arguments)]
async fn play_inner(
    handle: &AppHandle,
    app: &App,
    key: &str,
    name: &str,
    map: &str,
    game_port: u16,
    password: Option<String>,
) -> Result<(), String> {
    let emit = |p: Progress| {
        let _ = handle.emit("play:progress", p);
    };
    emit(Progress { stage: "rules", done: 0, total: 0, bytes: 0, bytes_total: 0, current: None });
    let (mods, _) = server_mods(app, key).await?;
    let ids: Vec<u64> = mods.iter().map(|m| m.workshop_id).collect();

    let mut folders: HashMap<u64, PathBuf> = HashMap::new();
    if !ids.is_empty() {
        app.steam.send(Cmd::Ensure(ids.clone()))?;
        loop {
            if app.cancel.load(Ordering::SeqCst) {
                return Err(msg("Abgebrochen", &[]));
            }
            let states = ask(&app.steam, 5, |tx| Cmd::ModStates(ids.clone(), tx)).await?;
            let ready: Vec<&ModState> = states
                .iter()
                .filter(|s| s.installed && !s.needs_update && s.folder.is_some())
                .collect();
            let (bytes, bytes_total) = states
                .iter()
                .filter(|s| s.downloading)
                .fold((0, 0), |(a, b), s| (a + s.downloaded, b + s.total));
            let current = states
                .iter()
                .find(|s| s.downloading && s.total > 0)
                .and_then(|s| mods.iter().find(|m| m.workshop_id.to_string() == s.workshop_id))
                .map(|m| m.name.clone());
            emit(Progress {
                stage: "download",
                done: ready.len(),
                total: ids.len(),
                bytes,
                bytes_total,
                current,
            });
            if ready.len() == ids.len() {
                for s in states {
                    if let (Ok(id), Some(f)) = (s.workshop_id.parse::<u64>(), s.folder) {
                        folders.insert(id, PathBuf::from(f));
                    }
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    emit(Progress { stage: "launch", done: ids.len(), total: ids.len(), bytes: 0, bytes_total: 0, current: None });
    let steam_status = ask(&app.steam, 5, Cmd::Status).await?;
    let exp = app.known.map.lock().is_ok_and(|m| m.get(key).is_some_and(|s| s.exp));
    let dir = if exp {
        app.exp.clone().ok_or_else(|| msg("Dieser Server läuft mit DayZ Experimental. Installiere es zuerst in Steam.", &[]))?
    } else {
        resolve_dayz_dir(app, steam_status.dayz_dir.as_deref())
            .ok_or_else(|| msg("DayZ-Installation nicht gefunden. Bitte in den Einstellungen angeben.", &[]))?
    };
    let mod_paths = dayz::link_mods(&dir, &mods, &folders)?;
    let addr = steam::parse_key(key).ok_or_else(|| msg("Ungültige Adresse", &[]))?;
    let settings = app.store.data.lock().map_err(|e| e.to_string())?.settings.clone();
    let ip = addr.ip().to_string();
    let flags = settings.launch.flags();
    let args = dayz::build_args(&dayz::LaunchArgs {
        ip: &ip,
        game_port,
        query_port: addr.port(),
        mod_paths: &mod_paths,
        profile_name: Some(settings.profile_name.as_str()),
        password: password.as_deref(),
        flags: &flags,
        custom: &settings.custom_params,
        skip_battleye: settings.launch.skip_battleye,
    });
    if game::find_dayz().is_some() {
        return Err(msg("DayZ läuft noch. Beende es und klick dann noch einmal.", &[]));
    }
    let at = SystemTime::now();
    dayz::launch(&dir, &args, settings.launch.skip_battleye, settings.launch.run_as_admin, exp)?;
    app.mods.save();
    app.store.add_history(HistoryEntry { key: key.into(), name: name.into(), map: map.into(), at: now() })?;
    // Ab hier verfolgt watch_game den Start. Den ersten Stand gleich melden,
    // damit das Startfenster ohne Lücke stehen bleibt.
    let server = game::ServerRef { key: key.into(), name: Some(name.into()), map: Some(map.into()) };
    if let Ok(mut l) = app.game.launch.lock() {
        *l = Some(game::Launch { server: server.clone(), at });
    }
    publish_game(handle, app, game::GameState { phase: game::Phase::Starting, pct: 0, server: Some(server), since: None, ended: None });
    Ok(())
}

/* ----------------------------------------------------------- Spielstatus */

/// Neuen Stand merken und nur bei einer Änderung an die Oberfläche melden.
fn publish_game(handle: &AppHandle, app: &App, state: game::GameState) {
    let Ok(mut cur) = app.game.state.lock() else { return };
    if *cur != state {
        *cur = state.clone();
        let _ = handle.emit("game:state", state);
    }
}

#[tauri::command]
fn game_state(app: State<'_, App>) -> Result<game::GameState, String> {
    Ok(app.game.state.lock().map_err(|e| e.to_string())?.clone())
}

/// Läuft, solange der Launcher offen ist: DayZ-Prozess und Log beobachten.
async fn watch_game(handle: AppHandle) {
    let app = handle.state::<App>();
    let mut mon = game::Monitor::default();
    loop {
        let launch = app.game.launch.lock().ok().and_then(|l| l.clone());
        let (custom, dayz_dir, times) = match app.store.data.lock() {
            Ok(d) => (d.settings.custom_params.clone(), PathBuf::from(d.settings.dayz_dir.trim()), d.launch_times),
            Err(_) => return,
        };
        let dir = game::log_dir(&custom, &dayz_dir);
        let mut t = mon.tick(launch.as_ref(), dir.as_deref(), times.unwrap_or(game::DEFAULT_TIMES));
        if t.state.server.is_none() {
            t.state.server = t.target.and_then(|(ip, gp, qp)| resolve_server(&app.known, ip, gp, qp));
        }
        if t.ask_steam {
            if let Ok(Some(Some((ip, gp, qp)))) = ask(&app.steam, 3, Cmd::MyGame).await {
                t.state.phase = game::Phase::Playing;
                t.state.server = resolve_server(&app.known, ip, gp, qp);
                // Ohne Log ist das der einzige Hinweis, dass gespielt wird
                t.track.get_or_insert(game::Track { log: None, visits: Vec::new(), launched: None, target: None });
            }
        }
        let account = playtime::steam_account();
        let resolve = |(ip, gp, qp): game::Addr| resolve_server(&app.known, ip, gp, qp);
        let mut change = app.ledger.step(account.as_deref(), t.track.as_ref(), app.docs.as_deref(), &resolve, SystemTime::now());
        if t.ask_steam && app.ledger.needs_server() {
            if let Some(s) = t.state.server.clone() {
                if app.ledger.assign_open(s) {
                    change = playtime::Change::Sessions;
                }
            }
        }
        if change != playtime::Change::None {
            let _ = handle.emit("playtime:changed", app.ledger.summary());
        }
        if let Some(m) = t.measured.filter(|m| Some(*m) != times && launch.is_some()) {
            if let Ok(mut d) = app.store.data.lock() {
                d.launch_times = Some(m);
            }
            let _ = app.store.save();
        }
        let phase = t.state.phase;
        // Wurde inzwischen neu gestartet, ist dieser Stand überholt.
        let same = app.game.launch.lock().is_ok_and(|mut l| {
            let same = l.as_ref().map(|x| x.at) == launch.as_ref().map(|x| x.at);
            if same && phase == game::Phase::Idle {
                *l = None;
            }
            same
        });
        if same {
            publish_game(&handle, &app, t.state);
        }
        let starting = matches!(phase, game::Phase::Starting | game::Phase::Joining);
        tokio::time::sleep(Duration::from_millis(if starting { 500 } else { 2000 })).await;
    }
}

/// Spielzeit je Server für das angemeldete Steam-Konto
#[tauri::command]
fn playtime_summary(app: State<'_, App>) -> playtime::Summary {
    app.ledger.summary()
}

/// Steam-Freunde: wer spielt DayZ und auf welchem Server.
#[tauri::command]
async fn friends(app: State<'_, App>) -> Result<Vec<steam::FriendDto>, String> {
    ask(&app.steam, 5, Cmd::Friends).await
}

#[tauri::command]
async fn friend_avatars(app: State<'_, App>, ids: Vec<String>) -> Result<HashMap<String, String>, String> {
    let ids: Vec<u64> = ids.iter().filter_map(|i| i.parse().ok()).collect();
    ask(&app.steam, 5, |tx| Cmd::Avatars(ids, tx)).await
}

/* ---------------------------------------------------------------- Konto */

#[tauri::command]
fn account_status(app: State<'_, App>) -> bool {
    app.account.linked()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkInfo {
    user_code: String,
    url: String,
}

/// Kopplung starten: Code holen, Bestätigungsseite im Browser öffnen und im
/// Hintergrund nachfragen. Ergebnis kommt als Event "account:linked" oder
/// "account:link-failed".
#[tauri::command]
async fn account_link(handle: AppHandle, app: State<'_, App>) -> Result<LinkInfo, String> {
    use tauri_plugin_opener::OpenerExt;
    let machine = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
    let st = account::link_start(&machine).await?;
    let gen = app.account.link_gen.fetch_add(1, Ordering::SeqCst) + 1;
    if !(cfg!(debug_assertions) && std::env::var_os("DZ_NO_BROWSER").is_some()) {
        let _ = handle.opener().open_url(st.verification_url.clone(), None::<&str>);
    }
    let h = handle.clone();
    let device = st.device_code.clone();
    let every = Duration::from_secs(st.interval.clamp(1, 10));
    let until = Instant::now() + Duration::from_secs(st.expires_in.min(30 * 60));
    tauri::async_runtime::spawn(async move {
        while Instant::now() < until {
            tokio::time::sleep(every).await;
            let app = h.state::<App>();
            if app.account.link_gen.load(Ordering::SeqCst) != gen {
                return; // abgebrochen oder neu gestartet
            }
            match account::link_poll(&device).await {
                Ok((s, Some(token), name)) if s == "approved" => {
                    app.account.set_token(Some(token));
                    let _ = h.emit("account:linked", name);
                    return;
                }
                Ok((s, _, _)) if s == "denied" || s == "expired" => {
                    let _ = h.emit("account:link-failed", s);
                    return;
                }
                _ => {} // pending oder kurz nicht erreichbar: weiter warten
            }
        }
        let _ = h.emit("account:link-failed", "expired");
    });
    Ok(LinkInfo { user_code: st.user_code, url: st.verification_url })
}

#[tauri::command]
fn account_cancel_link(app: State<'_, App>) {
    app.account.link_gen.fetch_add(1, Ordering::SeqCst);
}

/// Eigener Server aus Steam-Adresse: zuerst per Query-Port, sonst per Game-Port.
fn resolve_server(known: &Known, ip: std::net::Ipv4Addr, gp: u16, qp: u16) -> Option<game::ServerRef> {
    let map = known.map.lock().ok()?;
    let ip_s = ip.to_string();
    let found = (qp != 0 && qp != 0xFFFF)
        .then(|| map.get(&format!("{ip_s}:{qp}")))
        .flatten()
        .or_else(|| map.values().find(|s| s.ip == ip_s && s.game_port == gp));
    match found {
        Some(s) => Some(game::ServerRef { key: s.key.clone(), name: Some(s.name.clone()), map: Some(s.map.clone()) }),
        None if qp != 0 && qp != 0xFFFF => Some(game::ServerRef { key: format!("{ip_s}:{qp}"), name: None, map: None }),
        None => None,
    }
}

/// Alle 30 s aus der Oberfläche: eigenen Status melden, Freunde holen.
/// Wo gespielt wird, sagt Steam. Meldet Steam keinen Server, DayZ läuft aber,
/// gilt der zuletzt über den Launcher gestartete Server (höchstens 12 h alt).
#[tauri::command]
async fn account_sync(app: State<'_, App>) -> Result<serde_json::Value, String> {
    if !app.account.linked() {
        return Ok(serde_json::json!({ "linked": false }));
    }
    let game = ask(&app.steam, 3, Cmd::MyGame).await.ok().flatten();
    let from_steam = match game {
        Some(Some((ip, gp, qp))) => resolve_server(&app.known, ip, gp, qp).and_then(|s| serde_json::to_value(s).ok()),
        _ => None,
    };
    let server = from_steam.or_else(|| {
        if game::find_dayz().is_none() {
            return None;
        }
        let d = app.store.data.lock().ok()?;
        let h = d.history.first()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        (now.saturating_sub(h.at) < 12 * 3600)
            .then(|| serde_json::json!({ "key": h.key, "name": h.name, "map": h.map }))
    });
    match app.account.call("sync", serde_json::json!({ "server": server })).await {
        Ok(mut v) => {
            v["linked"] = serde_json::Value::Bool(true);
            Ok(v)
        }
        Err(account::ApiError::Unauthorized) => Ok(serde_json::json!({ "linked": false })),
        Err(e) => Err(e.into()),
    }
}

#[tauri::command]
async fn account_friend_request(app: State<'_, App>, code: String) -> Result<String, String> {
    let v = app.account.call("friends/request", serde_json::json!({ "code": code })).await?;
    Ok(v.get("result").and_then(|r| r.as_str()).unwrap_or("sent").to_string())
}

#[tauri::command]
async fn account_friend_respond(app: State<'_, App>, user_id: String, accept: bool) -> Result<(), String> {
    app.account.call("friends/respond", serde_json::json!({ "userId": user_id, "accept": accept })).await?;
    Ok(())
}

#[tauri::command]
async fn account_friend_remove(app: State<'_, App>, user_id: String) -> Result<(), String> {
    app.account.call("friends/remove", serde_json::json!({ "userId": user_id })).await?;
    Ok(())
}

#[tauri::command]
async fn account_set_hidden(app: State<'_, App>, hidden: bool) -> Result<(), String> {
    app.account.call("settings", serde_json::json!({ "hidden": hidden })).await?;
    Ok(())
}

/// Abmelden: Schlüssel auf dem Server widerrufen (best effort) und lokal löschen.
#[tauri::command]
async fn account_logout(app: State<'_, App>) -> Result<(), String> {
    let _ = app.account.call("logout", serde_json::json!({})).await;
    app.account.set_token(None);
    Ok(())
}

/// Öffnet den Steam-Chat mit einem Freund (steam://friends/message/<id>).
#[tauri::command]
fn open_steam_chat(handle: tauri::AppHandle, steam_id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if steam_id.is_empty() || !steam_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(msg("Ungültige Steam-ID", &[]));
    }
    handle
        .opener()
        .open_url(format!("steam://friends/message/{steam_id}"), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Workshop-Seite eines Mods im Steam-Client öffnen.
#[tauri::command]
fn open_workshop(handle: tauri::AppHandle, id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(msg("Ungültige Workshop-ID", &[]));
    }
    handle
        .opener()
        .open_url(format!("steam://url/CommunityFilePage/{id}"), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Steam prüft alle Dateien von DayZ und allen Mods und ersetzt beschädigte.
#[tauri::command]
fn steam_verify(handle: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    handle
        .opener()
        .open_url(format!("steam://validate/{}", steam::DAYZ_APP_ID), None::<&str>)
        .map_err(|e| e.to_string())
}

/* --------------------------------------------------- Links und Freiplätze */

/// Einen Server zum Beitreten zeigen. Die Oberfläche holt ihn per `take_join`.
fn offer_join(handle: &AppHandle, key: String) {
    if let Ok(mut j) = handle.state::<App>().join.lock() {
        *j = Some(key);
    }
    let _ = handle.emit("join", ());
}

#[tauri::command]
fn take_join(app: State<'_, App>) -> Option<String> {
    app.join.lock().ok()?.take()
}

/// Bescheid sagen, sobald auf dem Server ein Platz frei ist, oder nicht mehr.
#[tauri::command]
fn watch_slot(app: State<'_, App>, key: String, name: String, on: bool) -> Result<(), String> {
    steam::parse_key(&key).ok_or_else(|| msg("Ungültige Adresse", &[]))?;
    app.store.change(|d| {
        d.watch.retain(|w| w.key != key);
        if on {
            d.watch.push(Watch { key, name, at: now() });
            let extra = d.watch.len().saturating_sub(slots::MAX_WATCHES);
            d.watch.drain(..extra);
        }
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SlotFree {
    key: String,
    name: String,
    players: i32,
    max_players: i32,
}

async fn watch_slots(handle: AppHandle) {
    let app = handle.state::<App>();
    slots::run(&app.store, |w, s| {
        let _ = handle.emit("slot:free", SlotFree { key: w.key.clone(), name: w.name.clone(), players: s.players, max_players: s.max_players });
        if let Some(win) = handle.get_webview_window("main") {
            let _ = win.request_user_attention(Some(tauri::UserAttentionType::Critical));
        }
        let text = app.store.data.lock().map(|d| d.tray.clone()).unwrap_or_default();
        let h = handle.clone();
        slots::toast(&handle.config().identifier, &text, &w.name, &s, move || {
            background::show_window(&h);
            offer_join(&h, w.key.clone());
        });
    })
    .await;
}

#[tauri::command]
fn cancel_play(app: State<'_, App>) {
    app.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn listed() -> Result<Vec<listing::Listed>, String> {
    listing::fetch().await
}

#[tauri::command]
fn get_data(app: State<'_, App>) -> Result<Data, String> {
    Ok(app.store.data.lock().map_err(|e| e.to_string())?.clone())
}

#[tauri::command]
fn save_settings(app: State<'_, App>, settings: Settings) -> Result<(), String> {
    app.store.data.lock().map_err(|e| e.to_string())?.settings = settings;
    app.store.save()
}

#[tauri::command]
fn toggle_favorite(app: State<'_, App>, key: String) -> Result<bool, String> {
    app.store.toggle_favorite(&key)
}

#[tauri::command]
fn toggle_hidden(app: State<'_, App>, key: String) -> Result<bool, String> {
    app.store.toggle_hidden(&key)
}

/// Welche Mods laden diese Server? Fragt nur, wessen Liste fehlt oder alt ist.
#[tauri::command]
async fn mod_index(app: State<'_, App>, keys: Vec<String>) -> Result<mods::IndexDto, String> {
    Ok(app.mods.refresh(&keys).await)
}

/// Nur in der Entwicklerversion: DZ_DRY_MODS=1 spielt Reparieren und Entfernen
/// nur vor, damit sich die Oberfläche ohne Eingriff in Steam prüfen lässt.
fn dry_mods() -> bool {
    cfg!(debug_assertions) && std::env::var_os("DZ_DRY_MODS").is_some()
}

fn no_dayz() -> Result<(), String> {
    match game::find_dayz() {
        Some(_) => Err(msg("DayZ läuft noch. Beende es und klick dann noch einmal.", &[])),
        None => Ok(()),
    }
}

/// Einen Mod neu laden. Fortschritt kommt als "mods:repair".
#[tauri::command]
async fn repair_mod(handle: AppHandle, app: State<'_, App>, id: String) -> Result<(), String> {
    let id: u64 = id.parse().map_err(|_| msg("Ungültige Workshop-ID", &[]))?;
    no_dayz()?;
    if app.busy.swap(true, Ordering::SeqCst) {
        return Err(msg("Der Launcher lädt gerade schon Mods.", &[]));
    }
    app.cancel.store(false, Ordering::SeqCst);
    let emit = |p: mods::RepairProgress| {
        let _ = handle.emit("mods:repair", p);
    };
    let res = if dry_mods() {
        for i in 1..=10 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            emit(mods::RepairProgress { id: id.to_string(), bytes: i * 10, total: 100 });
        }
        Ok(())
    } else {
        mods::repair(&app.steam, id, &app.cancel, emit).await
    };
    app.busy.store(false, Ordering::SeqCst);
    res
}

/// Mods abbestellen und aus dem DayZ-Ordner aushängen. Steam löscht die Dateien
/// selbst, sobald der Launcher zu ist. Zurück kommen die entfernten.
#[tauri::command]
async fn remove_mods(app: State<'_, App>, ids: Vec<String>) -> Result<Vec<String>, String> {
    let ids: Vec<u64> = ids.iter().filter_map(|i| i.parse().ok()).collect();
    no_dayz()?;
    if app.busy.swap(true, Ordering::SeqCst) {
        return Err(msg("Der Launcher lädt gerade schon Mods.", &[]));
    }
    let res = remove_inner(&app, ids).await;
    app.busy.store(false, Ordering::SeqCst);
    res
}

async fn remove_inner(app: &App, ids: Vec<u64>) -> Result<Vec<String>, String> {
    if dry_mods() {
        return Ok(ids.iter().map(u64::to_string).collect());
    }
    let states = ask(&app.steam, 5, |tx| Cmd::ModStates(ids.clone(), tx)).await?;
    let gone = ask(&app.steam, 30, |tx| Cmd::Unsubscribe(ids, tx)).await?;
    // Steam führt einen abbestellten Mod noch kurz in der eigenen Liste. Ohne
    // Warten stünde er danach weiter auf der Mod-Seite.
    for _ in 0..25 {
        let left = ask(&app.steam, 5, Cmd::Subscribed).await?;
        if !gone.iter().any(|id| left.contains(id)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let gone: Vec<String> = gone.iter().map(u64::to_string).collect();
    let dirs: Vec<PathBuf> = resolve_dayz_dir(app, None).into_iter().chain(app.exp.clone()).collect();
    for s in states.iter().filter(|s| gone.contains(&s.workshop_id)) {
        if let Some(f) = &s.folder {
            dirs.iter().for_each(|d| dayz::unlink_mod(d, std::path::Path::new(f)));
        }
    }
    Ok(gone)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstalledMod {
    workshop_id: String,
    title: Option<String>,
    preview: Option<String>,
    size: u64,
    installed: bool,
    needs_update: bool,
    /// Dateien fehlen oder sind abgeschnitten
    damaged: bool,
    folder: Option<String>,
}

#[tauri::command]
async fn installed_mods(app: State<'_, App>) -> Result<Vec<InstalledMod>, String> {
    let ids = ask(&app.steam, 5, Cmd::Subscribed).await?;
    let states = ask(&app.steam, 5, |tx| Cmd::ModStates(ids.clone(), tx)).await?;
    // Während ein Mod repariert wird, liegt sein alter Stand mit Absicht zur Seite.
    let busy = app.busy.load(Ordering::SeqCst);
    let (states, broken) = tauri::async_runtime::spawn_blocking(move || {
        if !busy {
            mods::recover(&states);
        }
        let broken: std::collections::HashSet<String> =
            states.iter().filter(|s| !busy && mods::damaged(s)).map(|s| s.workshop_id.clone()).collect();
        (states, broken)
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut meta = HashMap::new();
    for chunk in ids.chunks(50) {
        if let Ok(m) = ask(&app.steam, 15, |tx| Cmd::ModMeta(chunk.to_vec(), tx)).await {
            meta.extend(m);
        }
    }
    let mut out: Vec<InstalledMod> = states
        .into_iter()
        .map(|s| {
            let id: u64 = s.workshop_id.parse().unwrap_or(0);
            let (title, preview) = match meta.get(&id) {
                Some(w) => (Some(w.title.clone()), w.preview.clone()),
                None => (None, None),
            };
            InstalledMod {
                title,
                preview,
                size: s.size.unwrap_or(0),
                installed: s.installed,
                needs_update: s.needs_update,
                damaged: broken.contains(&s.workshop_id),
                folder: s.folder,
                workshop_id: s.workshop_id,
            }
        })
        .collect();
    out.sort_by(|a, b| b.size.cmp(&a.size));
    Ok(out)
}

fn exp_dir() -> Option<PathBuf> {
    // Nur in der Entwicklerversion: anderer Ordner, um die Anzeige ohne
    // installiertes DayZ Experimental zu prüfen
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("DZ_EXP_DIR") {
        return Some(PathBuf::from(d));
    }
    dayz::find_exp_dir()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    START.get_or_init(std::time::Instant::now);
    perf("start");
    let has = |flag: &str| std::env::args().skip(1).any(|a| a == flag);
    if has("--my-game") {
        steam::print_my_game();
    }
    let join = link::from_args();
    if !instance::has_host() {
        if instance::show_running(join.as_deref()) {
            return;
        }
        // None: ohne eigenen Fensterprozess läuft das Fenster gleich hier.
        if let Some(to_background) = instance::host_window(join.as_deref()) {
            if to_background && instance::claim_background() {
                background::run(tauri::generate_context!());
            }
            return;
        }
    }
    if !instance::claim_window() {
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Pending::default())
        .setup(move |app| {
            let dir = app.path().app_data_dir()?;
            let known = Arc::new(Known::load(&dir));
            // Bekannte Server sofort abfragen, Steam braucht noch eine Sekunde.
            start_probe(app.handle().clone(), known.clone());
            let (h1, h2) = (app.handle().clone(), app.handle().clone());
            let (k1, k2) = (known.clone(), known.clone());
            let steam = steam::spawn(steam::ListSink {
                on_batch: Box::new(move |batch| {
                    let _ = h1.emit("servers:batch", k1.take(batch));
                }),
                on_done: Box::new(move |n| {
                    k2.save();
                    let _ = h2.emit("servers:done", n);
                    measure_routes(h2.clone(), k2.clone());
                }),
            });
            let account = account::Account::load(&dir);
            let ledger = playtime::Ledger::load(&dir);
            let mods = mods::Index::load(&dir);
            let store = Store::load(dir);
            // DayZ-Ordner gleich beim Start suchen und eintragen
            let saved = store.data.lock().map(|d| d.settings.dayz_dir.clone()).unwrap_or_default();
            if !dayz::is_dayz_dir(std::path::Path::new(saved.trim())) {
                if let Some(found) = dayz::find_dayz_dir() {
                    remember_dayz_dir(&store, &found);
                }
            }
            app.manage(App {
                account,
                known,
                steam,
                store,
                cancel: AtomicBool::new(false),
                busy: AtomicBool::new(false),
                game: game::Shared::default(),
                ledger,
                docs: app.path().document_dir().ok(),
                mods,
                exp: exp_dir(),
                join: Mutex::new(join.clone()),
                leaving: AtomicBool::new(false),
            });
            // Das Fenster steht in tauri.conf.json auf create: false, damit der
            // Hintergrundprozess keines bekommt.
            let conf = app.config().app.windows[0].clone();
            tauri::WebviewWindowBuilder::from_config(app.handle(), &conf)?.build()?;
            let tray = app.state::<App>().store.data.lock().map(|d| d.tray.clone()).unwrap_or_default();
            background::window_tray(app.handle(), &tray)?;
            let h = app.handle().clone();
            instance::on_show(move || {
                background::show_window(&h);
                if let Some(key) = link::collect() {
                    offer_join(&h, key);
                }
            });
            tauri::async_runtime::spawn(watch_game(app.handle().clone()));
            tauri::async_runtime::spawn(watch_slots(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                background::close_window(w.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            playtime_summary,
            listing::player_history,
            background::set_tray_text,
            status,
            refresh_servers,
            cached_servers,
            set_dayz_dir,
            detect_dayz_dir,
            friends,
            friend_avatars,
            open_steam_chat,
            open_workshop,
            account_status,
            account_link,
            account_cancel_link,
            account_sync,
            account_friend_request,
            account_friend_respond,
            account_friend_remove,
            account_set_hidden,
            account_logout,
            update::update_check,
            update::update_install,
            update::app_version,
            update::update_channel,
            ping_server,
            player_lists,
            server_details,
            play,
            cancel_play,
            game_state,
            listed,
            get_data,
            save_settings,
            toggle_favorite,
            toggle_hidden,
            installed_mods,
            mod_index,
            repair_mod,
            remove_mods,
            steam_verify,
            forget_password,
            watch_slot,
            take_join,
            perf_mark
        ])
        .build(tauri::generate_context!())
        .expect("Launcher konnte nicht starten")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                hard_exit(0);
            }
        });
}

/// Beim normalen Beenden räumt die Steam-DLL ihre Netzwerk-Sockets in einer
/// Reihenfolge ab, die mit offenen Server-Abfragen abstürzt
/// (STATUS_STACK_BUFFER_OVERRUN). Alles Wichtige ist da schon gespeichert,
/// deshalb endet der Prozess hier ohne DLL-Abbau.
pub(crate) fn hard_exit(code: u32) -> ! {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn TerminateProcess(h: isize, code: u32) -> i32;
        }
        TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::exit(code as i32)
}

#[cfg(test)]
mod ping_tests {
    #[test]
    fn far_server_behind_near_cache() {
        // Ground Zero US2 am 01.01.2027: Abfrage 5 ms, Weg zur IP 100 ms
        let d = b"\xFF\xFF\xFF\xFFI\x11US2\0enoch\0dayz\0DayZ\0\0\0\x01\x3c\0dw\0\x011.30.164484\0\0";
        let mut s = super::a2s::parse_info(d, "1.2.3.4:27017".parse().unwrap(), std::time::Duration::from_millis(5)).unwrap();
        super::honest_ping(&mut s, Some(100));
        assert_eq!((s.ping, s.query_ping), (100, Some(5)));
        // Noch einmal angewendet ändert sich nichts, ohne Messung gilt wieder die Abfrage
        super::honest_ping(&mut s, Some(100));
        assert_eq!((s.ping, s.query_ping), (100, Some(5)));
        super::honest_ping(&mut s, None);
        assert_eq!((s.ping, s.query_ping), (5, None));
    }
}

#[cfg(test)]
mod msg_tests {
    #[test]
    fn msg_joins_template_and_args() {
        assert_eq!(super::msg("Abgebrochen", &[]), "Abgebrochen");
        assert_eq!(
            super::msg("Mod {0} ({1}) ist nicht installiert", &[&"CF", &1559212036u64]),
            "Mod {0} ({1}) ist nicht installiert\u{1f}CF\u{1f}1559212036"
        );
    }
}
