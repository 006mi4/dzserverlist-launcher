//! Beitritts-Links: `dzserverlist://join/IP:QueryPort`.
//!
//! Die Seite dzserverlist.com/join/IP:QueryPort öffnet diesen Link. Windows
//! startet damit den Launcher (eingetragen vom Installer bzw. vom Store-Paket).
//! Läuft schon ein Fenster, reicht der neue Prozess die Adresse weiter und
//! endet.
//!
//! Ein Link startet nie von selbst ein Spiel: Die Oberfläche zeigt erst, um
//! welchen Server es geht und was geladen wird. Sonst könnte jede Webseite
//! beliebige Mods auf den Rechner holen.

use std::net::SocketAddrV4;

const SCHEME: &str = "dzserverlist://";

/// Liest "ip:queryPort" aus einem Link. None: kein gültiger Beitritts-Link.
pub fn parse(arg: &str) -> Option<String> {
    let arg = arg.trim();
    let head = arg.get(..SCHEME.len())?;
    if !head.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let (action, rest) = arg[SCHEME.len()..].split_once('/')?;
    if !action.eq_ignore_ascii_case("join") {
        return None;
    }
    let addr = rest.split(['?', '#']).next()?.trim_end_matches('/');
    // Manche Programme maskieren den Doppelpunkt
    let addr: SocketAddrV4 = addr.replace("%3A", ":").replace("%3a", ":").parse().ok()?;
    let ip = addr.ip();
    if addr.port() == 0 || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        return None;
    }
    Some(addr.to_string())
}

pub fn url(key: &str) -> String {
    format!("{SCHEME}join/{key}")
}

/// Link aus der eigenen Kommandozeile
pub fn from_args() -> Option<String> {
    std::env::args().skip(1).find_map(|a| parse(&a))
}

#[cfg(windows)]
pub use win::{collect, Post};

/// Weitergabe an das laufende Fenster über ein Stück gemeinsamen Speicher. Es
/// lebt nur, solange der Absender läuft, und hinterlässt keine Datei.
#[cfg(windows)]
mod win {
    use crate::instance::object_name;

    const SIZE: usize = 64;
    const MAP_WRITE: u32 = 0x2;
    const MAP_READ: u32 = 0x4;
    const PAGE_READWRITE: u32 = 0x4;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(file: isize, attr: *const u8, protect: u32, high: u32, low: u32, name: *const u16) -> isize;
        fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> isize;
        fn MapViewOfFile(h: isize, access: u32, high: u32, low: u32, bytes: usize) -> *mut u8;
        fn UnmapViewOfFile(p: *const u8) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }

    struct View {
        h: isize,
        p: *mut u8,
    }

    impl View {
        fn map(h: isize) -> Option<View> {
            if h == 0 {
                return None;
            }
            let p = unsafe { MapViewOfFile(h, MAP_READ | MAP_WRITE, 0, 0, SIZE) };
            let v = View { h, p };
            (!p.is_null()).then_some(v)
        }
        fn read(&self) -> String {
            // Erstes Byte ist die Länge, 0 heißt: abgeholt
            let n = unsafe { self.p.read_volatile() } as usize;
            (0..n.min(SIZE - 1)).map(|i| unsafe { self.p.add(1 + i).read_volatile() } as char).collect()
        }
        fn write(&self, text: &str) {
            let b = &text.as_bytes()[..text.len().min(SIZE - 1)];
            for (i, c) in b.iter().enumerate() {
                unsafe { self.p.add(1 + i).write_volatile(*c) };
            }
            unsafe { self.p.write_volatile(b.len() as u8) };
        }
    }

    impl Drop for View {
        fn drop(&mut self) {
            unsafe {
                if !self.p.is_null() {
                    UnmapViewOfFile(self.p);
                }
                CloseHandle(self.h);
            }
        }
    }

    /// Hinterlegte Adresse; verschwindet mit diesem Wert.
    pub struct Post(Option<View>);

    impl Post {
        pub fn new(key: &str) -> Self {
            let name = object_name("join");
            let h = unsafe { CreateFileMappingW(-1, std::ptr::null(), PAGE_READWRITE, 0, SIZE as u32, name.as_ptr()) };
            let v = View::map(h);
            if let Some(v) = &v {
                v.write(key);
            }
            Post(v)
        }

        /// Wartet, bis das Fenster die Adresse abgeholt hat. Es kann gerade
        /// erst starten, deshalb bis zu fünf Sekunden.
        pub fn wait_collected(&self) {
            for _ in 0..100 {
                if self.0.as_ref().is_none_or(|v| v.read().is_empty()) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    /// Holt eine hinterlegte Adresse ab, höchstens einmal.
    pub fn collect() -> Option<String> {
        let name = object_name("join");
        let v = View::map(unsafe { OpenFileMappingW(MAP_READ | MAP_WRITE, 0, name.as_ptr()) })?;
        let key = v.read();
        v.write("");
        // Noch einmal prüfen: Der Speicher ist für andere Programme beschreibbar.
        super::parse(&super::url(&key))
    }
}

#[cfg(not(windows))]
pub struct Post;
#[cfg(not(windows))]
impl Post {
    pub fn new(_: &str) -> Self {
        Post
    }
    pub fn wait_collected(&self) {}
}
#[cfg(not(windows))]
pub fn collect() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clean_join_links() {
        let key = Some("203.0.113.7:27016".to_string());
        for ok in [
            "dzserverlist://join/203.0.113.7:27016",
            "DZServerList://Join/203.0.113.7:27016/",
            "dzserverlist://join/203.0.113.7%3A27016",
            "dzserverlist://join/203.0.113.7:27016?from=discord",
            " dzserverlist://join/203.0.113.7:27016 ",
        ] {
            assert_eq!(parse(ok), key, "{ok}");
        }
        for bad in [
            "",
            "--window",
            "dzserverlist://",
            "dzserverlist://join/",
            "dzserverlist://join/example.org:27016",
            "dzserverlist://join/203.0.113.7",
            "dzserverlist://join/203.0.113.7:0",
            "dzserverlist://join/203.0.113.7:99999",
            "dzserverlist://join/0.0.0.0:27016",
            "dzserverlist://join/255.255.255.255:27016",
            "dzserverlist://join/224.0.0.1:27016",
            "dzserverlist://join/203.0.113.7:27016 -exe calc.exe",
            "dzserverlist://settings/203.0.113.7:27016",
            "https://join/203.0.113.7:27016",
            "dzserverlistä//join/1.2.3.4:5",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&url("203.0.113.7:27016")), key);
    }

    #[cfg(windows)]
    #[test]
    fn handed_over_once() {
        let post = Post::new("203.0.113.7:27016");
        assert_eq!(collect().as_deref(), Some("203.0.113.7:27016"));
        post.wait_collected();
        assert_eq!(collect(), None);
        drop(post);
        assert_eq!(collect(), None);
    }
}
