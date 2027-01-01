import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { locale, t } from "./i18n";

export type Keywords = {
  gameTime: string | null;
  queue: number | null;
  battleye: boolean;
  firstPerson: boolean;
  timeAccel: number | null;
  nightAccel: number | null;
  shard: string | null;
  privateHive: boolean | null;
  /** kein offizieller Server */
  external: boolean;
  /** lädt Mods */
  modded: boolean;
};

export type Server = {
  key: string;
  ip: string;
  queryPort: number;
  gamePort: number;
  name: string;
  map: string;
  rawMap: string;
  players: number;
  maxPlayers: number;
  /** Bots laut Server, in players enthalten; null = noch unbekannt (alter Zwischenspeicher) */
  bots: number | null;
  ping: number;
  /** Antwortzeit der Abfrage, wenn ein Zwischenspeicher sie beantwortet hat und `ping` der Weg bis zur IP ist */
  queryPing: number | null;
  password: boolean;
  /** 130164484 für 1.30.164484, 0 = unbekannt */
  version: number;
  /** Server für DayZ Experimental */
  exp: boolean;
  kw: Keywords;
};

export type SteamStatus = {
  ready: boolean;
  error: string | null;
  persona: string | null;
  dayzDir: string | null;
};

export type Status = {
  steam: SteamStatus;
  dayzDir: string | null;
  version: string;
  /** Installierte DayZ-Version, z. B. "1.30.164484" */
  gameVersion: string | null;
  /** DayZ Experimental installiert? */
  exp: boolean;
  expVersion: string | null;
};

export type ModInfo = {
  workshopId: string;
  name: string;
  title: string | null;
  /** Vorschaubild aus dem Workshop, 128 px */
  preview: string | null;
  size: number | null;
  installed: boolean;
  subscribed: boolean;
  needsUpdate: boolean;
};

export type Details = {
  mods: ModInfo[];
  rules: [string, string][];
  missingBytes: number;
};

export type Listed = {
  id: string;
  name: string;
  ip: string | null;
  gamePort: number | null;
  queryPort: number | null;
  votes30: number;
  banner: string | null;
  tags: string[];
  description: string;
  discord: string | null;
  website: string | null;
  rewards: boolean;
  claimed: boolean;
  verified: boolean;
  longName: string | null;
  logo: string | null;
  sponsored: boolean;
  sponsorRank: number | null;
};

/** Anzeigename: mit Supporter-Abo der lange Name von DZServerList. */
export function shownName(name: string, listed?: Listed): string {
  return listed?.longName || name;
}

export type LaunchOptions = {
  noSplash: boolean;
  noPause: boolean;
  window: boolean;
  noBenchmark: boolean;
  scriptDebug: boolean;
  skipBattleye: boolean;
  runAsAdmin: boolean;
};
export type Settings = {
  profileName: string;
  dayzDir: string;
  extraParams: string;
  launch: LaunchOptions;
  customParams: string[];
  /** Schließen beendet den Launcher ganz statt in den Hintergrund zu gehen */
  closeQuits: boolean;
};
export type Friend = {
  steamId: string;
  name: string;
  nick: string | null;
  /** online, away, busy, snooze, trade, play, offline */
  state: string;
  appId: number | null;
  inDayz: boolean;
  /** "ip:queryPort" wie Server.key, wenn Steam den Query-Port kennt */
  server: string | null;
  serverIp: string | null;
  gamePort: number | null;
};

/** Freund über das dzserverlist.com-Konto */
export type SlFriend = {
  userId: string;
  name: string;
  image: string | null;
  state: "playing" | "launcher" | "offline";
  serverKey: string | null;
  serverName: string | null;
  serverMap: string | null;
};
export type SlRequest = { userId: string; name: string; image: string | null; at: string };
export type SlSync = {
  linked: boolean;
  me?: { name: string; image: string | null; friendCode: string; hidden: boolean };
  friends?: SlFriend[];
  incoming?: SlRequest[];
  outgoing?: SlRequest[];
};

export type HistoryEntry = { key: string; name: string; map: string; at: number };
/** Voller Server, auf dessen freien Platz der Spieler wartet */
export type Watch = { key: string; name: string; at: number };
export type Data = {
  settings: Settings;
  favorites: string[];
  history: HistoryEntry[];
  hidden: string[];
  /** Server mit gemerktem Passwort; das Passwort selbst bleibt im Rust-Teil */
  passwords: string[];
  watch: Watch[];
};
export type SlotFree = { key: string; name: string; players: number; maxPlayers: number };
/** Mods einmal, je Server nur deren Nummern in `mods` (mods.rs) */
export type ModIndex = { mods: { id: string; name: string }[]; servers: Record<string, number[]> };
export type RepairProgress = { id: string; bytes: number; total: number };

