//! Mods: welcher Server lädt was, wie groß ist es, ist es heil?
//!
//! - `Index`: Modlisten der Server (direkt per A2S_RULES gefragt), zwischen zwei
//!   Starts in mods.json. Daraus entstehen der Mod-Filter der Serverliste und
//!   die Antwort auf "welche Mods brauche ich noch?".
//! - `workshop_sizes`: echte Größe laut Steam, auch über 2 GB.
//! - `damaged` und `repair`: fehlende oder abgeschnittene Dateien erkennen und
//!   den Mod neu laden.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::dayz_rules::{self, ModRef};
use crate::steam::{self, Cmd, ModState, SteamHandle};
use crate::{a2s, ask, msg};

/* ------------------------------------------------------------ Modlisten */

/// So lange gilt eine Modliste als aktuell
const FRESH: u64 = 12 * 3600;
/// Server, die so lange niemand gefragt hat, fliegen aus der Datei
const FORGET: u64 = 30 * 24 * 3600;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    servers: HashMap<String, Entry>,
    names: HashMap<u64, String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    at: u64,
    ids: Vec<u64>,
}

pub struct Index {
    path: PathBuf,
    data: Mutex<Saved>,
    asking: tokio::sync::Mutex<()>,
}

#[derive(Serialize)]
pub struct ModName {
    id: String,
    name: String,
}

/// Für die Oberfläche: Mods einmal, je Server nur deren Nummern in `mods`
#[derive(Serialize)]
pub struct IndexDto {
    mods: Vec<ModName>,
    servers: HashMap<String, Vec<u32>>,
}

