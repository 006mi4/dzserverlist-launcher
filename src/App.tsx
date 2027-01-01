import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { invoke } from "@tauri-apps/api/core";
import {
  api,
  bytes,
  fmt,
  joinLink,
  onBatch,
  onDone,
  onGame,
  onJoin,
  onProbed,
  onProgress,
  onSlotFree,
  shownName,
  SITE,
  type Data,
  type Friend,
  type Game,
  type Listed,
  type Progress,
  type Server,
  type SlotFree,
  type SlSync,
  type UpdateInfo,
  type Status,
} from "./api";
import { MAP_IMAGES, ModThumb, Ping, perspective, TrustCtx, useDubious } from "./parts";
import { assess, byPlayers, confirms, counts, type Trust } from "./plausible";
import { dubiousText, ServerRow, Verified, VirtualRows } from "./row";
import { HistoryPage } from "./history";
import { PlayerChart } from "./chart";
import { PlaytimeCard, PlaytimeCtx, usePlaytime } from "./playtime";
import { DEMO, DEMO_PERSONA, demoFriends } from "./demo";
import { InstalledCtx, JoinDialog, PlayBox, SlotBar, useDetails, type Installed, type PlayFn, type PlayProps } from "./join";
import { ContextMenu, type MenuAt, type MenuItem, type OpenMenu } from "./menu";
import { ModChips, ModFilter, modsMatch, useModIndex, type ModPick } from "./modfilter";
import { ModsPage } from "./mods";
import { DayzDirDialog, SettingsPage } from "./pages";
import { UpdateBar } from "./update";
import { GameBar, isStarting, startText } from "./game";
import { FriendsCtx, FriendsHere, FriendsPage, friendsByServer, slAsFriends, type FriendsInfo } from "./friends";
import { errText, lang, locale, t, tNodes } from "./i18n";
import { longVersion } from "./version";

type Tab = "servers" | "favorites" | "friends" | "history" | "mods" | "settings";
type Sort = "players" | "ping" | "votes" | "name";
type Chip = "listed" | "played" | "1pp" | "3pp" | "modded" | "vanilla" | "free" | "nopw" | "empty" | "exp" | "hidden";

const collator = new Intl.Collator(locale(), { sensitivity: "base", numeric: true });

