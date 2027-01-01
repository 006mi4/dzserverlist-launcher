//! Eigener Thread für die Steamworks-API.
//!
//! Steam ruft seine Rückmeldungen nur auf dem Thread auf, der
//! `run_callbacks` pumpt, und die Callback-Typen sind nicht `Send`. Deshalb
//! gehört der gesamte Steam-Verkehr einem Thread; der Rest der App spricht ihn
//! über einen Befehlskanal an und bekommt Antworten über oneshot-Kanäle oder
//! Tauri-Events.
//!
//! Der Launcher meldet sich bei Steam als DayZ (AppID 221100) an. Nur so darf
//! er die Serverliste von DayZ abfragen und Workshop-Mods für DayZ
//! abonnieren. Steam muss laufen und DayZ muss im Konto sein.

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use steamworks::{
    Client, ItemState, PublishedFileId, ServerListCallbacks, ServerListRequest,
    ServerRulesCallbacks,
};
use tokio::sync::oneshot;

use crate::dayz_rules::{parse_keywords, pretty_map, Keywords};

pub const DAYZ_APP_ID: u32 = 221100;
/// DayZ Experimental: eigenes Spiel mit eigener Serverliste, Mods aus demselben Workshop
pub const EXP_APP_ID: u32 = 1024020;

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDto {
    /// "ip:queryPort", eindeutig und stabil
    pub key: String,
    pub ip: String,
    pub query_port: u16,
    pub game_port: u16,
    pub name: String,
    pub map: String,
    pub raw_map: String,
    pub players: i32,
    pub max_players: i32,
    /// Bots laut Server, in `players` enthalten. DayZ selbst meldet immer 0.
    /// None: Eintrag aus einem alten Zwischenspeicher ohne dieses Feld
    #[serde(default)]
    pub bots: Option<i32>,
    pub ping: u32,
    /// Antwortzeit der Serverabfrage, wenn `ping` stattdessen die längere
    /// Laufzeit bis zur IP zeigt (icmp.rs)
    #[serde(default)]
    pub query_ping: Option<u32>,
    pub password: bool,
    /// 130164484 für 1.30.164484, 0 = unbekannt
    pub version: i32,
    /// Server für DayZ Experimental
    #[serde(default)]
    pub exp: bool,
    pub kw: Keywords,
}

