//! Selbst-Update.
//!
//! Sicherheit:
//! - Jede Update-Datei ist mit einem Ed25519-Schlüssel (minisign) signiert, dessen
//!   privater Teil nur auf dem Rechner des Herausgebers liegt. Der öffentliche
//!   Schlüssel ist in tauri.conf.json fest eingebaut. Ein gehackter Server kann
//!   also keine fremde Datei unterschieben: Die Signaturprüfung schlägt fehl und
//!   es wird nichts gestartet.
//! - `requireSignedVersion`: Die Versionsnummer steht im signierten Teil der
//!   Signatur und muss zur angekündigten Version passen. Damit lässt sich keine
//!   alte, echte Version mit erfundener hoher Nummer einspielen (Downgrade).
//! - Installiert wird nur, was neuer ist als die laufende Version.
//! - Abgefragt wird nur über HTTPS (der Installer kann keinen anderen Server).
//!
//! Das Plugin prüft und lädt; den Installer starten wir selbst, weil das Plugin
//! danach `process::exit` aufruft und die Steam-DLL beim normalen Beenden abstürzt.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Default)]
pub struct Pending(Mutex<Option<Update>>);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut b = app.updater_builder();
    // Nur in der Entwicklerversion: anderer Update-Server für Tests
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("DZ_UPDATE_ENDPOINT") {
        b = b
            .endpoints(vec![url.parse().map_err(|e| format!("{e}"))?])
            .map_err(|e| e.to_string())?;
    }
    b.timeout(std::time::Duration::from_secs(30)).build().map_err(|e| e.to_string())
}

/// Läuft der Launcher als Paket aus dem Microsoft Store (MSIX)? Dann verteilt der
/// Store die Updates, und der eigene Updater bleibt aus.
#[cfg(windows)]
pub fn store_package() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
    }
    const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;
    let mut len: u32 = 0;
    let r = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
    r != APPMODEL_ERROR_NO_PACKAGE
}

#[cfg(not(windows))]
pub fn store_package() -> bool {
    false
}

#[tauri::command]
pub fn update_channel() -> &'static str {
    if store_package() {
        "store"
    } else {
        "direct"
    }
}

#[tauri::command]
pub async fn update_check(app: AppHandle, pending: State<'_, Pending>) -> Result<Option<UpdateInfo>, String> {
    if store_package() {
        return Ok(None);
    }
    let found = updater(&app)?.check().await.map_err(|e| e.to_string())?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone(),
    });
    *pending.0.lock().map_err(|e| e.to_string())? = found;
    Ok(info)
}

#[derive(Serialize, Clone)]
struct Progress {
    done: u64,
    total: Option<u64>,
}

/// Lädt das gefundene Update, prüft Signatur und Version (im Plugin) und startet
/// den Installer. Der Launcher beendet sich danach; der Installer startet ihn neu.
#[tauri::command]
pub async fn update_install(app: AppHandle, pending: State<'_, Pending>) -> Result<(), String> {
    if store_package() {
        return Err(crate::msg("Updates kommen über den Microsoft Store.", &[]));
    }
    let update = pending
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or_else(|| crate::msg("Kein Update gefunden. Bitte erneut nach Updates suchen.", &[]))?;
    let mut done: u64 = 0;
    let h = app.clone();
    let bytes = update
        .download(
            move |chunk, total| {
                done += chunk as u64;
                let _ = h.emit("update:progress", Progress { done, total });
            },
            || {},
        )
        .await
        .map_err(|e| rejected(&e.to_string()))?;
    // Ab hier ist die Datei geprüft: Signatur gültig, Version passt.
    let dir = std::env::temp_dir().join(format!(
        "dzlauncher-update-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    ));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join(format!("DZServerList-Launcher_{}_setup.exe", update.version));
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&exe).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    if !is_pe(&bytes) {
        return Err(crate::msg("Update abgelehnt: keine Windows-Installationsdatei", &[]));
    }
    // Nur Entwicklerversion: nach allen Prüfungen anhalten, nichts installieren
    #[cfg(debug_assertions)]
    if std::env::var_os("DZ_UPDATE_DRYRUN").is_some() {
        return Err(format!("DRYRUN OK: {} Bytes, Signatur und Version {} geprüft", bytes.len(), update.version));
    }
    if let Some(st) = tauri::Manager::try_state::<crate::App>(&app) {
        st.ledger.save();
    }
    run_installer(&exe)?;
    let _ = app.emit("update:installing", ());
    // Kurz Zeit lassen, damit die Oberfläche "Wird installiert" zeigt
    std::thread::sleep(std::time::Duration::from_millis(400));
    crate::background::leave(&app)
}

/// Klare Meldung statt Plugin-Englisch; der Originaltext steht in Klammern dahinter.
fn rejected(raw: &str) -> String {
    let l = raw.to_lowercase();
    if l.contains("signed for version") || l.contains("signed version") {
        crate::msg("Update verworfen: Die angekündigte Version passt nicht zur Signatur. Es wurde nichts installiert. ({0})", &[&raw])
    } else if l.contains("signature") || l.contains("key") {
        crate::msg("Update verworfen: Die Datei ist nicht von DZServerList signiert oder wurde verändert. Es wurde nichts installiert. ({0})", &[&raw])
    } else {
        crate::msg("Update verworfen: Das Update konnte nicht geladen werden. Es wurde nichts installiert. ({0})", &[&raw])
    }
}

fn is_pe(b: &[u8]) -> bool {
    b.len() > 0x40 && &b[..2] == b"MZ"
}

/// Startet den NSIS-Installer im Update-Modus: /P sichtbarer Fortschritt ohne
/// Rückfragen, /UPDATE behält Einstellungen, /R startet den Launcher danach neu.
#[cfg(windows)]
fn run_installer(exe: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(hwnd: isize, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let w = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let op = w(std::ffi::OsStr::new("open"));
    let file = w(exe.as_os_str());
    let params = w(std::ffi::OsStr::new("/P /UPDATE /R"));
    let r = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 1) };
    if r <= 32 {
        return Err(crate::msg("Installer konnte nicht gestartet werden (Fehler {0})", &[&r]));
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_installer(_exe: &std::path::Path) -> Result<(), String> {
    Err(crate::msg("Updates gibt es nur unter Windows", &[]))
}

pub fn version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    version(&app)
}