/** Spielzeit auf einem Server (playtime.rs), Sekunden */
export type ServerTime = {
  key: string;
  name: string | null;
  map: string | null;
  secs: number;
  sessions: number;
  longest: number;
  /** Unix-Sekunden */
  last: number;
  open: boolean;
};
export type Playtime = {
  /** Ist ein Steam-Konto bekannt? */
  known: boolean;
  servers: ServerTime[];
  total: number;
  unknown: number;
  open: boolean;
  asOf: number;
};

export type HistoryRange = "24h" | "7d" | "30d" | "all";
/** Spielerverlauf eines eingetragenen Servers von dzserverlist.com */
export type PlayerHistory = {
  from: number;
  to: number;
  /** Abstand der Punkte in Sekunden */
  step: number;
  avg: number | null;
  peak: number | null;
  /** [Unix-Sekunden, Durchschnitt, Höchstwert]; fehlende Punkte wurden nicht gemessen */
  points: [number, number, number][];
};

export type Progress = {
  stage: "idle" | "rules" | "download" | "launch";
  done: number;
  total: number;
  bytes: number;
  bytesTotal: number;
  current: string | null;
};

/** Was DayZ gerade macht (game.rs) */
export type Game = {
  phase: "idle" | "starting" | "joining" | "playing" | "menu" | "running";
  /** 0 bis 99 beim Starten */
  pct: number;
  server: { key: string; name?: string; map?: string } | null;
  /** Unix-Sekunden, seit wann auf dem Server */
  since: number | null;
  ended: "noStart" | "early" | null;
};

export type InstalledMod = {
  workshopId: string;
  title: string | null;
  preview: string | null;
  size: number;
  installed: boolean;
  needsUpdate: boolean;
  /** Dateien fehlen oder sind abgeschnitten */
  damaged: boolean;
  folder: string | null;
};

