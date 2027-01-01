//! "Sag Bescheid, wenn ein Platz frei ist."
//!
//! Der Launcher fragt die gemerkten Server direkt (A2S), dafür braucht er weder
//! Steam noch das Fenster. Deshalb läuft das auch im Hintergrundprozess weiter.

use std::time::Duration;

use crate::a2s;
use crate::steam::{self, ServerDto};
use crate::store::{Store, TrayText, Watch};

const EVERY: Duration = Duration::from_secs(15);
/// Danach ist die Frage verjährt.
const MAX_AGE: u64 = 24 * 3600;
pub const MAX_WATCHES: usize = 10;

/// Frei heißt: Ein Platz ist da und niemand steht davor in der Warteschlange.
fn free(s: &ServerDto) -> bool {
    s.max_players > 0 && s.players < s.max_players && s.kw.queue.unwrap_or(0) == 0
}

/// Läuft, solange der Prozess lebt. `on_free` bekommt jeden Server einmal.
pub async fn run(store: &Store, on_free: impl Fn(Watch, ServerDto)) {
    loop {
        for (w, s) in check(store).await {
            on_free(w, s);
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// Fragt alle gemerkten Server und nimmt die freien und verjährten heraus.
async fn check(store: &Store) -> Vec<(Watch, ServerDto)> {
    let list = store.data.lock().map(|d| d.watch.clone()).unwrap_or_default();
    if list.is_empty() {
        return Vec::new();
    }
    let got = a2s::infos(list.iter().filter_map(|w| steam::parse_key(&w.key)).collect()).await;
    let now = crate::now();
    let hits: Vec<_> = list
        .iter()
        .filter_map(|w| Some((w.clone(), got.iter().find(|s| s.key == w.key && free(s))?.clone())))
        .collect();
    let old = |w: &Watch| now.saturating_sub(w.at) > MAX_AGE;
    if hits.is_empty() && !list.iter().any(old) {
        return hits;
    }
    // Nur melden, was noch in der Liste steht: Der Spieler kann während der
    // Abfrage abgebrochen haben.
    store
        .change(|d| {
            let hits = hits.into_iter().filter(|(w, _)| d.watch.iter().any(|x| x.key == w.key)).collect::<Vec<_>>();
            d.watch.retain(|w| !old(w) && !hits.iter().any(|(h, _)| h.key == w.key));
            hits
        })
        .unwrap_or_default()
}

/// Windows-Meldung. Ein Klick darauf ruft `on_click` auf.
#[cfg(windows)]
pub fn toast(identifier: &str, text: &TrayText, name: &str, s: &ServerDto, on_click: impl Fn() + Send + 'static) {
    use tauri_winrt_notification::{Duration, Toast};
    let res = Toast::new(&app_id(identifier))
        .title(&text.slot_title)
        .text1(name)
        .text2(&format!("{}/{} · {}", s.players, s.max_players, text.slot_hint))
        .duration(Duration::Long)
        .on_activated(move |_| {
            on_click();
            Ok(())
        })
        .show();
    if let Err(e) = res {
        crate::perf(&format!("toast: {e}"));
    }
}

#[cfg(not(windows))]
pub fn toast(_: &str, _: &TrayText, _: &str, _: &ServerDto, _: impl Fn() + Send + 'static) {}

/// Unter welchem Programm Windows die Meldung zeigt. Der Installer trägt die
/// Kennung in die Startmenü-Verknüpfung ein, im Store vergibt sie Windows. Die
/// Entwicklerversion hat keine Verknüpfung und leiht sich die der PowerShell.
#[cfg(windows)]
fn app_id(identifier: &str) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentApplicationUserModelId(len: *mut u32, id: *mut u16) -> i32;
    }
    if cfg!(debug_assertions) {
        return tauri_winrt_notification::Toast::POWERSHELL_APP_ID.to_string();
    }
    let mut buf = [0u16; 130];
    let mut len = buf.len() as u32;
    if unsafe { GetCurrentApplicationUserModelId(&mut len, buf.as_mut_ptr()) } == 0 && len > 1 {
        return String::from_utf16_lossy(&buf[..len as usize - 1]);
    }
    identifier.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dayz_rules::Keywords;

    fn server(players: i32, max: i32, queue: Option<u32>) -> ServerDto {
        ServerDto {
            key: "1.2.3.4:5".into(),
            ip: "1.2.3.4".into(),
            query_port: 5,
            game_port: 1,
            name: "x".into(),
            map: "x".into(),
            raw_map: "x".into(),
            players,
            max_players: max,
            bots: Some(0),
            ping: 1,
            query_ping: None,
            password: false,
            version: 0,
            exp: false,
            kw: Keywords { queue, ..Default::default() },
        }
    }

    #[test]
    fn free_means_no_queue() {
        assert!(free(&server(59, 60, Some(0))) && free(&server(59, 60, None)));
        assert!(!free(&server(60, 60, None)));
        // Ein Platz, aber andere warten schon
        assert!(!free(&server(59, 60, Some(3))));
        assert!(!free(&server(0, 0, None)));
    }

    /// Nachgebauter Server: erst voll, dann frei. Gemeldet wird genau einmal.
    #[tokio::test]
    async fn reports_once() {
        use std::sync::atomic::{AtomicU8, Ordering};
        static PLAYERS: AtomicU8 = AtomicU8::new(60);
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let key = sock.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let mut b = [0u8; 64];
            while let Ok((_, from)) = sock.recv_from(&mut b).await {
                let mut d = b"\xFF\xFF\xFF\xFFI\x11Voll\0enoch\0dayz\0DayZ\0\0\0".to_vec();
                d.extend_from_slice(&[PLAYERS.load(Ordering::SeqCst), 60, 0, b'd', b'w', 0, 1]);
                d.extend_from_slice(b"1.30.164484\0\x20battleye,lqs0\0");
                sock.send_to(&d, from).await.unwrap();
            }
        });
        let dir = std::env::temp_dir().join(format!("dzl-slots-{}", std::process::id()));
        let store = Store::load(dir.clone());
        let w = |key: &str, at| Watch { key: key.into(), name: "Voll".into(), at };
        store.change(|d| d.watch = vec![w(&key, crate::now()), w("192.0.2.1:1", 5)]).unwrap();
        // voll: bleibt gemerkt, der verjährte Eintrag fliegt raus
        assert!(check(&store).await.is_empty());
        assert_eq!(store.data.lock().unwrap().watch.len(), 1);
        PLAYERS.store(59, Ordering::SeqCst);
        let hit = check(&store).await;
        assert_eq!((hit.len(), hit[0].1.players, hit[0].1.version), (1, 59, 130164484));
        assert!(check(&store).await.is_empty());
        assert!(Store::load(dir.clone()).data.lock().unwrap().watch.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
