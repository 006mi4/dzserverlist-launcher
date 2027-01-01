//! Ein Launcher, zwei Betriebsarten, nie doppelt.
//!
//! - Fenster (`--window`): der normale Launcher. Er meldet sich bei Steam als
//!   DayZ an, und solange er läuft, zeigt Steam "spielt DayZ" und zählt Spielzeit.
//! - Hauptprozess (ohne Schalter): startet das Fenster und wartet. Ist es zu,
//!   zeigt er das Symbol neben der Uhr und zählt die Spielzeit, ohne Steam und
//!   ohne Webansicht. Er endet, sobald wieder ein Fenster aufgeht.
//!
//! Benannte Windows-Objekte sorgen dafür, dass es von jeder Art höchstens
//! einen Prozess gibt und nie beide gleichzeitig die Spielzeit schreiben.

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attr: *const u8, owner: i32, name: *const u16) -> isize;
        fn CreateEventW(attr: *const u8, manual: i32, initial: i32, name: *const u16) -> isize;
        fn SetEvent(h: isize) -> i32;
        fn ResetEvent(h: isize) -> i32;
        fn ReleaseMutex(h: isize) -> i32;
        fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }

    pub fn name(s: &str) -> Vec<u16> {
        // Die Entwicklerversion stört den installierten Launcher nicht
        let dev = if cfg!(debug_assertions) { "-dev" } else { "" };
        OsStr::new(&format!("Local\\DZServerListLauncher{dev}-{s}")).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub struct Mutex(isize);
    impl Mutex {
        pub fn new(s: &str) -> Self {
            Mutex(unsafe { CreateMutexW(std::ptr::null(), 0, name(s).as_ptr()) })
        }
        /// Windows gibt den Mutex von selbst frei, wenn der Prozess endet.
        pub fn lock(&self, ms: u32) -> bool {
            // 0 = bekommen, 0x80 = Vorgänger ist abgestürzt. Ohne Mutex lieber starten als gar nicht.
            self.0 == 0 || matches!(unsafe { WaitForSingleObject(self.0, ms) }, 0 | 0x80)
        }
        pub fn unlock(&self) {
            unsafe { ReleaseMutex(self.0) };
        }
    }

    pub struct Event(isize);
    impl Event {
        pub fn new(s: &str) -> Self {
            Event(unsafe { CreateEventW(std::ptr::null(), 0, 0, name(s).as_ptr()) })
        }
        pub fn set(&self) {
            unsafe { SetEvent(self.0) };
        }
        pub fn reset(&self) {
            unsafe { ResetEvent(self.0) };
        }
        pub fn wait(&self) -> bool {
            self.0 != 0 && unsafe { WaitForSingleObject(self.0, u32::MAX) } == 0
        }
    }

    /// Dieser Prozess darf sein Fenster nach vorn holen
    pub fn allow_foreground(pid: u32) {
        unsafe { AllowSetForegroundWindow(pid) };
    }
}

#[cfg(windows)]
pub use win::name as object_name;
#[cfg(windows)]
use win::{Event, Mutex};

/// Läuft schon ein Fenster, kommt es nach vorn, und ein zweiter Start ist unnötig.
/// Beendet es sich gerade, geht der neue Start weiter. `join`: Server aus einem
/// Beitritts-Link, den das laufende Fenster übernimmt (link.rs).
#[cfg(windows)]
pub fn show_running(join: Option<&str>) -> bool {
    let ui = Mutex::new("window");
    if !ui.lock(0) {
        win::allow_foreground(u32::MAX);
        let post = join.map(crate::link::Post::new);
        Event::new("show").set();
        if !ui.lock(1500) {
            if let Some(p) = post {
                p.wait_collected();
            }
            return true;
        }
    }
    ui.unlock();
    false
}