export const api = {
  status: () => invoke<Status>("status"),
  /** true, wenn die direkte Abfrage aller bekannten Server gestartet wurde */
  refresh: () => invoke<boolean>("refresh_servers"),
  cached: () => invoke<{ servers: Server[]; probing: boolean }>("cached_servers"),
  ping: (key: string) => invoke<Server | null>("ping_server", { key }),
  /** Einträge auf der Spielerliste je Server; wer nicht antwortet, fehlt */
  playerLists: (keys: string[]) => invoke<Record<string, number>>("player_lists", { keys }),
  details: (key: string) => invoke<Details>("server_details", { key }),
  /** Ohne Passwort nimmt der Rust-Teil das gemerkte, falls es eines gibt */
  play: (s: Server, password: string | null, remember: boolean) =>
    invoke<void>("play", {
      key: s.key,
      name: s.name,
      map: s.map,
      gamePort: s.gamePort,
      password,
      remember,
    }),
  forgetPassword: (key: string) => invoke<void>("forget_password", { key }),
  cancelPlay: () => invoke<void>("cancel_play"),
  gameState: () => invoke<Game>("game_state"),
  listed: () => invoke<Listed[]>("listed"),
  playerHistory: (id: string, range: HistoryRange) => invoke<PlayerHistory>("player_history", { id, range }),
  playtime: () => invoke<Playtime>("playtime_summary"),
  setTrayText: (text: { open: string; quit: string; slotTitle: string; slotHint: string }) => invoke<void>("set_tray_text", { text }),
  data: () => invoke<Data>("get_data"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  /** prüft den Ordner (auch Unterordner oder die exe) und trägt ihn ein */
  setDayzDir: (path: string) => invoke<string>("set_dayz_dir", { path }),
  detectDayzDir: () => invoke<string | null>("detect_dayz_dir"),
  toggleFavorite: (key: string) => invoke<boolean>("toggle_favorite", { key }),
  toggleHidden: (key: string) => invoke<boolean>("toggle_hidden", { key }),
  /** Bescheid sagen, sobald auf dem Server ein Platz frei ist, oder nicht mehr */
  watchSlot: (key: string, name: string, on: boolean) => invoke<void>("watch_slot", { key, name, on }),
  /** Server aus einem Beitritts-Link, höchstens einmal */
  takeJoin: () => invoke<string | null>("take_join"),
  /** Modlisten der Server; wer nie geantwortet hat, fehlt */
  modIndex: (keys: string[]) => invoke<ModIndex>("mod_index", { keys }),
  repairMod: (id: string) => invoke<void>("repair_mod", { id }),
  /** Zurück kommen die Mods, die Steam wirklich abbestellt hat */
  removeMods: (ids: string[]) => invoke<string[]>("remove_mods", { ids }),
  steamVerify: () => invoke<void>("steam_verify"),
  installedMods: () => invoke<InstalledMod[]>("installed_mods"),
  friends: () => invoke<Friend[]>("friends"),
  /** 64 × 64 Avatare als data-URL, nur die, die Steam schon geladen hat */
  friendAvatars: (ids: string[]) => invoke<Record<string, string>>("friend_avatars", { ids }),
  openChat: (steamId: string) => invoke<void>("open_steam_chat", { steamId }),
  /** Workshop-Seite eines Mods im Steam-Client */
  openWorkshop: (id: string) => invoke<void>("open_workshop", { id }),
  accountStatus: () => invoke<boolean>("account_status"),
  /** öffnet die Bestätigungsseite im Browser; Ergebnis kommt per onLinked/onLinkFailed */
  accountLink: () => invoke<{ userCode: string; url: string }>("account_link"),
  accountCancelLink: () => invoke<void>("account_cancel_link"),
  accountSync: () => invoke<SlSync>("account_sync"),
  /** sent, accepted, already, self, unknown, limit */
  friendRequest: (code: string) => invoke<string>("account_friend_request", { code }),
  friendRespond: (userId: string, accept: boolean) => invoke<void>("account_friend_respond", { userId, accept }),
  friendRemove: (userId: string) => invoke<void>("account_friend_remove", { userId }),
  setHidden: (hidden: boolean) => invoke<void>("account_set_hidden", { hidden }),
  logout: () => invoke<void>("account_logout"),
  appVersion: () => invoke<string>("app_version"),
  /** null = aktuell */
  updateCheck: () => invoke<UpdateInfo | null>("update_check"),
  updateChannel: () => invoke<"store" | "direct">("update_channel"),
  /** lädt, prüft Signatur und Version, startet den Installer; der Launcher beendet sich */
  updateInstall: () => invoke<void>("update_install"),
};

export type UpdateInfo = { version: string; current: string; notes: string | null };

export function onUpdateProgress(cb: (done: number, total: number | null) => void): Promise<UnlistenFn> {
  return listen<{ done: number; total: number | null }>("update:progress", (e) => cb(e.payload.done, e.payload.total));
}

export function onLinked(cb: (account: string | null) => void): Promise<UnlistenFn> {
  return listen<string | null>("account:linked", (e) => cb(e.payload));
}
export function onLinkFailed(cb: (reason: string) => void): Promise<UnlistenFn> {
  return listen<string>("account:link-failed", (e) => cb(e.payload));
}

export function onBatch(cb: (s: Server[]) => void): Promise<UnlistenFn> {
  return listen<Server[]>("servers:batch", (e) => cb(e.payload));
}
export function onDone(cb: (n: number) => void): Promise<UnlistenFn> {
  return listen<number>("servers:done", (e) => cb(e.payload));
}
export function onProbed(cb: (p: { answered: number; dead: string[] }) => void): Promise<UnlistenFn> {
  return listen<{ answered: number; dead: string[] }>("servers:probed", (e) => cb(e.payload));
}
export function onProgress(cb: (p: Progress) => void): Promise<UnlistenFn> {
  return listen<Progress>("play:progress", (e) => cb(e.payload));
}

export function onGame(cb: (g: Game) => void): Promise<UnlistenFn> {
  return listen<Game>("game:state", (e) => cb(e.payload));
}

export function onPlaytime(cb: (p: Playtime) => void): Promise<UnlistenFn> {
  return listen<Playtime>("playtime:changed", (e) => cb(e.payload));
}

export function onJoin(cb: () => void): Promise<UnlistenFn> {
  return listen("join", () => cb());
}
export function onSlotFree(cb: (s: SlotFree) => void): Promise<UnlistenFn> {
  return listen<SlotFree>("slot:free", (e) => cb(e.payload));
}
export function onRepair(cb: (p: RepairProgress) => void): Promise<UnlistenFn> {
  return listen<RepairProgress>("mods:repair", (e) => cb(e.payload));
}

export const SITE = "https://dzserverlist.com";
/** Beitritts-Link zum Teilen: die Seite öffnet den Launcher mit diesem Server */
export const joinLink = (key: string) => `${SITE}/join/${key}`;

const nf = new Intl.NumberFormat(locale());
export const fmt = (n: number) => nf.format(n);

export function bytes(n: number | null | undefined): string {
  if (!n) return t("{n} MB", { n: 0 });
  if (n >= 1e9) return t("{n} GB", { n: (n / 1e9).toLocaleString(locale(), { maximumFractionDigits: 1 }) });
  return t("{n} MB", { n: Math.max(1, Math.round(n / 1e6)).toLocaleString(locale()) });
}

/** Steam-Namen sind oft voller Füllzeichen; für Initialen nur Buchstaben. */
export function initials(name: string): string {
  const words = name.replace(/[^\p{L}\p{N} ]/gu, " ").split(/\s+/).filter(Boolean);
  return (words[0]?.[0] ?? "?").toUpperCase() + (words[1]?.[0] ?? "").toUpperCase();
}