export default function App() {
  const [tab, setTab] = useState<Tab>("servers");
  const [status, setStatus] = useState<Status | null>(null);
  const [data, setData] = useState<Data | null>(null);
  const [listed, setListed] = useState<Map<string, Listed>>(new Map());

  // Serverliste: Map im Ref, Version im State (10 000 Einträge, viele Pakete)
  const servers = useRef(new Map<string, Server>());
  const [rev, setRev] = useState(0);
  // Bestätigt die Spielerliste die gemeldete Zahl? (plausible.ts)
  const lists = useRef(new Map<string, boolean>());
  const asking = useRef(false);
  const [loading, setLoading] = useState(false);
  const [probing, setProbing] = useState(false);
  // Während der Aktualisierung: welche Server schon frisch geantwortet haben
  const fresh = useRef<Set<string> | null>(null);
  // Viele Pakete kurz hintereinander: höchstens alle 120 ms neu rendern
  const bumpTimer = useRef(0);
  const bump = useCallback(() => {
    if (bumpTimer.current) return;
    bumpTimer.current = window.setTimeout(() => {
      bumpTimer.current = 0;
      setRev((r) => r + 1);
    }, 120);
  }, []);

  const [selected, setSelected] = useState<string | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [launching, setLaunching] = useState<Server | null>(null);
  // Was DayZ macht, meldet der Rust-Teil; das Startfenster lässt sich ausblenden.
  const [game, setGame] = useState<Game | null>(null);
  const [hideStart, setHideStart] = useState(false);
  const [toast, setToast] = useState<{ text: string; bad?: boolean } | null>(null);

  const say = useCallback((text: string, bad = false) => {
    setToast({ text, bad });
    window.setTimeout(() => setToast(null), 3500);
  }, []);

  // Die Liste bleibt stehen und wird an Ort und Stelle aktualisiert.
  const refresh = useCallback(() => {
    setLoading(true);
    // Wer nur gerade nicht geantwortet hat, bekommt eine neue Chance
    for (const [k, ok] of lists.current) if (!ok) lists.current.delete(k);
    api
      .refresh()
      .then((started) => {
        if (started) {
          fresh.current = new Set();
          setProbing(true);
        }
      })
      .catch((e) => {
        setLoading(false);
        say(errText(e), true);
      });
  }, [say]);

  // Steam-Status abfragen, bis Steam bereit ist; dann die Liste laden.
  useEffect(() => {
    invoke("perf_mark", { msg: "ui mounted" });
    let stop = false;
    let started = false;
    const tick = async () => {
      try {
        const st = await api.status();
        if (stop) return;
        if (DEMO) st.steam.persona = DEMO_PERSONA;
        setStatus(st);
        if (st.steam.ready && !started) {
          started = true;
          refresh();
        }
      } catch {
        /* Steam-Thread startet noch */
      }
    };
    tick();
    const id = window.setInterval(tick, 5000);
    return () => {
      stop = true;
      window.clearInterval(id);
    };
  }, [refresh]);

  useEffect(() => {
    const subs = [
      onBatch((batch) => {
        for (const s of batch) {
          servers.current.set(s.key, s);
          fresh.current?.add(s.key);
        }
        bump();
      }),
      onDone((n) => {
        setLoading(false);
        invoke("perf_mark", { msg: `steam done ${n}` });
      }),
      onProbed((r) => {
        for (const k of r.dead) servers.current.delete(k);
        fresh.current = null;
        setProbing(false);
        bump();
        invoke("perf_mark", { msg: `probed ${r.answered}, ${r.dead.length} offline` });
      }),
      onProgress((p) => setProgress(p.stage === "idle" ? null : p)),
    ];
    // Erst zuhören, dann die bekannte Liste holen: so geht kein Paket verloren.
    Promise.all(subs)
      .then(() => api.cached())
      .then((c) => {
        for (const s of c.servers) if (!servers.current.has(s.key)) servers.current.set(s.key, s);
        if (c.probing) fresh.current = new Set();
        setProbing(c.probing);
        setRev((r) => r + 1);
        requestAnimationFrame(() => invoke("perf_mark", { msg: `cache painted (${c.servers.length})` }));
      })
      .catch(() => {});
    api.data().then(setData).catch(() => {});
    api
      .listed()
      .then((list) => {
        const m = new Map<string, Listed>();
        for (const l of list) if (l.ip && l.queryPort) m.set(`${l.ip}:${l.queryPort}`, l);
        setListed(m);
        // Banner vorladen, damit sie beim Scrollen und Suchen sofort da sind
        for (const l of list) if (l.banner) new Image().src = l.banner;
      })
      .catch(() => {});
    return () => {
      subs.forEach((p) => p.then((un) => un()));
    };
  }, [bump]);

  useEffect(() => {
    const sub = onGame((g) => {
      setGame(g);
      if (g.ended === "noStart") say(t("DayZ ist nicht gestartet. Läuft Steam, und hast du die Windows-Abfrage bestätigt?"), true);
      if (g.ended === "early") say(t("DayZ wurde beendet, bevor du auf dem Server warst."), true);
    });
    sub.then(() => api.gameState()).then((g) => setGame((cur) => cur ?? g)).catch(() => {});
    return () => {
      sub.then((un) => un());
    };
  }, [say]);

  const playtime = usePlaytime();
  // Symbol neben der Uhr in der Sprache der Oberfläche
  useEffect(() => {
    api
      .setTrayText({
        open: t("DZServerList Launcher öffnen"),
        quit: t("Ganz beenden"),
        slotTitle: t("Platz frei"),
        slotHint: t("Klick hier, um beizutreten."),
      })
      .catch(() => {});
  }, []);

  const favorites = useMemo(() => new Set(data?.favorites ?? []), [data]);
  const played = useMemo(
    () => new Set([...(data?.history ?? []).map((h) => h.key), ...playtime.servers.map((x) => x.key)]),
    [data, playtime],
  );

  const hidden = useMemo(() => new Set(data?.hidden ?? []), [data]);
  const saved = useMemo(() => new Set(data?.passwords ?? []), [data]);
  const watched = useMemo(() => new Set((data?.watch ?? []).map((w) => w.key)), [data]);
  // Server, deren Mods beim Aufräumen zählen
  const mine = useMemo(() => [...new Set([...favorites, ...played, ...watched])], [favorites, played, watched]);

  /** Etwas im Rust-Teil ändern und den neuen Stand holen */
  const change = useCallback(
    async (what: Promise<unknown>) => {
      try {
        await what;
      } catch (e) {
        say(errText(e), true);
      }
      setData(await api.data());
    },
    [say],
  );
  const toggleFav = useCallback((key: string) => change(api.toggleFavorite(key)), [change]);

  const installed: Installed = useMemo(
    () => ({ version: status?.gameVersion ?? null, exp: status?.exp ?? false, expVersion: status?.expVersion ?? null }),
    [status?.gameVersion, status?.exp, status?.expVersion],
  );

  // Beitritts-Link: Der Rust-Teil hält den Server bereit, bis die Oberfläche ihn holt
  const [join, setJoin] = useState<string | null>(null);
  const [slot, setSlot] = useState<SlotFree | null>(null);
  useEffect(() => {
    const take = () => api.takeJoin().then((k) => k && setJoin(k)).catch(() => {});
    const subs = [
      onJoin(take),
      onSlotFree((s) => {
        setSlot(s);
        api.data().then(setData).catch(() => {});
      }),
    ];
    subs[0].then(take);
    return () => {
      subs.forEach((p) => p.then((un) => un()));
    };
  }, []);
  const closeJoin = useCallback(() => setJoin(null), []);

  const copy = useCallback(
    (text: string, done: string) => {
      navigator.clipboard.writeText(text).then(
        () => say(done),
        () => say(t("Kopieren hat nicht geklappt"), true),
      );
    },
    [say],
  );

  const [menu, setMenu] = useState<MenuAt | null>(null);
  const openMenu: OpenMenu = useCallback((e, s) => {
    e.preventDefault();
    setMenu({ x: e.clientX, y: e.clientY, s });
  }, []);
  const closeMenu = useCallback(() => setMenu(null), []);

  // Steam-Freunde: Steam hält die Daten lokal, die Abfrage kostet fast nichts.
  const [friendList, setFriendList] = useState<Friend[] | null>(null);
  const [avatars, setAvatars] = useState<Record<string, string>>({});
  const steamReady = status?.steam.ready ?? false;
  useEffect(() => {
    if (!steamReady) return;
    let off = false;
    const have = new Set<string>();
    const tick = async () => {
      if (DEMO) {
        const d = demoFriends(servers.current);
        setFriendList(d.list);
        setAvatars(d.avatars);
        return;
      }
      const list = await api.friends().catch(() => null);
      if (off || !list) return;
      setFriendList(list);
      const missing = list.map((f) => f.steamId).filter((id) => !have.has(id));
      if (missing.length) {
        const got = await api.friendAvatars(missing).catch(() => ({}) as Record<string, string>);
        if (off) return;
        const ids = Object.keys(got);
        if (ids.length) {
          ids.forEach((id) => have.add(id));
          setAvatars((a) => ({ ...a, ...got }));
        }
      }
    };
    tick();
    const id = window.setInterval(tick, 10000);
    return () => {
      off = true;
      window.clearInterval(id);
    };
  }, [steamReady]);

  // Selbst-Update: kurz nach dem Start und dann alle 6 Stunden prüfen
  const [upd, setUpd] = useState<UpdateInfo | null>(null);
  useEffect(() => {
    const check = () => api.updateCheck().then((u) => u && setUpd(u)).catch(() => {});
    const t = window.setTimeout(check, 4000);
    const id = window.setInterval(check, 6 * 3600 * 1000);
    return () => {
      window.clearTimeout(t);
      window.clearInterval(id);
    };
  }, []);

  // Freunde über das dzserverlist.com-Konto: alle 30 s Status melden und holen
  const [sl, setSl] = useState<SlSync | null>(null);
  const syncSl = useCallback(() => {
    if (DEMO) return;
    api.accountSync().then(setSl).catch(() => {});
  }, []);
  useEffect(() => {
    if (!steamReady) return;
    syncSl();
    const id = window.setInterval(syncSl, 30000);
    return () => window.clearInterval(id);
  }, [steamReady, syncSl]);

  const friends: FriendsInfo = useMemo(() => {
    const extra = slAsFriends(sl?.friends ?? []);
    const list = [...(friendList ?? []), ...extra.friends];
    return { list, byServer: friendsByServer(list, servers.current), avatars: { ...avatars, ...extra.avatars } };
    // rev: neue Server können Freunde erst zuordenbar machen
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [friendList, avatars, sl, rev]);

  // Server von Freunden, die noch nicht in der Liste stehen, direkt abfragen
  const ensureServerRef = useRef<((k: string) => void) | null>(null);
  useEffect(() => {
    for (const k of friends.byServer.keys()) if (!servers.current.has(k)) ensureServerRef.current?.(k);
  }, [friends.byServer]);

  /** Server, die (noch) nicht in der Liste stehen, einzeln anpingen. */
  const ensureServer = useCallback(async (key: string) => {
    if (servers.current.has(key)) return;
    const s = await api.ping(key).catch(() => null);
    if (s) {
      servers.current.set(s.key, s);
      setRev((r) => r + 1);
    }
  }, []);
  ensureServerRef.current = ensureServer;

  // Eingetragene Server direkt abfragen: Steam liefert längst nicht jeden
  // Server in seiner Liste, darunter oft genau die mit den meisten Votes.
  useEffect(() => {
    if (!listed.size) return;
    const t = window.setTimeout(() => {
      for (const k of listed.keys()) if (!servers.current.has(k)) ensureServer(k);
    }, 1500);
    return () => window.clearTimeout(t);
  }, [listed, ensureServer]);

  const play = useCallback(
    async (s: Server, password: string | null, remember = false) => {
      setJoin(null);
      setSlot((x) => (x?.key === s.key ? null : x));
      setLaunching(s);
      setHideStart(false);
      setProgress({ stage: "rules", done: 0, total: 0, bytes: 0, bytesTotal: 0, current: null });
      try {
        await api.play(s, password, remember);
        setData(await api.data());
      } catch (e) {
        say(errText(e), true);
      } finally {
        setProgress(null);
      }
    },
    [say],
  );

  // Nur in der Entwicklerversion: Strg+Umschalt+L zeigt das Startfenster mit
  // einem simulierten Download (zum Prüfen der Darstellung ohne echte Mods)
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "l")) return;
      const s = [...servers.current.values()].find((x) => listed.get(x.key)?.banner) ?? null;
      setLaunching(s);
      const total = 2_400_000_000;
      let b = 0;
      setProgress({ stage: "rules", done: 0, total: 0, bytes: 0, bytesTotal: 0, current: null });
      const id = window.setInterval(() => {
        b += 38_000_000;
        if (b >= total) {
          window.clearInterval(id);
          setProgress({ stage: "launch", done: 7, total: 7, bytes: total, bytesTotal: total, current: null });
          window.setTimeout(() => setProgress(null), 2500);
          return;
        }
        const done = Math.floor((b / total) * 7);
        setProgress({ stage: "download", done, total: 7, bytes: b, bytesTotal: total, current: ["CF", "Dabs Framework", "Expansion Core", "Expansion Map Assets", "BuilderItems", "Code Lock", "MuchCarKey"][done] });
      }, 500);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [listed]);

  // Gefälschte Einträge aus Steams Liste zählen weder als Server noch als Spieler
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const trust = useMemo(() => assess(servers.current.values(), lists.current), [rev]);
  // Wer Bots meldet, muss seine Spielerzahl erst mit der Spielerliste belegen
  useEffect(() => {
    if (asking.current || !trust.ask.length) return;
    const keys = trust.ask.slice(0, 400);
    const claimed = new Map(keys.map((k) => [k, servers.current.get(k)?.players ?? 0]));
    asking.current = true;
    api
      .playerLists(keys)
      .then((got) => {
        for (const k of keys) lists.current.set(k, confirms(got[k], claimed.get(k)!));
        asking.current = false;
        bump();
      })
      .catch(() => {
        asking.current = false;
      });
  }, [trust, bump]);

  const sel = selected ? (servers.current.get(selected) ?? null) : null;
  const inDayz = friends.list.filter((f) => f.inDayz).length + (sl?.incoming?.length ?? 0);

  const openServer = (key: string) => {
    ensureServer(key);
    setSelected(key);
    setTab("servers");
  };
  const steamOk = status?.steam.ready ?? false;
  const withDetail = tab === "servers" || tab === "favorites" || tab === "history";

  const starting = isStarting(game);
  // Das große Fenster nur für Starts von hier; sonst reicht die Leiste oben.
  const startHere = starting && !hideStart && launching !== null && game?.server?.key === launching.key;
  const gameKey = game?.server?.key;
  useEffect(() => {
    if (gameKey) ensureServer(gameKey);
  }, [gameKey, ensureServer]);

  const playProps = (s: Server): PlayProps => ({
    onPlay: play,
    busy: progress !== null || starting,
    playing: game?.phase === "playing" && gameKey === s.key,
    saved: saved.has(s.key),
    onForget: () => change(api.forgetPassword(s.key)),
    watched: watched.has(s.key),
    onWatch: (on) => change(api.watchSlot(s.key, shownName(s.name, listed.get(s.key)), on)),
  });
  const menuItems = (s: Server): MenuItem[] => [
    { label: favorites.has(s.key) ? t("Aus Favoriten entfernen") : t("Zu Favoriten"), run: () => toggleFav(s.key) },
    { label: t("Beitritts-Link kopieren"), run: () => copy(joinLink(s.key), t("Link kopiert")) },
    ...(s.gamePort ? [{ label: t("IP kopieren"), run: () => copy(`${s.ip}:${s.gamePort}`, t("IP kopiert")) }] : []),
    hidden.has(s.key)
      ? { label: t("Wieder einblenden"), run: () => change(api.toggleHidden(s.key)) }
      : {
          label: t("Server ausblenden"),
          run: () => {
            if (selected === s.key) setSelected(null);
            change(api.toggleHidden(s.key)).then(() => say(t("Ausgeblendet. Über den Filter „Ausgeblendete“ holst du ihn zurück.")));
          },
        },
  ];
  const joinServer = join ? (servers.current.get(join) ?? null) : null;

  return (
    <InstalledCtx.Provider value={installed}>
    <div className="app">
      <header className="top">
        <div className="logo">
          DZ<span>SERVER</span>LIST <small>LAUNCHER</small>
        </div>
        <nav className="nav">
          <NavBtn tab="servers" cur={tab} set={setTab} label={t("Server")} n={trust.servers ? fmt(trust.servers) : null} />
          <NavBtn tab="favorites" cur={tab} set={setTab} label={t("Favoriten")} n={favorites.size ? String(favorites.size) : null} />
          <NavBtn
            tab="friends"
            cur={tab}
            set={setTab}
            label={t("Freunde")}
            n={inDayz ? String(inDayz) : null}
            hot={inDayz > 0}
          />
          <NavBtn tab="history" cur={tab} set={setTab} label={t("Verlauf")} n={null} />
          <NavBtn tab="mods" cur={tab} set={setTab} label={t("Mods")} n={null} />
          <NavBtn tab="settings" cur={tab} set={setTab} label={t("Einstellungen")} n={null} />
        </nav>
        <div className="steam" title={status?.steam.error ? errText(status.steam.error) : ""}>
          <i className={`dot ${status ? (steamOk ? "" : "off") : "wait"}`} />
          {status
            ? steamOk
              ? status.steam.persona
              : t("Steam nicht verbunden")
            : t("Verbinde mit Steam")}
        </div>
      </header>

      <div className="upd-slot">
        <UpdateBar info={upd} onDismiss={() => setUpd(null)} />
        {game && !startHere && !progress ? (
          <GameBar
            g={game}
            server={gameKey ? servers.current.get(gameKey) : undefined}
            listed={gameKey ? listed.get(gameKey) : undefined}
            onOpen={openServer}
          />
        ) : null}
        {slot ? <SlotBar slot={slot} onJoin={() => (setJoin(slot.key), setSlot(null))} onClose={() => setSlot(null)} /> : null}
      </div>
      <FriendsCtx.Provider value={friends}>
      <PlaytimeCtx.Provider value={playtime}>
      <TrustCtx.Provider value={trust}>
      <div className={`body ${sel && withDetail ? "with-detail" : ""}`}>
        {tab === "servers" || tab === "favorites" ? (
          <Browser
            key={tab}
            scope={tab}
            servers={servers.current}
            rev={rev}
            listed={listed}
            favorites={favorites}
            played={played}
            loading={loading}
            probing={probing}
            fresh={fresh.current?.size ?? 0}
            trust={trust}
            steamOk={steamOk}
            steamError={status?.steam.error ?? null}
            selected={selected}
            onSelect={setSelected}
            onFav={toggleFav}
            onRefresh={refresh}
            onPlay={play}
            hidden={hidden}
            saved={saved}
            onMenu={openMenu}
            game={game}
            ensure={ensureServer}
          />
        ) : tab === "friends" ? (
          <FriendsPage
            steamOk={steamOk}
            loaded={friendList !== null}
            servers={servers.current}
            sl={sl}
            onSlChanged={syncSl}
            say={say}
            onOpen={openServer}
            onJoin={(key) => {
              if (!key) return;
              const s = servers.current.get(key);
              // Ohne Passwort direkt starten, sonst erst die Details mit Passwortfeld
              if (s && (!s.password || saved.has(key))) play(s, null);
              else openServer(key);
            }}
          />
        ) : tab === "history" ? (
          <HistoryPage
            data={data}
            servers={servers.current}
            rev={rev}
            listed={listed}
            favorites={favorites}
            selected={selected}
            onSelect={setSelected}
            onFav={toggleFav}
            onPlay={play}
            saved={saved}
            onMenu={openMenu}
            game={game}
            ensure={ensureServer}
          />
        ) : tab === "mods" ? (
          <ModsPage steamOk={steamOk} mine={mine} say={say} />
        ) : (
          <SettingsPage data={data} status={status} onSaved={async () => setData(await api.data())} say={say} onUpdate={setUpd} />
        )}

        {sel && withDetail ? (
          <Detail
            key={sel.key}
            s={sel}
            listed={listed.get(sel.key)}
            fav={favorites.has(sel.key)}
            onFav={() => toggleFav(sel.key)}
            onClose={() => setSelected(null)}
            play={playProps(sel)}
            copy={copy}
            say={say}
          />
        ) : null}
      </div>
      </TrustCtx.Provider>
      </PlaytimeCtx.Provider>
      </FriendsCtx.Provider>

      {join && !progress && !startHere ? (
        <JoinDialog
          key={join}
          k={join}
          s={joinServer}
          listed={listed.get(join)}
          steamOk={steamOk}
          ensure={ensureServer}
          onDetails={() => {
            openServer(join);
            closeJoin();
          }}
          onClose={closeJoin}
          {...playProps(joinServer ?? ({ key: join, name: join } as Server))}
        />
      ) : null}
      {menu ? <ContextMenu at={menu} title={shownName(menu.s.name, listed.get(menu.s.key))} items={menuItems(menu.s)} onClose={closeMenu} /> : null}
      {progress || startHere ? (
        <LaunchOverlay
          p={progress ?? { stage: "launch", done: 0, total: 0, bytes: 0, bytesTotal: 0, current: null }}
          g={progress ? null : game}
          s={launching}
          listed={launching ? listed.get(launching.key) : undefined}
          onHide={() => setHideStart(true)}
        />
      ) : null}
      {status && !status.dayzDir ? (
        <DayzDirDialog
          onDone={async () => {
            setStatus(await api.status());
            setData(await api.data());
            say(t("DayZ-Ordner eingetragen"));
          }}
        />
      ) : null}
      {toast ? <div className={`toast ${toast.bad ? "bad" : ""}`}>{toast.text}</div> : null}
    </div>
    </InstalledCtx.Provider>
  );
}

