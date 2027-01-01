//! Lokale Einstellungen, Favoriten und Verlauf (eine JSON-Datei im
//! App-Datenordner). Passwörter stehen hier nie, nur für welche Server eines
//! gemerkt ist; es selbst liegt im Windows-Tresor (passwords.rs).

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub profile_name: String,
    /// Wird beim Start automatisch gefunden und eingetragen
    pub dayz_dir: String,
    /// Alte Fassung der eigenen Parameter (ein Textfeld), wird beim Laden
    /// nach `custom_params` übernommen
    pub extra_params: String,
    pub launch: LaunchOptions,
    /// Eigene Startparameter, je Eintrag einer
    pub custom_params: Vec<String>,
    /// Schließen beendet den Launcher ganz, statt im Hintergrund weiterzulaufen
    pub close_quits: bool,
}

/// Texte für Menü und Meldungen außerhalb des Fensters, in der Sprache der Oberfläche
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrayText {
    pub open: String,
    pub quit: String,
    /// Meldung "Platz frei" (slots.rs): Überschrift und Hinweis
    pub slot_title: String,
    pub slot_hint: String,
}

impl Default for TrayText {
    fn default() -> Self {
        TrayText {
            open: "Open DZServerList Launcher".into(),
            quit: "Quit".into(),
            slot_title: "A slot is free".into(),
            slot_hint: "Click here to join".into(),
        }
    }
}

/// Schalter für die üblichen Startparameter und Startarten.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchOptions {
    pub no_splash: bool,
    pub no_pause: bool,
    pub window: bool,
    pub no_benchmark: bool,
    pub script_debug: bool,
    /// DayZ_x64.exe direkt starten statt über DayZ_BE.exe
    pub skip_battleye: bool,
    pub run_as_admin: bool,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        LaunchOptions {
            no_splash: true,
            no_pause: false,
            window: false,
            no_benchmark: false,
            script_debug: false,
            skip_battleye: false,
            run_as_admin: false,
        }
    }
}

impl LaunchOptions {
    /// Die Parameter der eingeschalteten Schalter
    pub fn flags(&self) -> Vec<&'static str> {
        [
            (self.no_splash, "-nosplash"),
            (self.no_pause, "-nopause"),
            (self.window, "-window"),
            (self.no_benchmark, "-noBenchmark"),
            (self.script_debug, "-scriptDebug=true"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, f)| f)
        .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub key: String,
    pub name: String,
    pub map: String,
    /// Unix-Sekunden
    pub at: u64,
}

/// Voller Server, auf den der Spieler wartet
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    pub key: String,
    pub name: String,
    /// Unix-Sekunden
    pub at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Data {
    pub settings: Settings,
    pub favorites: Vec<String>,
    pub history: Vec<HistoryEntry>,
    /// Dauer der Abschnitte beim letzten DayZ-Start in Sekunden (game.rs)
    pub launch_times: Option<[u32; 3]>,
    pub tray: TrayText,
    /// Ausgeblendete Server
    pub hidden: Vec<String>,
    /// Server, deren Passwort im Windows-Tresor liegt
    pub passwords: Vec<String>,
    /// "Sag Bescheid, wenn ein Platz frei ist"
    pub watch: Vec<Watch>,
}

pub struct Store {
    path: PathBuf,
    pub data: Mutex<Data>,
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("launcher.json");
        let mut data: Data = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let st = &mut data.settings;
        if !st.extra_params.trim().is_empty() {
            if st.custom_params.is_empty() {
                st.custom_params = st.extra_params.split_whitespace().map(str::to_string).collect();
            }
            st.extra_params.clear();
        }
        Self { path, data: Mutex::new(data) }
    }

    pub fn save(&self) -> Result<(), String> {
        let d = self.data.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(&*d).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    /// Ändert die Daten und speichert sie.
    pub fn change<T>(&self, f: impl FnOnce(&mut Data) -> T) -> Result<T, String> {
        let out = f(&mut *self.data.lock().map_err(|e| e.to_string())?);
        self.save()?;
        Ok(out)
    }

    pub fn toggle_favorite(&self, key: &str) -> Result<bool, String> {
        self.change(|d| toggle(&mut d.favorites, key))
    }

    pub fn toggle_hidden(&self, key: &str) -> Result<bool, String> {
        self.change(|d| toggle(&mut d.hidden, key))
    }

    pub fn add_history(&self, e: HistoryEntry) -> Result<(), String> {
        {
            let mut d = self.data.lock().map_err(|e| e.to_string())?;
            d.history.retain(|h| h.key != e.key);
            d.history.insert(0, e);
            d.history.truncate(50);
        }
        self.save()
    }
}

/// Nimmt `key` auf oder heraus. true: steht jetzt in der Liste.
fn toggle(list: &mut Vec<String>, key: &str) -> bool {
    let n = list.len();
    list.retain(|k| k != key);
    let on = list.len() == n;
    if on {
        list.push(key.to_string());
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_still_load() {
        // Stand 0.8.2: keine der neuen Listen, Menütexte ohne Meldung
        let old = r#"{"settings":{"profileName":"Tim"},"favorites":["1.1.1.1:1"],"history":[],"launchTimes":[1,2,3],"tray":{"open":"Auf","quit":"Zu"}}"#;
        let d: Data = serde_json::from_str(old).unwrap();
        assert_eq!((d.settings.profile_name.as_str(), d.favorites.len()), ("Tim", 1));
        assert!(d.hidden.is_empty() && d.passwords.is_empty() && d.watch.is_empty());
        assert_eq!((d.tray.open.as_str(), d.tray.slot_title.as_str()), ("Auf", "A slot is free"));
    }

    #[test]
    fn toggles() {
        let mut l = vec![];
        assert!(toggle(&mut l, "a") && toggle(&mut l, "b"));
        assert!(!toggle(&mut l, "a"));
        assert_eq!(l, ["b"]);
    }
}