/// Als Fenster starten. false: Es läuft schon eines.
#[cfg(windows)]
pub fn claim_window() -> bool {
    if !Mutex::new("window").lock(1500) {
        return false;
    }
    // Hintergrundprozess beenden und warten, bis er alles gespeichert hat
    let quit = Event::new("quit-background");
    quit.set();
    let bg = Mutex::new("background");
    if bg.lock(5000) {
        bg.unlock();
    }
    true
}

/// Im Hintergrund weitermachen. false: nicht nötig, es läuft schon etwas.
#[cfg(windows)]
pub fn claim_background() -> bool {
    let bg = Mutex::new("background");
    if !bg.lock(0) {
        return false;
    }
    Event::new("quit-background").reset();
    // Öffnet gerade jemand ein neues Fenster, hat das Vorrang.
    let ui = Mutex::new("window");
    if !ui.lock(10_000) {
        return false;
    }
    ui.unlock();
    true
}

/// Ruft `f` jedes Mal auf, wenn der Launcher noch einmal gestartet wird.
#[cfg(windows)]
pub fn on_show(f: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let e = Event::new("show");
        while e.wait() {
            f();
        }
    });
}

/// Ruft `f` auf, wenn das Fenster den Hintergrundprozess ablöst.
#[cfg(windows)]
pub fn on_quit_background(f: impl FnOnce() + Send + 'static) {
    // Vor dem Start des Threads anlegen, damit kein Signal verloren geht
    let e = Event::new("quit-background");
    std::thread::spawn(move || {
        if e.wait() {
            f();
        }
    });
}

#[cfg(not(windows))]
pub fn show_running(_: Option<&str>) -> bool {
    false
}
#[cfg(not(windows))]
pub fn claim_window() -> bool {
    true
}
#[cfg(not(windows))]
pub fn claim_background() -> bool {
    false
}
#[cfg(not(windows))]
pub fn on_show(_f: impl Fn() + Send + 'static) {}
#[cfg(not(windows))]
pub fn on_quit_background(_f: impl FnOnce() + Send + 'static) {}

/// Mit diesem Code endet das Fenster, wenn der Hauptprozess weiterzählen soll.
pub const TO_BACKGROUND: u32 = 64;

/// Startet dieser Prozess das Fenster, oder ist er es selbst?
pub fn has_host() -> bool {
    std::env::args().skip(1).any(|a| a == "--window")
}

/// Hauptprozess: öffnet das Fenster als eigenen Prozess und wartet, bis es zu ist.
/// None: Das Fenster ließ sich nicht starten. Some(true): im Hintergrund weiter.
///
/// Steam rechnet Kinder eines Spiels zum Spiel, aber nie dessen Elternprozess.
/// Deshalb meldet sich nur das Fenster bei Steam an, und der Hauptprozess kann
/// danach weiterlaufen, ohne dass Steam "spielt DayZ" zeigt. Beim Schließen wird
/// so kein Prozess gestartet. Den Hintergrundteil erst dann unter dem Explorer
/// als Elternprozess zu starten (0.8.0) hielt Bitdefender für Schadsoftware.
pub fn host_window(join: Option<&str>) -> Option<bool> {
    let mut cmd = std::process::Command::new(std::env::current_exe().ok()?);
    cmd.arg("--window").args(join.map(crate::link::url));
    let mut child = cmd.spawn().ok()?;
    #[cfg(windows)]
    win::allow_foreground(child.id());
    let code = child.wait().ok()?.code();
    Some(code == Some(TO_BACKGROUND as i32))
}

/// Aus dem Hintergrund wieder öffnen: ein ganz normaler neuer Start. Das neue
/// Fenster löst diesen Prozess dann ab (claim_window). Mit `join` zeigt es
/// gleich diesen Server zum Beitreten.
pub fn reopen(join: Option<&str>) -> std::io::Result<()> {
    std::process::Command::new(std::env::current_exe()?).args(join.map(crate::link::url)).spawn().map(|_| ())
}