function NavBtn(p: { tab: Tab; cur: Tab; set: (t: Tab) => void; label: string; n: string | null; hot?: boolean }) {
  return (
    <button aria-current={p.cur === p.tab ? "page" : undefined} onClick={() => p.set(p.tab)}>
      {p.label}
      {p.n ? <span className={`n ${p.hot ? "hot" : ""}`}>{p.n}</span> : null}
    </button>
  );
}

/* ------------------------------------------------------------------ */

type BrowserProps = {
  scope: "servers" | "favorites";
  servers: Map<string, Server>;
  rev: number;
  listed: Map<string, Listed>;
  favorites: Set<string>;
  played: Set<string>;
  loading: boolean;
  probing: boolean;
  fresh: number;
  trust: Trust;
  steamOk: boolean;
  steamError: string | null;
  selected: string | null;
  onSelect: (k: string | null) => void;
  onFav: (k: string) => void;
  onRefresh: () => void;
  onPlay: PlayFn;
  hidden: Set<string>;
  /** Server mit gemerktem Passwort */
  saved: Set<string>;
  onMenu: OpenMenu;
  game: Game | null;
  ensure: (k: string) => void;
};

const PINGS = [30, 50, 80, 120, 150, 250];
/** Filter-Chips; Texte erst beim Rendern übersetzt */
const chipList = (): [Chip, string][] => [
  ["listed", "DZServerList"],
  ["played", t("Schon gespielt")],
  ["1pp", "1PP"],
  ["3pp", "3PP"],
  ["modded", t("Mit Mods")],
  ["vanilla", "Vanilla"],
  ["free", t("Freie Plätze")],
  ["nopw", t("Ohne Passwort")],
  ["empty", t("Leere ausblenden")],
];
const DEFAULT_CHIPS: Chip[] = ["empty"];