impl ServerDto {
    fn from_item(it: &steamworks::GameServerItem) -> Self {
        let ip = it.addr.to_string();
        Self {
            key: format!("{}:{}", ip, it.query_port),
            ip,
            query_port: it.query_port,
            game_port: it.connection_port,
            name: it.server_name.trim().to_string(),
            map: pretty_map(&it.map),
            raw_map: it.map.clone(),
            players: it.players.max(0),
            max_players: it.max_players.max(0),
            bots: Some(it.bot_players.max(0)),
            ping: it.ping.as_millis().min(9999) as u32,
            query_ping: None,
            password: it.have_password,
            version: it.server_version,
            exp: it.appid == EXP_APP_ID,
            kw: parse_keywords(&it.tags),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamStatus {
    pub ready: bool,
    pub error: Option<String>,
    pub persona: Option<String>,
    pub dayz_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModState {
    pub workshop_id: String,
    pub title: Option<String>,
    /// Bytes laut Workshop (vor dem Download bekannt)
    pub size: Option<u64>,
    pub subscribed: bool,
    pub installed: bool,
    pub needs_update: bool,
    pub downloading: bool,
    pub downloaded: u64,
    pub total: u64,
    pub folder: Option<String>,
}

/// Angaben aus dem Workshop zu einem Mod
#[derive(Debug, Clone)]
pub struct ModMeta {
    pub title: String,
    /// Bytes laut Workshop. Steam gibt hier nur 32 Bit her, ab 2 GB ist der Wert
    /// unbrauchbar; was noch zu laden ist, fragt mods::workshop_sizes ab.
    pub size: u64,
    /// Vorschaubild, verkleinert
    pub preview: Option<String>,
}

/// Adresse des Vorschaubilds, von Steam auf 128 px verkleinert. Nur die beiden
/// Bildserver von Steam, die auch in der CSP (tauri.conf.json) stehen.
fn preview_thumb(url: &str) -> Option<String> {
    const HOSTS: [&str; 2] = ["https://images.steamusercontent.com/", "https://steamuserimages-a.akamaihd.net/"];
    if !HOSTS.iter().any(|h| url.starts_with(h)) {
        return None;
    }
    let base = url.split(['?', '#']).next().unwrap_or(url);
    Some(format!("{base}?imw=128&imh=128&ima=fit&impolicy=Letterbox&letterbox=false"))
}

pub type Rules = Vec<(Vec<u8>, Vec<u8>)>;

pub enum Cmd {
    Status(oneshot::Sender<SteamStatus>),
    /// Startet die komplette Internet-Serverliste. Ergebnisse kommen über
    /// `on_batch`; `on_done` meldet das Ende. true: auch DayZ Experimental.
    RefreshList(bool),
    /// Fragt einen einzelnen Server neu ab (für Details und Favoriten).
    Ping(SocketAddrV4, oneshot::Sender<Option<ServerDto>>),
    Rules(SocketAddrV4, oneshot::Sender<Result<Rules, String>>),
    ModMeta(Vec<u64>, oneshot::Sender<HashMap<u64, ModMeta>>),
    ModStates(Vec<u64>, oneshot::Sender<Vec<ModState>>),
    /// Abonnieren (falls nötig) und Download mit hoher Priorität anstoßen.
    Ensure(Vec<u64>),
    /// Download anstoßen, auch wenn Steam den Mod für vollständig hält
    Download(u64),
    /// Abonnieren und laden, auch wenn der Mod noch als abonniert gilt
    Subscribe(u64),
    /// Abbestellen; zurück kommen die, bei denen es geklappt hat
    Unsubscribe(Vec<u64>, oneshot::Sender<Vec<u64>>),
    /// Alle abonnierten Workshop-Items des Kontos (für DayZ)
    Subscribed(oneshot::Sender<Vec<u64>>),
    /// Steam-Freunde mit Status und, falls sie auf einem Server sind, dessen Adresse
    Friends(oneshot::Sender<Vec<FriendDto>>),
    /// Eigenes laufendes Spiel laut Steam: None = kein Spiel, Some(None) = DayZ
    /// ohne Server (Hauptmenü), Some(Some(..)) = DayZ auf ip, gamePort, queryPort
    MyGame(oneshot::Sender<Option<Option<(std::net::Ipv4Addr, u16, u16)>>>),
    /// Avatare (64 × 64) als data-URL; fehlende werden bei Steam angefordert
    Avatars(Vec<u64>, oneshot::Sender<HashMap<String, String>>),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendDto {
    pub steam_id: String,
    pub name: String,
    /// Eigener Spitzname für den Freund, falls vergeben
    pub nick: Option<String>,
    /// online, away, busy, snooze, trade, play, offline
    pub state: &'static str,
    /// App-ID des Spiels, das gerade läuft
    pub app_id: Option<u32>,
    pub in_dayz: bool,
    /// "ip:queryPort" wie in der Serverliste, wenn Steam den Server kennt
    pub server: Option<String>,
    pub server_ip: Option<String>,
    pub game_port: Option<u16>,
}

fn friends(c: &Client) -> Vec<FriendDto> {
    use steamworks::{FriendFlags, FriendState};
    let mut out: Vec<FriendDto> = c
        .friends()
        .get_friends(FriendFlags::IMMEDIATE)
        .into_iter()
        .map(|f| {
            let state = match f.state() {
                FriendState::Offline | FriendState::Invisible => "offline",
                FriendState::Online => "online",
                FriendState::Busy => "busy",
                FriendState::Away => "away",
                FriendState::Snooze => "snooze",
                FriendState::LookingToTrade => "trade",
                FriendState::LookingToPlay => "play",
            };
            let game = f.game_played();
            let app_id = game.as_ref().map(|g| g.game.app_id().0).filter(|a| *a != 0);
            let in_dayz = app_id == Some(DAYZ_APP_ID);
            let addr = game
                .as_ref()
                .filter(|g| in_dayz && !g.game_address.is_unspecified() && g.game_port != 0)
                .map(|g| (g.game_address.to_string(), g.game_port, g.query_port));
            // 0 und 0xFFFF bedeuten: Query-Port unbekannt
            let server = addr
                .as_ref()
                .filter(|(_, _, q)| *q != 0 && *q != 0xFFFF)
                .map(|(ip, _, q)| format!("{ip}:{q}"));
            FriendDto {
                steam_id: f.id().raw().to_string(),
                name: f.name(),
                nick: f.nick_name().filter(|n| !n.is_empty()),
                state,
                app_id,
                in_dayz,
                server,
                server_ip: addr.as_ref().map(|a| a.0.clone()),
                game_port: addr.as_ref().map(|a| a.1),
            }
        })
        .collect();
    // Nur in der Entwicklerversion: DZ_FAKE_FRIEND=ip:queryPort:gamePort lässt den
    // ersten Freund so erscheinen, als spiele er dort DayZ (zum Testen der Ansicht).
    #[cfg(debug_assertions)]
    if let (Ok(v), Some(f)) = (std::env::var("DZ_FAKE_FRIEND"), out.first_mut()) {
        let p: Vec<&str> = v.split(':').collect();
        if p.len() == 3 {
            f.in_dayz = true;
            f.app_id = Some(DAYZ_APP_ID);
            f.state = "online";
            f.server = Some(format!("{}:{}", p[0], p[1]));
            f.server_ip = Some(p[0].to_string());
            f.game_port = p[2].parse().ok();
        }
    }
    // In DayZ zuerst, dann anderes Spiel, dann online, dann offline; je nach Name
    let rank = |f: &FriendDto| match (f.in_dayz, f.app_id.is_some(), f.state) {
        (true, _, _) => 0,
        (_, true, _) => 1,
        (_, _, "offline") => 3,
        _ => 2,
    };
    out.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// RGBA-Pixel als unkomprimiertes 32-Bit-BMP in einer data-URL.
fn avatar_data_url(rgba: &[u8], size: u32) -> String {
    use base64::Engine;
    let px = (size * size * 4) as usize;
    let mut b = Vec::with_capacity(54 + px);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(54 + px as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(size as i32).to_le_bytes());
    b.extend_from_slice(&(-(size as i32)).to_le_bytes()); // negativ: Zeilen von oben nach unten
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0; 4]); // BI_RGB
    b.extend_from_slice(&(px as u32).to_le_bytes());
    b.extend_from_slice(&[0; 16]);
    for p in rgba.chunks_exact(4).take((size * size) as usize) {
        b.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    format!("data:image/bmp;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))
}

pub struct ListSink {
    pub on_batch: Box<dyn Fn(Vec<ServerDto>) + Send>,
    pub on_done: Box<dyn Fn(usize) + Send>,
}

#[derive(Clone)]
pub struct SteamHandle {
    tx: Sender<Cmd>,
}

impl SteamHandle {
    pub fn send(&self, cmd: Cmd) -> Result<(), String> {
        self.tx.send(cmd).map_err(|_| crate::msg("Steam-Thread beendet", &[]))
    }
}

pub fn spawn(sink: ListSink) -> SteamHandle {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("steam".into())
        .spawn(move || run(rx, sink))
        .expect("Steam-Thread");
    SteamHandle { tx }
}

/// Steam liefert je Abfrage höchstens 10 000 Server. Gemessen am 25.12.2026:
/// Ohne Filter waren davon nur 65 echt, der Rest gefälschte Einträge. Mit
/// `hasplayers` zählt Steam die Spieler selbst (angemeldete Konten), dort kamen
/// 3 191 echte und 6 gefälschte. Deshalb zuerst diese Liste, danach die
/// ungefilterte, die auch leere Server findet. Die Experimental-Liste ist kurz
/// (46 Server) und läuft ganz vorn, aber nur, wenn DayZ Experimental
/// installiert ist. Hinten käme sie erst nach über zwei Minuten.
const LIST_STAGES: [(u32, &[(&str, &str)]); 3] =
    [(EXP_APP_ID, &[]), (DAYZ_APP_ID, &[("hasplayers", "1")]), (DAYZ_APP_ID, &[])];

fn first_stage(with_exp: bool) -> usize {
    usize::from(!with_exp)
}

struct ListState {
    /// Index in LIST_STAGES
    stage: usize,
    req: Option<Arc<Mutex<ServerListRequest>>>,
    buf: Rc<RefCell<Vec<ServerDto>>>,
    count: Rc<RefCell<usize>>,
    done: Rc<RefCell<bool>>,
    last_flush: Instant,
}

fn run(rx: Receiver<Cmd>, sink: ListSink) {
    let mut client: Option<Client> = None;
    let mut last_error: Option<String> = None;
    let mut last_try = Instant::now() - Duration::from_secs(60);
    let mut list: Option<ListState> = None;
    let sink = Rc::new(sink);

    loop {
        if client.is_none() && last_try.elapsed() > Duration::from_secs(3) {
            last_try = Instant::now();
            match Client::init_app(DAYZ_APP_ID) {
                Ok(c) => {
                    crate::perf("steam init ok");
                    client = Some(c);
                    last_error = None;
                }
                Err(e) => last_error = Some(e.to_string()),
            }
        }

        // Befehle abarbeiten
        loop {
            let cmd = match rx.recv_timeout(Duration::from_millis(15)) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            handle(cmd, client.as_ref(), &last_error, &mut list, &sink);
        }

        if let Some(c) = &client {
            c.run_callbacks();
        }

        // Liste in Paketen an die Oberfläche geben, nicht Server für Server.
        if let Some(st) = &mut list {
            let finished = *st.done.borrow();
            if finished || st.last_flush.elapsed() > Duration::from_millis(250) {
                let batch: Vec<ServerDto> = st.buf.borrow_mut().drain(..).collect();
                if !batch.is_empty() {
                    let n = *st.count.borrow();
                    if n == batch.len() || n / 1000 != (n - batch.len()) / 1000 {
                        crate::perf(&format!("list {n} servers"));
                    }
                    (sink.on_batch)(batch);
                }
                st.last_flush = Instant::now();
            }
            if finished {
                let n = *st.count.borrow();
                let next = st.stage + 1;
                crate::perf(&format!("list stage {} done {n}", st.stage));
                if let Some(req) = st.req.take() {
                    let _ = req.lock().map(|mut r| r.release());
                }
                list = client.as_ref().and_then(|c| request_list(c, next, n));
                if list.is_none() {
                    (sink.on_done)(n);
                }
            }
        }
    }
}

/// Startet die Abfrage `stage` aus LIST_STAGES. `count` zählt über alle Stufen
/// weiter. None, wenn es die Stufe nicht gibt oder Steam ablehnt.
fn request_list(c: &Client, stage: usize, count: usize) -> Option<ListState> {
    let (app, filters) = LIST_STAGES.get(stage)?;
    let filters: HashMap<&str, &str> = filters.iter().copied().collect();
    let buf = Rc::new(RefCell::new(Vec::new()));
    let count = Rc::new(RefCell::new(count));
    let done = Rc::new(RefCell::new(false));
    let (b1, c1, d1) = (buf.clone(), count.clone(), done.clone());
    let callbacks = ServerListCallbacks::new(
        Box::new(move |req, idx| {
            let item = req.lock().ok().and_then(|r| r.get_server_details(idx).ok());
            if let Some(item) = item {
                b1.borrow_mut().push(ServerDto::from_item(&item));
                *c1.borrow_mut() += 1;
            }
        }),
        Box::new(|_req, _idx| {}),
        Box::new(move |_req, _resp| {
            *d1.borrow_mut() = true;
        }),
    );
    let req = c
        .matchmaking_servers()
        .internet_server_list(steamworks::AppId(*app), &filters, callbacks)
        .ok()?;
    Some(ListState { stage, req: Some(req), buf, count, done, last_flush: Instant::now() })
}

fn handle(
    cmd: Cmd,
    client: Option<&Client>,
    last_error: &Option<String>,
    list: &mut Option<ListState>,
    sink: &Rc<ListSink>,
) {
    match cmd {
        Cmd::Status(reply) => {
            let status = match client {
                Some(c) => {
                    let dir = c.apps().app_install_dir(steamworks::AppId(DAYZ_APP_ID));
                    SteamStatus {
                        ready: true,
                        error: None,
                        persona: Some(c.friends().name()),
                        dayz_dir: (!dir.is_empty()).then_some(dir),
                    }
                }
                None => SteamStatus {
                    ready: false,
                    error: last_error.clone(),
                    persona: None,
                    dayz_dir: None,
                },
            };
            let _ = reply.send(status);
        }

        Cmd::RefreshList(with_exp) => {
            crate::perf("refresh requested");
            let Some(c) = client else {
                (sink.on_done)(0);
                return;
            };
            if let Some(old) = list.take() {
                if let Some(req) = old.req {
                    // Läuft die alte Abfrage noch, gibt Steam sie erst danach frei.
                    if let Ok(mut r) = req.lock() {
                        let _ = r.release();
                    }
                }
            }
            *list = request_list(c, first_stage(with_exp), 0);
            if list.is_none() {
                (sink.on_done)(0);
            }
        }

        Cmd::Ping(addr, reply) => {
            let Some(c) = client else {
                let _ = reply.send(None);
                return;
            };
            let slot = Rc::new(RefCell::new(Some(reply)));
            let s2 = slot.clone();
            c.matchmaking_servers().ping_server(
                *addr.ip(),
                addr.port(),
                steamworks::PingCallbacks::new(
                    Box::new(move |item| {
                        if let Some(r) = slot.borrow_mut().take() {
                            let _ = r.send(Some(ServerDto::from_item(&item)));
                        }
                    }),
                    Box::new(move || {
                        if let Some(r) = s2.borrow_mut().take() {
                            let _ = r.send(None);
                        }
                    }),
                ),
            );
        }

        Cmd::Rules(addr, reply) => {
            let Some(c) = client else {
                let _ = reply.send(Err(crate::msg("Steam ist nicht verbunden", &[])));
                return;
            };
            let rules: Rc<RefCell<Rules>> = Rc::new(RefCell::new(Vec::new()));
            let slot = Rc::new(RefCell::new(Some(reply)));
            let (r1, r2, s1, s2) = (rules.clone(), rules, slot.clone(), slot);
            c.matchmaking_servers().server_rules(
                *addr.ip(),
                addr.port(),
                ServerRulesCallbacks::new(
                    Box::new(move |k, v| {
                        r1.borrow_mut().push((k.to_bytes().to_vec(), v.to_bytes().to_vec()));
                    }),
                    Box::new(move || {
                        if let Some(r) = s1.borrow_mut().take() {
                            let _ = r.send(Err(crate::msg("Server antwortet nicht", &[])));
                        }
                    }),
                    Box::new(move || {
                        if let Some(r) = s2.borrow_mut().take() {
                            let _ = r.send(Ok(r2.borrow_mut().drain(..).collect()));
                        }
                    }),
                ),
            );
        }

        Cmd::ModMeta(ids, reply) => {
            let Some(c) = client else {
                let _ = reply.send(HashMap::new());
                return;
            };
            if ids.is_empty() {
                let _ = reply.send(HashMap::new());
                return;
            }
            let q = c
                .ugc()
                .query_items(ids.iter().map(|i| PublishedFileId(*i)).collect());
            match q {
                Ok(q) => q.fetch(move |res| {
                    let mut out = HashMap::new();
                    if let Ok(res) = res {
                        for i in 0..res.returned_results() {
                            if let Some(r) = res.get(i) {
                                let meta = ModMeta {
                                    title: r.title,
                                    size: r.file_size as u64,
                                    preview: res.preview_url(i).and_then(|u| preview_thumb(&u)),
                                };
                                out.insert(r.published_file_id.0, meta);
                            }
                        }
                    }
                    let _ = reply.send(out);
                }),
                Err(_) => {
                    let _ = reply.send(HashMap::new());
                }
            }
        }

        Cmd::ModStates(ids, reply) => {
            let Some(c) = client else {
                let _ = reply.send(Vec::new());
                return;
            };
            let ugc = c.ugc();
            let out = ids
                .into_iter()
                .map(|id| {
                    let f = PublishedFileId(id);
                    let st = ugc.item_state(f);
                    let (downloaded, total) = ugc.item_download_info(f).unwrap_or((0, 0));
                    let info = ugc.item_install_info(f);
                    ModState {
                        workshop_id: id.to_string(),
                        title: None,
                        size: info.as_ref().map(|i| i.size_on_disk),
                        subscribed: st.contains(ItemState::SUBSCRIBED),
                        installed: st.contains(ItemState::INSTALLED),
                        needs_update: st.contains(ItemState::NEEDS_UPDATE),
                        downloading: st.contains(ItemState::DOWNLOADING)
                            || st.contains(ItemState::DOWNLOAD_PENDING),
                        downloaded,
                        total,
                        folder: info.map(|i| i.folder),
                    }
                })
                .collect();
            let _ = reply.send(out);
        }

        Cmd::MyGame(reply) => {
            let _ = reply.send(client.and_then(my_game));
        }

        Cmd::Friends(reply) => {
            let list = client.map(|c| friends(c)).unwrap_or_default();
            let _ = reply.send(list);
        }

        Cmd::Avatars(ids, reply) => {
            let mut out = HashMap::new();
            if let Some(c) = client {
                let fr = c.friends();
                for id in ids {
                    let f = fr.get_friend(steamworks::SteamId::from_raw(id));
                    match f.medium_avatar() {
                        Some(rgba) => {
                            out.insert(id.to_string(), avatar_data_url(&rgba, 64));
                        }
                        None => {
                            // Steam lädt das Bild nach; beim nächsten Mal ist es da.
                            fr.request_user_information(steamworks::SteamId::from_raw(id), false);
                        }
                    }
                }
            }
            let _ = reply.send(out);
        }

        Cmd::Subscribed(reply) => {
            let ids = client
                .map(|c| c.ugc().subscribed_items(false).into_iter().map(|f| f.0).collect())
                .unwrap_or_default();
            let _ = reply.send(ids);
        }

        Cmd::Ensure(ids) => {
            let Some(c) = client else { return };
            let ugc = c.ugc();
            for id in ids {
                let f = PublishedFileId(id);
                let st = ugc.item_state(f);
                if !st.contains(ItemState::SUBSCRIBED) {
                    // UGC ist nicht Send, der Client schon.
                    let c2 = c.clone();
                    ugc.subscribe_item(f, move |_res| {
                        let _ = c2.ugc().download_item(f, true);
                    });
                } else if !st.contains(ItemState::INSTALLED) || st.contains(ItemState::NEEDS_UPDATE)
                {
                    ugc.download_item(f, true);
                }
            }
        }

        Cmd::Download(id) => {
            if let Some(c) = client {
                c.ugc().download_item(PublishedFileId(id), true);
            }
        }

        // In einer Rückmeldung nie eine neue Abfrage mit Rückmeldung starten:
        // steamworks hält dabei eine Sperre und bliebe für immer stehen.
        // Deshalb sind Abbestellen und Abonnieren zwei Befehle.
        Cmd::Subscribe(id) => {
            let Some(c) = client else { return };
            let (f, c2) = (PublishedFileId(id), c.clone());
            c.ugc().subscribe_item(f, move |_res| {
                let _ = c2.ugc().download_item(f, true);
            });
        }

        Cmd::Unsubscribe(ids, reply) => {
            let Some(c) = client.filter(|_| !ids.is_empty()) else {
                let _ = reply.send(Vec::new());
                return;
            };
            let gone = Arc::new(Mutex::new((ids.len(), Vec::new(), Some(reply))));
            for id in ids {
                let gone = gone.clone();
                c.ugc().unsubscribe_item(PublishedFileId(id), move |res| {
                    let Ok(mut g) = gone.lock() else { return };
                    g.0 -= 1;
                    if res.is_ok() {
                        g.1.push(id);
                    }
                    if g.0 == 0 {
                        let done = std::mem::take(&mut g.1);
                        if let Some(r) = g.2.take() {
                            let _ = r.send(done);
                        }
                    }
                });
            }
        }
    }
}

/// Eigenes Spiel laut Steam, siehe Cmd::MyGame
fn my_game(c: &Client) -> Option<Option<(Ipv4Addr, u16, u16)>> {
    let me = c.friends().get_friend(c.user().steam_id());
    let g = me.game_played()?;
    if g.game.app_id().0 != DAYZ_APP_ID {
        return None;
    }
    Some((!g.game_address.is_unspecified() && g.game_port != 0).then_some((g.game_address, g.game_port, g.query_port)))
}

/// Hilfsprozess `--my-game` (background.rs): meldet sich kurz bei Steam an und
/// schreibt "ip gamePort queryPort" oder "none". Endet nach spätestens 4 Sekunden.
pub fn print_my_game() -> ! {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(4));
        crate::hard_exit(0);
    });
    let mut found = None;
    if let Ok(c) = Client::init_app(DAYZ_APP_ID) {
        for _ in 0..20 {
            c.run_callbacks();
            found = my_game(&c).flatten();
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    match found {
        Some((ip, gp, qp)) => println!("{ip} {gp} {qp}"),
        None => println!("none"),
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    crate::hard_exit(0)
}

pub fn parse_key(key: &str) -> Option<SocketAddrV4> {
    let (ip, port) = key.rsplit_once(':')?;
    Some(SocketAddrV4::new(ip.parse::<Ipv4Addr>().ok()?, port.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_only_from_steam_and_small() {
        let want = "https://images.steamusercontent.com/ugc/1/AB/?imw=128&imh=128&ima=fit&impolicy=Letterbox&letterbox=false";
        assert_eq!(preview_thumb("https://images.steamusercontent.com/ugc/1/AB/").as_deref(), Some(want));
        // Schon vorhandene Parameter werden ersetzt, nicht doppelt angehängt.
        assert_eq!(preview_thumb("https://images.steamusercontent.com/ugc/1/AB/?imw=5000").as_deref(), Some(want));
        assert!(preview_thumb("https://steamuserimages-a.akamaihd.net/ugc/1/AB/").is_some());
        assert_eq!(preview_thumb(""), None);
        assert_eq!(preview_thumb("http://images.steamusercontent.com/ugc/1/AB/"), None);
        assert_eq!(preview_thumb("https://images.steamusercontent.com.example.org/a"), None);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Braucht laufendes Steam mit DayZ im Konto:
    /// cargo test live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_rules_and_list() {
        let (btx, brx) = mpsc::channel::<usize>();
        let (dtx, drx) = mpsc::channel::<usize>();
        let h = spawn(ListSink {
            on_batch: Box::new(move |b| {
                let _ = btx.send(b.len());
            }),
            on_done: Box::new(move |n| {
                let _ = dtx.send(n);
            }),
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        rt.block_on(async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let (tx, rx) = oneshot::channel();
            h.send(Cmd::Status(tx)).unwrap();
            let st = rx.await.unwrap();
            println!("status: {:?}", st);
            assert!(st.ready, "Steam nicht bereit");

            let addr = parse_key(&std::env::var("DZ_PROBE").expect("DZ_PROBE=ip:queryPort eines DayZ-Servers setzen")).unwrap();
            let (tx, rx) = oneshot::channel();
            h.send(Cmd::Rules(addr, tx)).unwrap();
            let rules = tokio::time::timeout(Duration::from_secs(15), rx).await.unwrap().unwrap().unwrap();
            for (k, v) in rules.iter().filter(|(k, _)| k.len() > 2) {
                println!("rule {} = {}", String::from_utf8_lossy(k), String::from_utf8_lossy(v));
            }
            println!("binary parts: {}", rules.iter().filter(|(k, _)| k.len() == 2).count());
            let mods = crate::dayz_rules::parse_mods(&rules);
            for m in &mods {
                println!("mod {} {}", m.workshop_id, m.name);
            }

            h.send(Cmd::RefreshList(false)).unwrap();
        });
        let start = Instant::now();
        let mut got = 0;
        loop {
            while let Ok(n) = brx.try_recv() {
                got += n;
            }
            if let Ok(n) = drx.try_recv() {
                println!("list done: {n} servers ({}s)", start.elapsed().as_secs());
                break;
            }
            if start.elapsed() > Duration::from_secs(120) {
                println!("list timeout after 120s, got {got}");
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("batched: {got}");
    }

    /// Steam gibt die Serverliste von DayZ Experimental heraus, obwohl der
    /// Launcher als DayZ angemeldet ist.
    /// cargo test live_exp -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_exp_list() {
        let c = Client::init_app(DAYZ_APP_ID).expect("Steam");
        let st = request_list(&c, first_stage(true), 0).expect("Abfrage");
        let t = Instant::now();
        while !*st.done.borrow() && t.elapsed() < Duration::from_secs(25) {
            c.run_callbacks();
            std::thread::sleep(Duration::from_millis(20));
        }
        let list = st.buf.borrow();
        println!("{} servers after {:?}", list.len(), t.elapsed());
        assert!(!list.is_empty() && list.iter().all(|s| s.exp && s.version > 100_000_000));
    }
}
