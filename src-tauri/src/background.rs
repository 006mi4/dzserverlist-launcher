//! Symbol neben der Uhr, Schließen in den Hintergrund und der
//! Hintergrundprozess selbst (siehe instance.rs).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::game::{self, Addr, ServerRef};
use crate::playtime::{steam_account, Ledger};
use crate::store::{Store, TrayText};
use crate::{instance, slots, App, Known};

const TRAY: &str = "main";

pub struct TrayItems {
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

/// Symbol anlegen. `open` und `quit` unterscheiden sich je Betriebsart.
fn build_tray(app: &AppHandle, text: &TrayText, open: fn(&AppHandle), quit: fn(&AppHandle)) -> tauri::Result<()> {
    let i_open = MenuItem::with_id(app, "open", &text.open, true, None::<&str>)?;
    let i_quit = MenuItem::with_id(app, "quit", &text.quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&i_open, &i_quit])?;
    let mut b = TrayIconBuilder::with_id(TRAY)
        .tooltip("DZServerList Launcher")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| match e.id().as_ref() {
            "open" => open(app),
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(move |tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                open(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    app.manage(TrayItems { open: i_open, quit: i_quit });
    Ok(())
}

/// Texte in der Sprache der Oberfläche; der Hintergrundprozess nimmt die gespeicherten.
#[tauri::command]
pub fn set_tray_text(app: AppHandle, text: TrayText) -> Result<(), String> {
    if let Some(i) = app.try_state::<TrayItems>() {
        let _ = i.open.set_text(&text.open);
        let _ = i.quit.set_text(&text.quit);
    }
    let st = app.state::<App>();
    {
        let mut d = st.store.data.lock().map_err(|e| e.to_string())?;
        if d.tray == text {
            return Ok(());
        }
        d.tray = text;
    }
    st.store.save()
}

/// Symbol entfernen und enden. Ohne das Entfernen bliebe es als Geist stehen.
pub fn leave(app: &AppHandle) -> ! {
    leave_with(app, 0)
}

fn leave_with(app: &AppHandle, code: u32) -> ! {
    drop(app.remove_tray_by_id(TRAY));
    crate::hard_exit(code)
}

/* --------------------------------------------------------------- Fenster */

pub fn window_tray(app: &AppHandle, text: &TrayText) -> tauri::Result<()> {
    build_tray(app, text, show_window, |app| {
        app.state::<App>().ledger.save();
        leave(app)
    })
}

pub fn show_window(app: &AppHandle) {
    app.state::<App>().leaving.store(false, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Das Fenster wurde geschlossen. Je nach Einstellung endet der Launcher ganz
/// oder der Hauptprozess zählt weiter. Lädt gerade ein Start noch Mods,
/// bleibt der Launcher versteckt, bis DayZ gestartet ist.
pub fn close_window(app: &AppHandle) {
    let st = app.state::<App>();
    st.ledger.save();
    if st.store.data.lock().is_ok_and(|d| d.settings.close_quits) {
        leave(app);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    if st.leaving.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = app.state::<App>();
        while st.busy.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !st.leaving.load(Ordering::SeqCst) {
                return; // Fenster wurde wieder geöffnet
            }
        }
        st.ledger.save();
        // Ohne Hauptprozess zählt dieser hier versteckt weiter.
        if instance::has_host() {
            leave_with(&app, instance::TO_BACKGROUND);
        }
    });
}

/* ----------------------------------------------------------- Hintergrund */

/// Läuft statt des Fensters: kein Steam, keine Webansicht, nur Symbol und Spielzeit.
pub fn run(ctx: tauri::Context<Wry>) {
    tauri::Builder::default()
        .setup(|app| {
            let h = app.handle().clone();
            let dir = app.path().app_data_dir()?;
            let store = Arc::new(Store::load(dir.clone()));
            let ledger = Arc::new(Ledger::load(&dir));
            let text = store.data.lock().map(|d| d.tray.clone()).unwrap_or_default();
            build_tray(&h, &text, open_from_background, |app| {
                app.state::<Arc<Ledger>>().save();
                leave(app)
            })?;
            app.manage(ledger.clone());
            let h2 = h.clone();
            instance::on_quit_background(move || {
                h2.state::<Arc<Ledger>>().save();
                leave(&h2)
            });
            let docs = app.path().document_dir().ok();
            tauri::async_runtime::spawn(watch_slots(app.config().identifier.clone(), store.clone()));
            std::thread::spawn(move || watch(h, dir, docs, store, ledger));
            Ok(())
        })
        .build(ctx)
        .expect("Launcher konnte nicht starten")
        .run(|_, event| {
            // Ohne Fenster würde Tauri sich sonst beenden
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}

/// Das neue Fenster löst uns ab (instance::claim_window) und beendet uns dabei.
fn open_from_background(_: &AppHandle) {
    let _ = instance::reopen(None);
}

/// "Platz frei" auch ohne Fenster melden; ein Klick öffnet es mit dem Server.
async fn watch_slots(identifier: String, store: Arc<Store>) {
    slots::run(&store, |w, s| {
        let text = store.data.lock().map(|d| d.tray.clone()).unwrap_or_default();
        slots::toast(&identifier, &text, &w.name, &s, move || {
            let _ = instance::reopen(Some(&w.key));
        });
    })
    .await;
}

fn watch(app: AppHandle, dir: PathBuf, docs: Option<PathBuf>, store: Arc<Store>, ledger: Arc<Ledger>) {
    let (custom, dayz_dir) = match store.data.lock() {
        Ok(d) => (d.settings.custom_params.clone(), PathBuf::from(d.settings.dayz_dir.trim())),
        Err(_) => return,
    };
    let resolve = Resolver { dir, seen: RefCell::default() };
    let mut mon = game::Monitor::default();
    let mut steam = SteamAsk::default();
    let mut tip = String::new();
    loop {
        let logs = game::log_dir(&custom, &dayz_dir);
        let mut t = mon.tick(None, logs.as_deref(), game::DEFAULT_TIMES);
        let running = t.state.phase != game::Phase::Idle;
        let loose = running && t.track.is_none() && t.ask_steam;
        let found = steam.poll(loose || (t.state.phase == game::Phase::Playing && ledger.needs_server()));
        if loose && steam.playing {
            t.track = Some(game::Track { log: None, visits: Vec::new(), launched: None, target: None });
        }
        ledger.step(steam_account().as_deref(), t.track.as_ref(), docs.as_deref(), &|a| resolve.find(a), SystemTime::now());
        if let Some(s) = found.and_then(|a| resolve.find(a)) {
            ledger.assign_open(s);
        }
        // Beim Zeigen auf das Symbol: worauf gerade gezählt wird
        let now_on = ledger.current().unwrap_or_default();
        if now_on != tip {
            let text = if now_on.is_empty() { "DZServerList Launcher".to_string() } else { format!("DZServerList Launcher\n{now_on}") };
            if let Some(tray) = app.tray_by_id(TRAY) {
                let _ = tray.set_tooltip(Some(text.chars().take(120).collect::<String>()));
            }
            tip = now_on;
        }
        std::thread::sleep(Duration::from_secs(if running { 2 } else { 3 }));
    }
}

/// Server zu einer Adresse. Die große Serverliste wird nur dafür kurz geladen.
struct Resolver {
    dir: PathBuf,
    seen: RefCell<HashMap<Addr, Option<ServerRef>>>,
}

impl Resolver {
    fn find(&self, a: Addr) -> Option<ServerRef> {
        if let Some(s) = self.seen.borrow().get(&a) {
            return s.clone();
        }
        let s = find_in(&self.dir, a);
        self.seen.borrow_mut().insert(a, s.clone());
        s
    }
}

fn find_in(dir: &Path, (ip, gp, qp): Addr) -> Option<ServerRef> {
    crate::resolve_server(&Known::load(dir), ip, gp, qp)
}

/// Fragt Steam nach dem Server, den das Log nicht verrät (im Spiel gewechselt).
/// Das macht ein kurzlebiger Hilfsprozess, und nur, während DayZ läuft: So
/// zeigt Steam nie "spielt DayZ", wenn gar nicht gespielt wird.
#[derive(Default)]
struct SteamAsk {
    last: Option<Instant>,
    tries: u32,
    playing: bool,
}

impl SteamAsk {
    fn poll(&mut self, wanted: bool) -> Option<Addr> {
        if !wanted {
            *self = Self::default();
            return None;
        }
        let every = Duration::from_secs(if self.tries < 6 || self.playing { 20 } else { 120 });
        if self.last.is_some_and(|l| l.elapsed() < every) {
            return None;
        }
        self.tries += 1;
        let found = ask_helper();
        self.last = Some(Instant::now());
        self.playing = found.is_some();
        found
    }
}

fn ask_helper() -> Option<Addr> {
    let mut c = std::process::Command::new(std::env::current_exe().ok()?);
    c.arg("--my-game").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let out = c.output().ok()?;
    parse_addr(String::from_utf8_lossy(&out.stdout).trim())
}

fn parse_addr(s: &str) -> Option<Addr> {
    let mut p = s.split(' ');
    Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn helper_answer() {
        assert_eq!(super::parse_addr("1.2.3.4 2302 27016"), Some(([1, 2, 3, 4].into(), 2302, 27016)));
        assert_eq!(super::parse_addr("none"), None);
        assert_eq!(super::parse_addr(""), None);
    }
}