// Kleinbuchstaben einmal pro Serverobjekt: die Suche läuft bei jedem Tastendruck
const lowerNames = new WeakMap<Server, string>();
function searchText(s: Server, l?: Listed): string {
  let t = lowerNames.get(s);
  if (t === undefined) {
    t = `${s.name} ${l?.longName ?? ""} ${s.key} ${s.ip}:${s.gamePort} ${s.map}`.toLowerCase();
    lowerNames.set(s, t);
  }
  return t;
}

function Browser(p: BrowserProps) {
  const [q, setQ] = useState("");
  const [map, setMap] = useState<string | null>(null);
  const [maxPing, setMaxPing] = useState<number | null>(null);
  const [sort, setSort] = useState<Sort>("players");
  const [chips, setChips] = useState<Set<Chip>>(new Set(DEFAULT_CHIPS));
  const toggle = (c: Chip) =>
    setChips((old) => {
      const n = new Set(old);
      if (n.has(c)) n.delete(c);
      else {
        n.add(c);
        if (c === "1pp") n.delete("3pp");
        if (c === "3pp") n.delete("1pp");
        if (c === "modded") n.delete("vanilla");
        if (c === "vanilla") n.delete("modded");
      }
      return n;
    });
  const [mods, setMods] = useState<ModPick>(new Map());
  const [modsOpen, setModsOpen] = useState(false);
  const own = useContext(InstalledCtx);
  const favs = p.scope === "favorites";
  const onlyHidden = !favs && chips.has("hidden") && p.hidden.size > 0;
  const onlyExp = chips.has("exp") && own.exp;
  const filtered = q !== "" || map !== null || maxPing !== null || mods.size > 0 || chips.size !== DEFAULT_CHIPS.length || !DEFAULT_CHIPS.every((c) => chips.has(c));
  const reset = () => {
    setQ("");
    setMap(null);
    setMaxPing(null);
    setMods(new Map());
    setChips(new Set(DEFAULT_CHIPS));
  };

  // Favoriten, die Steam (noch) nicht geliefert hat, direkt anfragen.
  useEffect(() => {
    for (const k of p.favorites) p.ensure(k);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.favorites]);

  const all = useMemo(() => [...p.servers.values()], [p.servers, p.rev]);

  // Eine eingegebene Adresse (IP:Query-Port) direkt abfragen
  useEffect(() => {
    const k = q.trim();
    if (/^\d{1,3}(\.\d{1,3}){3}:\d{2,5}$/.test(k)) p.ensure(k);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [q]);

  const { bad } = p.trust;
  // Alle Karten, die der Launcher gerade kennt, nach Anzahl glaubwürdiger Server
  const maps = useMemo(() => {
    const m = new Map<string, number>();
    for (const s of all) if (s.map && counts(p.trust, s.key)) m.set(s.map, (m.get(s.map) ?? 0) + 1);
    return [...m.entries()].sort((a, b) => b[1] - a[1] || collator.compare(a[0], b[0]));
  }, [all, p.trust]);

  // Erst sortieren, dann filtern: beim Tippen läuft nur noch der Filter (Echtzeit)
  const sorted = useMemo(() => {
    const votes = (s: Server) => p.listed.get(s.key)?.votes30 ?? -1;
    const most = byPlayers(p.trust);
    const out = [...all];
    out.sort((a, b) => {
      switch (sort) {
        case "ping":
          return (a.ping || 9999) - (b.ping || 9999);
        case "name":
          return collator.compare(a.name, b.name);
        case "votes":
          return votes(b) - votes(a) || most(a, b);
        default:
          return most(a, b) || (a.ping || 9999) - (b.ping || 9999);
      }
    });
    return out;
  }, [all, p.trust, sort, p.listed]);

  const base = useMemo(() => {
    const t0 = performance.now();
    const needle = q.trim().toLowerCase();
    const out = sorted.filter((s) => {
      const l = p.listed.get(s.key);
      if (favs && !p.favorites.has(s.key)) return false;
      if (!favs && p.hidden.has(s.key) !== onlyHidden) return false;
      // Experimental ist ein eigenes Spiel und steht nicht zwischen den anderen
      if (favs ? onlyExp && !s.exp : s.exp !== onlyExp) return false;
      if (map && s.map !== map) return false;
      if (maxPing !== null && (!s.ping || s.ping > maxPing)) return false;
      if (chips.has("listed") && !l) return false;
      if (chips.has("played") && !p.played.has(s.key)) return false;
      if (chips.has("1pp") && !s.kw.firstPerson) return false;
      if (chips.has("3pp") && s.kw.firstPerson) return false;
      if (chips.has("modded") && !s.kw.modded) return false;
      if (chips.has("vanilla") && s.kw.modded) return false;
      if (chips.has("free") && s.players >= s.maxPlayers) return false;
      if (chips.has("nopw") && s.password) return false;
      if (chips.has("empty") && !favs && !onlyHidden && s.players === 0 && !l && !p.favorites.has(s.key)) return false;
      if (needle && !searchText(s, l).includes(needle)) return false;
      return true;
    });
    const ms = performance.now() - t0;
    if (ms > 16) invoke("perf_mark", { msg: `slow filter ${ms.toFixed(1)} ms (${all.length} → ${out.length})` });
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sorted, q, map, maxPing, chips, p.listed, p.favorites, p.played, p.hidden, favs, onlyHidden, onlyExp]);

  // Die Modlisten holt der Launcher erst, wenn jemand danach filtert. Gefälschte
  // Einträge (oft Zehntausende Kopien echter Server) zählen auch hier nicht.
  const askMods = modsOpen || mods.size > 0;
  const honest = useMemo(() => (askMods ? base.filter((s) => counts(p.trust, s.key)) : []), [askMods, base, p.trust]);
  const index = useModIndex(askMods && !p.probing, honest);
  const rows = useMemo(
    () => (mods.size ? base.filter((s) => modsMatch(s, mods)) : base),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [base, mods, index.rev],
  );

  // Angezeigte Anzahl wie oben ohne die unglaubwürdigen; findet eine Suche nur solche, zählen sie
  const shownCount = useMemo(() => rows.reduce((n, s) => n + Number(counts(p.trust, s.key)), 0) || rows.length, [rows, p.trust]);

  // Eigene Favoriten stehen in der Serverliste ganz oben, in der gewählten Sortierung
  const favRows = useMemo(
    () => (p.scope === "servers" ? rows.filter((s) => p.favorites.has(s.key)) : []),
    [rows, p.favorites, p.scope],
  );

  // Bis zu 5 gesponserte Server, die zu den aktuellen Filtern passen, in der
  // von dzserverlist.com frisch gelosten Reihenfolge (gewichtet nach Betrag)
  const sponsored = useMemo(() => {
    if (p.scope !== "servers") return [];
    return rows
      .filter((s) => p.listed.get(s.key)?.sponsored && !p.favorites.has(s.key))
      .sort((a, b) => (p.listed.get(a.key)?.sponsorRank ?? 999) - (p.listed.get(b.key)?.sponsorRank ?? 999))
      .slice(0, 5);
  }, [rows, p.listed, p.favorites, p.scope]);

  // Favoriten, dann gesponserte Plätze, dann der Rest: alles in einer scrollenden Liste
  const listRows = useMemo(
    () => [
      ...favRows.map((s) => ({ key: s.key, s, ad: false })),
      ...sponsored.map((s) => ({ key: `ad:${s.key}`, s, ad: true })),
      ...(favRows.length ? rows.filter((s) => !p.favorites.has(s.key)) : rows).map((s) => ({ key: s.key, s, ad: false })),
    ],
    [favRows, sponsored, rows, p.favorites],
  );

  // Top 3 nach Votes der letzten 30 Tage, nur Server, die gerade erreichbar sind
  const top = useMemo(() => {
    return [...p.listed.values()]
      .filter((l) => l.votes30 > 0 && l.ip && l.queryPort && p.servers.has(`${l.ip}:${l.queryPort}`) && !p.hidden.has(`${l.ip}:${l.queryPort}`))
      .sort((a, b) => b.votes30 - a.votes30)
      .slice(0, 3);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.listed, p.rev, p.hidden]);

  const isFav = favs;
  const showTop = !isFav && top.length > 0 && !q && !map && !mods.size && !onlyHidden && !onlyExp;

  return (
    <section className="page">
      <div className="headrow">
        <div>
          <h1 className="h1">{isFav ? t("Favoriten") : t("DayZ Server")}</h1>
          <p className="live" title={bad.size ? t("{n} weitere Server melden unglaubwürdige Spielerzahlen und zählen hier nicht mit.", { n: fmt(bad.size) }) : undefined}>
            {p.steamOk || p.servers.size > 0 ? (
              <>
                <i className={`dot ${p.steamOk ? "" : "off"}`} />
                {tNodes("{players} Spieler auf {servers} Servern", {
                  players: <strong className="g">{fmt(p.trust.players)}</strong>,
                  servers: <strong>{fmt(p.trust.servers)}</strong>,
                })}
                {p.probing ? (
                  <span className="loading">
                    {t("Aktualisiere: {done} von {total} …", { done: fmt(Math.min(p.fresh, p.servers.size)), total: fmt(p.servers.size) })}
                  </span>
                ) : p.loading ? (
                  <span className="loading">{t("Steam sucht neue Server …")}</span>
                ) : !p.steamOk ? (
                  <span className="loading">{t("Steam nicht verbunden")}</span>
                ) : null}
              </>
            ) : (
              <>
                <i className="dot off" /> {t("Starte Steam und melde dich an. DayZ muss in deiner Bibliothek sein.")}
                {p.steamError ? <span className="loading">({errText(p.steamError)})</span> : null}
              </>
            )}
          </p>
        </div>
        <div className="search">
          <div className="search-in">
            <input
              className="input"
              placeholder={t("Server, IP oder Port suchen")}
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
            {q ? (
              <button className="search-x" title={t("Suche leeren")} onClick={() => setQ("")}>
                ✕
              </button>
            ) : null}
          </div>
          <button className="btn btn-ghost" onClick={p.onRefresh} disabled={!p.steamOk || p.probing}>
            {p.probing ? t("Aktualisiert …") : t("Neu laden")}
          </button>
        </div>
      </div>

      <div className="filters">
        <label className="sel">
          <span>{t("Karte")}</span>
          <select value={map ?? ""} onChange={(e) => setMap(e.target.value || null)}>
            <option value="">{t("Alle Karten ({n})", { n: fmt(p.trust.servers) })}</option>
            {maps.map(([m, n]) => (
              <option key={m} value={m}>
                {m} ({fmt(n)})
              </option>
            ))}
          </select>
        </label>
        <label className="sel">
          <span>{t("Max. Ping")}</span>
          <select value={maxPing ?? ""} onChange={(e) => setMaxPing(e.target.value ? Number(e.target.value) : null)}>
            <option value="">{t("Egal")}</option>
            {PINGS.map((n) => (
              <option key={n} value={n}>
                {t("bis {n} ms", { n })}
              </option>
            ))}
          </select>
        </label>
        <label className="sel">
          <span>{t("Sortieren")}</span>
          <select value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
            <option value="players">{t("Meiste Spieler")}</option>
            <option value="ping">{t("Bester Ping")}</option>
            <option value="votes">{t("Top Votes")}</option>
            <option value="name">{t("Name")}</option>
          </select>
        </label>
        <ModFilter servers={honest} pick={mods} onPick={setMods} open={modsOpen} onOpen={setModsOpen} index={index} />
        <span className="sep" />
        <ModChips pick={mods} onPick={setMods} />
        {own.exp ? (
          <button className="chip" aria-pressed={onlyExp} onClick={() => toggle("exp")}>
            Experimental
          </button>
        ) : null}
        {!isFav && p.hidden.size ? (
          <button className="chip" aria-pressed={onlyHidden} onClick={() => toggle("hidden")}>
            {t("Ausgeblendete ({n})", { n: p.hidden.size })}
          </button>
        ) : null}
        {chipList().filter(([k]) => !(isFav && k === "empty")).map(([k, l]) => (
          <button key={k} className="chip" aria-pressed={chips.has(k)} onClick={() => toggle(k)}>
            {l}
          </button>
        ))}
        {filtered ? (
          <button className="chip chip-reset" onClick={reset}>
            {t("Zurücksetzen")}
          </button>
        ) : null}
        {sponsored.length > 0 ? (
          <details className="ad-why">
            <summary>{t("Gesponsert: warum sehe ich das?")}</summary>
            <div className="ad-why-pop">
              {t(
                "Diese Plätze gehen an Server, die DZServerList mit einem monatlichen Abo unterstützen. Sie werden bei jedem Laden neu gelost, wer mehr unterstützt, erscheint öfter. Deine Favoriten stehen immer darüber, darunter folgt die normale Liste.",
              )}
            </div>
          </details>
        ) : null}
        <span className="count">
          {shownCount === 1
            ? tNodes("{n} Server##1", { n: <strong>{fmt(1)}</strong> })
            : tNodes("{n} Server", { n: <strong>{fmt(shownCount)}</strong> })}
        </span>
      </div>

      <VirtualRows
        rows={listRows}
        resetKey={`${q}|${map}|${maxPing}|${[...chips].join()}|${sort}|${[...mods].join()}`}
        head={
          showTop ? (
            <div className="podium">
              {top.map((l, i) => {
                const s = p.servers.get(`${l.ip}:${l.queryPort}`)!;
                const color = ["var(--gold)", "var(--silver)", "var(--bronze)"][i];
                return (
                  <button key={l.id} className="pod" onClick={() => p.onSelect(s.key)}>
                    <div className="pod-bar" style={{ background: color }} />
                    <div className="pod-in">
                      <div className="pod-rank" style={{ color }}>
                        #{i + 1}
                      </div>
                      <div className="pod-name">
                        {shownName(l.name, l)}
                        {l.verified ? <Verified /> : null}
                      </div>
                      <div className="pod-votes">
                        <div className="num">{fmt(l.votes30)}</div>
                        <div className="num-l">{t("Votes")}</div>
                      </div>
                      <div className="pod-meta">
                        {s.map} · {perspective(s)} · {t("{players}/{max} Spieler", { players: fmt(s.players), max: s.maxPlayers })}
                      </div>
                      <div className="pod-banner">
                        {l.banner ? <img src={l.banner} alt="" /> : <div className="ph">{l.name}</div>}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          ) : null
        }
        render={({ s, ad }) => (
          <ServerRow
            ad={ad}
            s={s}
            listed={p.listed.get(s.key)}
            fav={p.favorites.has(s.key)}
            selected={p.selected === s.key}
            onSelect={() => p.onSelect(s.key)}
            onFav={() => p.onFav(s.key)}
            onPlay={() => (s.password && !p.saved.has(s.key) ? p.onSelect(s.key) : p.onPlay(s, null))}
            onMenu={(e) => p.onMenu(e, s)}
            here={p.game?.server?.key === s.key ? p.game : null}
            busy={isStarting(p.game)}
          />
        )}
        empty={
          isFav ? (
            <div className="empty">
              <b>{t("Noch keine Favoriten")}</b>
              {t("Klick in der Liste auf den Stern neben einem Server.")}
            </div>
          ) : p.steamOk ? (
            <div className="empty">
              <b>{p.servers.size === 0 && p.loading ? t("Server werden geladen") : t("Kein Server passt")}</b>
              {p.servers.size === 0 && p.loading
                ? t("Steam schickt die Liste in Paketen.")
                : p.loading
                  ? t("Steam sucht noch nach weiteren Servern. Mit IP:Port findest du jeden Server sofort.")
                  : t("Lockere die Filter oder such nach etwas anderem.")}
              {filtered ? (
                <button className="btn btn-sm btn-ghost" style={{ marginTop: 12 }} onClick={reset}>
                  {t("Filter zurücksetzen")}
                </button>
              ) : null}
            </div>
          ) : (
            <div className="empty">
              <b>{t("Steam fehlt")}</b>
              {t("Der Launcher braucht den laufenden Steam-Client mit DayZ im Konto.")}
            </div>
          )
        }
      />
    </section>
  );
}

/* ------------------------------------------------------------------ */

function Detail(p: {
  s: Server;
  listed?: Listed;
  fav: boolean;
  onFav: () => void;
  onClose: () => void;
  play: PlayProps;
  copy: (text: string, done: string) => void;
  say: (t: string, bad?: boolean) => void;
}) {
  const { s, listed } = p;
  const { d, err } = useDetails(s.key);

  const dubious = useDubious(s);
  const missing = d ? d.mods.filter((m) => !m.installed) : [];
  const rule = (k: string) => d?.rules.find(([n]) => n === k)?.[1];
  const img = MAP_IMAGES[s.map];
  const version = longVersion(s.version) ?? (rule("requiredVersion") ? gameVersion(rule("requiredVersion")!) : null);

  return (
    <aside className="detail">
      {listed?.banner ? (
        <div className="d-hero banner">
          <img src={listed.banner} alt="" />
          <button className="d-close" onClick={p.onClose} title={t("Schließen")}>
            ✕
          </button>
        </div>
      ) : (
        <div className="d-hero">
          {img ? <img src={img} alt="" /> : null}
          <button className="d-close" onClick={p.onClose} title={t("Schließen")}>
            ✕
          </button>
        </div>
      )}
      <div className="d-in">
        <div className="d-head">
          {listed?.logo ? <img className="d-logo" src={listed.logo} alt="" /> : null}
          <h2 className="d-name">
            {shownName(s.name, listed)}
            {listed?.verified ? <Verified /> : null}
          </h2>
        </div>
        <div className="d-addr">
          <code>
            {s.ip}:{s.gamePort}
          </code>
          <button className="link" onClick={() => p.copy(`${s.ip}:${s.gamePort}`, t("IP kopiert"))}>
            {t("IP kopieren")}
          </button>
          <button
            className="link"
            title={t("Zum Teilen in Discord: Ein Klick öffnet den Launcher mit diesem Server.")}
            onClick={() => p.copy(joinLink(s.key), t("Link kopiert"))}
          >
            {t("Beitritts-Link kopieren")}
          </button>
          <button className="link" onClick={p.onFav}>
            {p.fav ? `★ ${t("Favorit")}` : `☆ ${t("Favorit")}`}
          </button>
        </div>

        <FriendsHere k={s.key} />

        <div className="stats">
          <div className="stat">
            <div className={`num ${dubious ? "dubious" : ""}`}>
              {fmt(s.players)}
              <small>/{s.maxPlayers}</small>
            </div>
            <div className="num-l">{s.kw.queue ? t("+{n} in der Warteschlange", { n: s.kw.queue }) : t("Spieler")}</div>
          </div>
          <div className="stat">
            <Ping ms={s.ping} query={s.queryPing} />
            <div className="num-l" style={{ textAlign: "right" }}>
              Ping
            </div>
          </div>
          <div className="stat">
            <div className="num">{s.kw.gameTime ?? "?"}</div>
            <div className="num-l">{t("Uhrzeit im Spiel")}</div>
          </div>
        </div>

        {dubious ? <p className="dubious-note">{dubiousText()}</p> : null}
        <PlaytimeCard k={s.key} />

        <dl className="facts">
          <dt>{t("Karte")}</dt>
          <dd>{s.map}</dd>
          <dt>{t("Ansicht")}</dt>
          <dd>{s.kw.firstPerson ? t("Nur 1. Person") : t("1. und 3. Person")}</dd>
          <dt>Hive</dt>
          <dd>{s.kw.privateHive === false ? "Public Hive" : s.kw.privateHive ? "Private Hive" : "?"}</dd>
          {s.kw.timeAccel ? (
            <>
              <dt>{t("Zeitraffer")}</dt>
              <dd>
                {t("Tag x{n}", { n: s.kw.timeAccel })}
                {s.kw.nightAccel ? `, ${t("Nacht x{n}", { n: s.kw.nightAccel })}` : ""}
              </dd>
            </>
          ) : null}
          <dt>BattlEye</dt>
          <dd>{s.kw.battleye ? t("Ja") : t("Nein")}</dd>
          {version ? (
            <>
              <dt>{t("Version")}</dt>
              <dd>
                {version}
                {s.exp ? " Experimental" : ""}
              </dd>
            </>
          ) : null}
        </dl>

        <PlayBox {...p.play} s={s} d={d} err={err} />

        {listed ? (
          <>
            <h3 className="h3">
              {t("Auf DZServerList")}{" "}
              <span>
                {listed.votes30 === 1
                  ? t("{n} Vote in 30 Tagen", { n: fmt(1) })
                  : t("{n} Votes in 30 Tagen", { n: fmt(listed.votes30) })}
              </span>
            </h3>
            <PlayerChart id={listed.id} />
            {listed.description ? <div className="desc">{listed.description}</div> : null}
            <div className="links">
              <button className="btn btn-sm btn-red" onClick={() => openUrl(`${SITE}/${lang}/server-list/${listed.id}`)}>
                {t("Voten")}
              </button>
              {listed.discord ? (
                <button className="btn btn-sm btn-ghost" onClick={() => openUrl(listed.discord!)}>
                  Discord
                </button>
              ) : null}
              {listed.website ? (
                <button className="btn btn-sm btn-ghost" onClick={() => openUrl(listed.website!)}>
                  {t("Webseite")}
                </button>
              ) : null}
            </div>
          </>
        ) : null}

        <h3 className="h3">
          {t("Mods")}{" "}
          <span>
            {d
              ? d.mods.length
                ? `${d.mods.length} · ${
                    missing.length
                      ? missing.length === 1
                        ? t("{n} fehlt", { n: 1 })
                        : t("{n} fehlen", { n: missing.length })
                      : t("alle da")
                  }`
                : t("keine")
              : ""}
          </span>
        </h3>
        {d ? (
          <div className="mods">
            {d.mods.map((m) => (
              <button
                className="mod"
                key={m.workshopId}
                title={t("Im Steam Workshop öffnen")}
                onClick={() => api.openWorkshop(m.workshopId).catch((e) => p.say(errText(e), true))}
              >
                <i className={`dot ${m.installed ? "" : m.subscribed ? "wait" : "off"}`} />
                <ModThumb src={m.preview} name={m.title ?? m.name} />
                <b>{m.title ?? m.name}</b>
                <span>{m.installed ? t("installiert") : m.needsUpdate ? t("Update") : bytes(m.size)}</span>
              </button>
            ))}
          </div>
        ) : err ? null : (
          <div className="muted">{t("Frage den Server …")}</div>
        )}

        {!listed ? (
          <p className="muted" style={{ marginTop: 22 }}>
            {tNodes("Dein Server? Trag ihn kostenlos auf {site} ein, dann erscheint hier dein Banner.", {
              site: (
                <button className="link" onClick={() => openUrl(`${SITE}/${lang}/server-list/new`)}>
                  dzserverlist.com
                </button>
              ),
            })}
          </p>
        ) : null}
      </div>
    </aside>
  );
}

/** DayZ meldet die Version als "130" für 1.30. */
function gameVersion(v: string): string {
  return /^\d{3}$/.test(v) ? `${v[0]}.${v.slice(1)}` : v;
}

/** Schritte im Startfenster; Texte erst beim Rendern übersetzt */
const steps = (): { stage: Progress["stage"]; label: string }[] => [
  { stage: "rules", label: t("Server prüfen") },
  { stage: "download", label: t("Mods laden") },
  { stage: "launch", label: t("DayZ starten") },
];

function LaunchOverlay({
  p,
  g,
  s,
  listed,
  onHide,
}: {
  p: Progress;
  /** gesetzt, sobald DayZ selbst startet */
  g: Game | null;
  s: Server | null;
  listed?: Listed;
  onHide: () => void;
}) {
  // Geschwindigkeit geglättet aus den letzten Meldungen
  const last = useRef<{ t: number; b: number } | null>(null);
  const [speed, setSpeed] = useState(0);
  useEffect(() => {
    if (p.stage !== "download") {
      last.current = null;
      return;
    }
    const now = performance.now();
    const prev = last.current;
    if (prev && now - prev.t > 400 && p.bytes >= prev.b) {
      const v = ((p.bytes - prev.b) / (now - prev.t)) * 1000;
      setSpeed((old) => (old ? old * 0.6 + v * 0.4 : v));
      last.current = { t: now, b: p.bytes };
    } else if (!prev) last.current = { t: now, b: p.bytes };
  }, [p.stage, p.bytes]);

  const STEPS = steps();
  const idx = STEPS.findIndex((x) => x.stage === p.stage);
  const pct =
    p.stage === "download" && p.total ? (p.bytesTotal ? p.bytes / p.bytesTotal : p.done / p.total) : g ? g.pct / 100 : 0;
  const known = p.stage === "download" || g !== null;
  const left = speed > 0 && p.bytesTotal > p.bytes ? Math.round((p.bytesTotal - p.bytes) / speed) : null;
  const eta =
    left === null
      ? null
      : left >= 60
        ? t("{time} min", { time: `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}` })
        : t("{n} s", { n: left });
  const hero = listed?.banner ?? (s ? MAP_IMAGES[s.map] : undefined);
  const title =
    p.stage === "rules" ? t("Server wird gefragt") : p.stage === "download" ? t("Mods werden geladen") : t("DayZ wird gerade gestartet");

  return (
    <div className="overlay">
      <div className="launch launch2">
        <div className={`launch-hero ${listed?.banner ? "banner" : ""}`}>
          {hero ? <img src={hero} alt="" /> : null}
          <div className="launch-srv">
            {listed?.logo ? <img className="launch-logo" src={listed.logo} alt="" /> : null}
            <div>
              <small>{t("Verbinde mit")}</small>
              <b>{s ? shownName(s.name, listed) : t("Server")}</b>
            </div>
          </div>
        </div>
        <div className="launch-body">
          <ol className="steps">
            {STEPS.map((x, i) => (
              <li key={x.stage} className={i < idx ? "done" : i === idx ? "now" : ""}>
                <i>{i < idx ? "✓" : i + 1}</i>
                {x.label}
              </li>
            ))}
          </ol>

          <div className="launch-main">
            <div>
              <h2 className="h1">{title}</h2>
              <p>
                {p.stage === "rules"
                  ? t("Welche Mods braucht der Server?")
                  : p.stage === "download"
                    ? p.current
                      ? t("Lädt {name}", { name: p.current })
                      : t("Steam bereitet den Download vor …")
                    : g
                      ? startText(g, !!s && s.maxPlayers > 0 && s.players >= s.maxPlayers)
                      : t("Mods werden eingebunden, gleich geht's los.")}
              </p>
            </div>
            {known ? <div className="launch-pct">{Math.floor(pct * 100)}%</div> : null}
          </div>

          <div className={`pbar big ${known ? "" : "ind"}`}>
            <i style={{ width: `${Math.max(2, Math.round(pct * 100))}%` }} />
          </div>

          {p.stage === "download" ? (
            <div className="launch-stats">
              <div>
                <b>
                  {p.done}/{p.total}
                </b>
                <span>{t("Mods fertig")}</span>
              </div>
              <div>
                <b>{p.bytesTotal ? `${bytes(p.bytes)}` : "…"}</b>
                <span>{t("von {total}", { total: p.bytesTotal ? bytes(p.bytesTotal) : "?" })}</span>
              </div>
              <div>
                <b>
                  {speed > 0
                    ? speed >= 1e6
                      ? t("{n} MB/s", { n: (speed / 1e6).toLocaleString(locale(), { maximumFractionDigits: 1 }) })
                      : t("{n} KB/s", { n: Math.round(speed / 1e3) })
                    : "…"}
                </b>
                <span>{t("Tempo")}</span>
              </div>
              <div>
                <b>{eta ?? "…"}</b>
                <span>{t("Restzeit")}</span>
              </div>
            </div>
          ) : null}

          <div className="launch-foot">
            <span>
              {g
                ? t("Das dauert je nach Mods ein bis zwei Minuten. DayZ öffnet sich von selbst.")
                : t("Steam lädt die Mods. Der Launcher bindet sie danach automatisch ein.")}
            </span>
            <button className="btn btn-sm btn-ghost" onClick={() => (g ? onHide() : api.cancelPlay())}>
              {g ? t("Ausblenden") : t("Abbrechen")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