impl Index {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("mods.json");
        let data = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Index { path, data: Mutex::new(data), asking: Default::default() }
    }

    /// Eine frisch gelesene Modliste merken.
    pub fn learn(&self, key: &str, mods: &[ModRef]) {
        if let Ok(mut d) = self.data.lock() {
            for m in mods.iter().filter(|m| m.workshop_id != 0 && !m.name.trim().is_empty()) {
                d.names.insert(m.workshop_id, m.name.trim().to_string());
            }
            // 0 steht für Mods, die nur auf dem Server liegen
            let ids = mods.iter().map(|m| m.workshop_id).filter(|id| *id != 0).collect();
            d.servers.insert(key.to_string(), Entry { at: crate::now(), ids });
        }
    }

    /// Fragt die Server, deren Modliste fehlt oder veraltet ist, und gibt zu
    /// allen `keys` zurück, was bekannt ist. Wer nie geantwortet hat, fehlt.
    pub async fn refresh(&self, keys: &[String]) -> IndexDto {
        {
            let _one = self.asking.lock().await;
            let now = crate::now();
            let old: Vec<_> = self
                .data
                .lock()
                .map(|d| {
                    keys.iter()
                        .filter(|k| d.servers.get(*k).is_none_or(|e| now.saturating_sub(e.at) > FRESH))
                        .filter_map(|k| steam::parse_key(k))
                        .collect()
                })
                .unwrap_or_default();
            if !old.is_empty() {
                let (n, t) = (old.len(), Instant::now());
                let got = a2s::rules(old).await;
                crate::perf(&format!("mod lists: {} of {n} in {:?}", got.len(), t.elapsed()));
                for (addr, rules) in &got {
                    self.learn(&addr.to_string(), &dayz_rules::parse_mods(rules));
                }
                if !got.is_empty() {
                    self.save();
                }
            }
        }
        self.dto(keys)
    }

    fn dto(&self, keys: &[String]) -> IndexDto {
        let mut out = IndexDto { mods: Vec::new(), servers: HashMap::new() };
        let Ok(d) = self.data.lock() else { return out };
        let mut nr: HashMap<u64, u32> = HashMap::new();
        for k in keys {
            let Some(e) = d.servers.get(k) else { continue };
            let list = e
                .ids
                .iter()
                .map(|id| {
                    *nr.entry(*id).or_insert_with(|| {
                        let name = d.names.get(id).cloned().unwrap_or_else(|| id.to_string());
                        out.mods.push(ModName { id: id.to_string(), name });
                        out.mods.len() as u32 - 1
                    })
                })
                .collect();
            out.servers.insert(k.clone(), list);
        }
        out
    }

    pub fn save(&self) {
        let Ok(mut d) = self.data.lock() else { return };
        let now = crate::now();
        d.servers.retain(|_, e| now.saturating_sub(e.at) < FORGET);
        let used: HashSet<u64> = d.servers.values().flat_map(|e| e.ids.iter().copied()).collect();
        d.names.retain(|id, _| used.contains(id));
        let Ok(json) = serde_json::to_vec(&*d) else { return };
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

/* ---------------------------------------------------------------- Größe */

const DETAILS: &str = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";

/// Größe laut Steam in Bytes, ohne Schlüssel abrufbar. Die Steam-Bibliothek
/// liefert nur 32 Bit, damit fehlten alle Mods ab 2 GB in der Downloadgröße.
pub async fn workshop_sizes(ids: &[u64]) -> HashMap<u64, u64> {
    let mut out = HashMap::new();
    let Ok(http) = reqwest::Client::builder()
        .user_agent(concat!("DZServerListLauncher/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(6))
        .build()
    else {
        return out;
    };
    for part in ids.chunks(100) {
        let mut body = format!("itemcount={}", part.len());
        for (i, id) in part.iter().enumerate() {
            body.push_str(&format!("&publishedfileids%5B{i}%5D={id}"));
        }
        let req = http.post(DETAILS).header("content-type", "application/x-www-form-urlencoded").body(body);
        let Ok(res) = req.send().await else { return out };
        let Ok(v) = res.json::<serde_json::Value>().await else { return out };
        out.extend(read_sizes(&v));
    }
    out
}

fn read_sizes(v: &serde_json::Value) -> HashMap<u64, u64> {
    // Steam schreibt Zahlen mal als Zahl, mal als Text
    let num = |v: &serde_json::Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    v["response"]["publishedfiledetails"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((num(&f["publishedfileid"])?, num(&f["file_size"]).filter(|n| *n > 0)?)))
        .collect()
}

/* ------------------------------------------------------------- Zustand */

pub fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Fehlen Dateien oder sind sie abgeschnitten? Steam kennt die Größe jedes
/// Mods genau (geprüft an 42 Mods: alle auf das Byte gleich).
pub fn damaged(s: &ModState) -> bool {
    match (&s.folder, s.size) {
        (Some(f), Some(size)) if s.installed && !s.needs_update && !s.downloading && size > 0 => {
            dir_size(Path::new(f)) != size
        }
        _ => false,
    }
}

/* ----------------------------------------------------------- Reparieren */

/// Bewegt sich so lange nichts, hat Steam den Auftrag nicht angenommen.
const IDLE: Duration = Duration::from_secs(25);
/// Arbeitet Steam an dem Mod, kann es zwischen Prüfen und Laden lange still
/// sein (gemessen: 29 Sekunden). Dann nicht abbestellen, sondern warten.
const IDLE_BUSY: Duration = Duration::from_secs(180);

fn stalled(busy: bool, quiet: Duration) -> bool {
    quiet > if busy { IDLE_BUSY } else { IDLE }
}

#[derive(Clone, Serialize)]
pub struct RepairProgress {
    pub id: String,
    pub bytes: u64,
    pub total: u64,
}

async fn state(steam: &SteamHandle, id: u64) -> Result<ModState, String> {
    ask(steam, 5, |tx| Cmd::ModStates(vec![id], tx))
        .await?
        .pop()
        .ok_or_else(|| msg("Steam ist nicht verbunden", &[]))
}

/// Lädt einen Mod neu. Die alten Dateien kommen vorher zur Seite und erst
/// weg, wenn der neue Stand vollständig ist. Klappt es nicht, kommen sie zurück.
pub async fn repair(
    steam: &SteamHandle,
    id: u64,
    cancel: &AtomicBool,
    on: impl Fn(RepairProgress),
) -> Result<(), String> {
    let before = state(steam, id).await?;
    if !before.subscribed {
        return Err(msg("Dieser Mod ist nicht abonniert.", &[]));
    }
    let aside = match &before.folder {
        Some(f) => Some(Aside::put(Path::new(f), id)?),
        None => None,
    };
    let size = before.size.unwrap_or(0);
    steam.send(Cmd::Download(id))?;
    let mut res = wait_complete(steam, id, size, cancel, &on).await;
    if matches!(res, Err(Stop::Idle)) {
        // Steam hält den Mod noch für vollständig: abbestellen und neu abonnieren.
        let _ = ask(steam, 15, |tx| Cmd::Unsubscribe(vec![id], tx)).await;
        steam.send(Cmd::Subscribe(id))?;
        res = wait_complete(steam, id, size, cancel, &on).await;
    }
    match res {
        Ok(()) => {
            if let Some(a) = aside {
                a.discard();
            }
            Ok(())
        }
        Err(stop) => {
            if let Some(a) = aside {
                a.restore();
            }
            Err(match stop {
                Stop::Cancel => msg("Abgebrochen", &[]),
                Stop::Error(e) => e,
                Stop::Idle => msg(
                    "Steam hat den Mod nicht neu geladen. Der alte Stand ist wieder da. Nutze die Prüfung durch Steam.",
                    &[],
                ),
            })
        }
    }
}

enum Stop {
    Idle,
    Cancel,
    Error(String),
}

async fn wait_complete(
    steam: &SteamHandle,
    id: u64,
    size: u64,
    cancel: &AtomicBool,
    on: &impl Fn(RepairProgress),
) -> Result<(), Stop> {
    let (mut moved, mut last) = (Instant::now(), (0, 0, false));
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if cancel.load(Ordering::SeqCst) {
            return Err(Stop::Cancel);
        }
        let s = state(steam, id).await.map_err(Stop::Error)?;
        let total = if s.total > 0 { s.total } else { size };
        on(RepairProgress { id: id.to_string(), bytes: s.downloaded.min(total), total });
        let on_disk = s.folder.as_ref().map(|f| dir_size(Path::new(f))).unwrap_or(0);
        if s.installed && !s.needs_update && !s.downloading && on_disk > 0 && !damaged(&s) {
            return Ok(());
        }
        // Zwischen Download und Kopieren meldet Steam keinen Fortschritt,
        // dafür wächst der Ordner.
        let now = (s.downloaded, on_disk, s.downloading);
        if now != last {
            last = now;
            moved = Instant::now();
        }
        if stalled(s.downloading, moved.elapsed()) {
            return Err(Stop::Idle);
        }
    }
}

/// Der alte Mod-Ordner, während Steam neu lädt
struct Aside {
    folder: PathBuf,
    backup: PathBuf,
}

/// steamapps\workshop zu …\workshop\content\221100\<id>. Alles andere wird
/// nicht angefasst.
fn workshop_root(folder: &Path, id: u64) -> Option<PathBuf> {
    let is = |p: &Path, name: &str| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
    let app = folder.parent()?;
    let content = app.parent()?;
    (is(folder, &id.to_string()) && is(app, &steam::DAYZ_APP_ID.to_string()) && is(content, "content"))
        .then(|| content.parent().map(Path::to_path_buf))?
}

const ASIDE: &str = "dzserverlist-repair";

impl Aside {
    fn put(folder: &Path, id: u64) -> Result<Aside, String> {
        let root = workshop_root(folder, id).ok_or_else(|| msg("Unerwarteter Mod-Ordner: {0}", &[&folder.display()]))?;
        let dir = root.join(ASIDE);
        let a = Aside { folder: folder.to_path_buf(), backup: dir.join(id.to_string()) };
        if !folder.exists() {
            return Ok(a);
        }
        let io = |e: std::io::Error| msg("Mod-Dateien sind in Benutzung: {0}", &[&e]);
        std::fs::create_dir_all(&dir).map_err(io)?;
        if a.backup.exists() {
            std::fs::remove_dir_all(&a.backup).map_err(io)?;
        }
        // Gleiches Laufwerk: nur umbenennen, nichts kopieren
        std::fs::rename(folder, &a.backup).map_err(io)?;
        Ok(a)
    }

    fn discard(self) {
        let _ = std::fs::remove_dir_all(&self.backup);
        // Gelingt nur, wenn nichts anderes mehr darin liegt
        let _ = self.backup.parent().map(std::fs::remove_dir);
    }

    fn restore(self) {
        if !self.backup.exists() {
            return;
        }
        let _ = std::fs::remove_dir_all(&self.folder);
        let _ = std::fs::rename(&self.backup, &self.folder);
        let _ = self.backup.parent().map(std::fs::remove_dir);
    }
}

/// Wurde der Launcher mitten im Reparieren beendet, liegt der alte Stand noch
/// zur Seite. Fehlt der Mod, kommt er zurück, sonst wird der Rest gelöscht.
pub fn recover(states: &[ModState]) {
    for s in states {
        let (Some(f), Ok(id)) = (&s.folder, s.workshop_id.parse::<u64>()) else { continue };
        let folder = PathBuf::from(f);
        let Some(root) = workshop_root(&folder, id) else { continue };
        let a = Aside { backup: root.join(ASIDE).join(&s.workshop_id), folder };
        if a.backup.exists() {
            if damaged(s) {
                a.restore();
            } else {
                a.discard();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("dzl-mods-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        /// workshop\content\221100\<id> mit zwei Dateien, zusammen 30 Bytes
        fn item(&self, id: u64) -> PathBuf {
            let f = self.0.join("workshop").join("content").join("221100").join(id.to_string());
            std::fs::create_dir_all(f.join("addons")).unwrap();
            std::fs::write(f.join("addons").join("a.pbo"), [1u8; 20]).unwrap();
            std::fs::write(f.join("mod.cpp"), [2u8; 10]).unwrap();
            f
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn st(id: u64, folder: &Path, size: u64) -> ModState {
        ModState {
            workshop_id: id.to_string(),
            title: None,
            size: Some(size),
            subscribed: true,
            installed: true,
            needs_update: false,
            downloading: false,
            downloaded: 0,
            total: 0,
            folder: Some(folder.to_string_lossy().into_owned()),
        }
    }

    #[test]
    fn finds_damage_by_size() {
        let t = Tmp::new("damage");
        let f = t.item(7);
        assert_eq!(dir_size(&f), 30);
        assert!(!damaged(&st(7, &f, 30)));
        std::fs::write(f.join("addons").join("a.pbo"), [1u8; 5]).unwrap();
        assert!(damaged(&st(7, &f, 30)));
        std::fs::remove_dir_all(&f).unwrap();
        assert!(damaged(&st(7, &f, 30)));
        // Ein Mod, der gerade lädt oder ein Update braucht, ist nicht kaputt.
        assert!(!damaged(&ModState { downloading: true, ..st(7, &f, 30) }));
        assert!(!damaged(&ModState { needs_update: true, ..st(7, &f, 30) }));
    }

    #[test]
    fn waits_longer_while_steam_works() {
        let s = Duration::from_secs;
        assert!(!stalled(false, s(20)) && stalled(false, s(26)));
        assert!(!stalled(true, s(60)) && stalled(true, s(181)));
    }

    #[test]
    fn touches_only_workshop_folders() {
        assert!(workshop_root(Path::new(r"E:\S\steamapps\workshop\content\221100\7"), 7).is_some());
        for bad in [r"E:\S\steamapps\workshop\content\221100\8", r"E:\S\steamapps\common\DayZ", r"E:\7", "7"] {
            assert!(workshop_root(Path::new(bad), 7).is_none(), "{bad}");
        }
    }

    #[test]
    fn old_files_come_back_or_go() {
        let t = Tmp::new("aside");
        let f = t.item(7);
        let root = t.0.join("workshop");
        // Fehlschlag: alles wie vorher, auch wenn Steam schon etwas angelegt hat
        let a = Aside::put(&f, 7).unwrap();
        assert!(!f.exists());
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("half"), b"x").unwrap();
        a.restore();
        assert_eq!(dir_size(&f), 30);
        assert!(!f.join("half").exists() && !root.join(ASIDE).exists());
        // Erfolg: nichts bleibt liegen
        let a = Aside::put(&f, 7).unwrap();
        t.item(7);
        a.discard();
        assert_eq!(dir_size(&f), 30);
        assert!(!root.join(ASIDE).exists());
        // Mitten im Reparieren beendet: beim nächsten Mal zurückholen
        std::mem::forget(Aside::put(&f, 7).unwrap());
        recover(&[st(7, &f, 30)]);
        assert_eq!(dir_size(&f), 30);
        assert!(!root.join(ASIDE).exists());
    }

    #[test]
    fn sizes_over_two_gigabytes() {
        let v = serde_json::json!({ "response": { "publishedfiledetails": [
            { "publishedfileid": "2820370970", "result": 1, "file_size": "2241361739" },
            { "publishedfileid": "3858313903", "result": 1, "file_size": 6892415562u64 },
            { "publishedfileid": "5", "result": 9 },
        ]}});
        assert_eq!(read_sizes(&v), HashMap::from([(2820370970, 2241361739), (3858313903, 6892415562)]));
        assert!(read_sizes(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn index_shares_names() {
        let t = Tmp::new("index");
        let ix = Index::load(&t.0);
        let m = |id, name: &str| ModRef { workshop_id: id, name: name.into() };
        ix.learn("1.1.1.1:1", &[m(1, "CF"), m(2, "VPP"), m(0, "nur auf dem Server")]);
        ix.learn("2.2.2.2:2", &[m(2, "VPP")]);
        ix.learn("3.3.3.3:3", &[]);
        ix.save();
        let ix = Index::load(&t.0);
        let d = ix.dto(&["1.1.1.1:1", "2.2.2.2:2", "3.3.3.3:3", "4.4.4.4:4"].map(String::from));
        assert_eq!(d.mods.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["CF", "VPP"]);
        assert_eq!(d.servers["1.1.1.1:1"], [0, 1]);
        assert_eq!(d.servers["2.2.2.2:2"], [1]);
        assert!(d.servers["3.3.3.3:3"].is_empty() && !d.servers.contains_key("4.4.4.4:4"));
    }
}
