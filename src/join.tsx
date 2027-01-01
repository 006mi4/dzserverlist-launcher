import { createContext, useContext, useEffect, useState } from "react";
import { api, bytes, fmt, shownName, type Details, type Listed, type Server, type SlotFree } from "./api";
import { errText, t } from "./i18n";
import { MAP_IMAGES, perspective, Ping } from "./parts";
import { versionGap, type VersionGap } from "./version";

/** Was hier installiert ist: DayZ und, falls vorhanden, DayZ Experimental */
export type Installed = { version: string | null; exp: boolean; expVersion: string | null };
export const InstalledCtx = createContext<Installed>({ version: null, exp: false, expVersion: null });

export function useVersionGap(s: Server): VersionGap | null {
  const own = useContext(InstalledCtx);
  return versionGap(s, s.exp ? own.expVersion : own.version);
}

/** Modliste des Servers mit dem Stand auf diesem PC */
export function useDetails(key: string | null): { d: Details | null; err: string | null } {
  const [d, setD] = useState<Details | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let off = false;
    setD(null);
    setErr(null);
    if (!key) return;
    api
      .details(key)
      .then((r) => !off && setD(r))
      .catch((e) => !off && setErr(errText(e)));
    return () => {
      off = true;
    };
  }, [key]);
  return { d, err };
}

export type PlayFn = (s: Server, password: string | null, remember?: boolean) => void;

/** Was zum Mitspielen gehört: Passwort, Hinweise, der große Knopf */
export type PlayProps = {
  onPlay: PlayFn;
  busy: boolean;
  playing: boolean;
  /** Passwort ist gemerkt */
  saved: boolean;
  onForget: () => void;
  /** Meldung bei freiem Platz ist bestellt */
  watched: boolean;
  onWatch: (on: boolean) => void;
};

export function PlayBox(p: PlayProps & { s: Server; d: Details | null; err: string | null }) {
  const { s, d, err } = p;
  const [pw, setPw] = useState("");
  const [remember, setRemember] = useState(true);
  const own = useContext(InstalledCtx);
  const gap = useVersionGap(s);
  const noExp = s.exp && !own.exp;
  const full = s.players >= s.maxPlayers && s.maxPlayers > 0;
  const missing = d ? d.mods.filter((m) => !m.installed).length : 0;
  const off = p.busy || p.playing || noExp || (s.password && !pw && !p.saved) || !!err;
  const go = () => p.onPlay(s, s.password && pw ? pw : null, remember);

  let cta = full ? t("Warteschlange") : t("Spielen");
  if (missing) cta = missing === 1 ? t("{n} Mod laden und spielen", { n: 1 }) : t("{n} Mods laden und spielen", { n: missing });

  return (
    <div className="play">
      {gap ? (
        <div className="warn">
          <b>{t("Der Server läuft mit DayZ {server}, du hast {own}.", { server: gap.server, own: gap.own })}</b>
          {gap.serverNewer
            ? t("Aktualisiere DayZ zuerst in Steam, sonst kommst du nicht auf den Server.")
            : t("Er hat das letzte Update noch nicht. Der Beitritt klappt wahrscheinlich erst danach.")}
        </div>
      ) : null}
      {s.password ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!off) go();
          }}
        >
          <input
            className="input"
            type="password"
            autoComplete="off"
            placeholder={p.saved ? t("Passwort ist gemerkt") : t("Server-Passwort")}
            value={pw}
            onChange={(e) => setPw(e.target.value)}
          />
          {p.saved && !pw ? (
            <button type="button" className="link" onClick={p.onForget}>
              {t("Passwort vergessen")}
            </button>
          ) : (
            <label className="remember">
              <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
              {t("Passwort auf diesem PC merken")}
            </label>
          )}
        </form>
      ) : null}
      <button className="btn btn-red btn-lg" disabled={off} onClick={go}>
        {p.playing ? t("Du spielst gerade hier") : cta}
      </button>
      <div className="play-note">
        {noExp
          ? t("Dieser Server läuft mit DayZ Experimental. Installiere es zuerst in Steam.")
          : d
            ? missing
              ? t("{size} Download über Steam, danach startet DayZ direkt auf dem Server.", { size: bytes(d.missingBytes) })
              : d.mods.length
                ? t("Alle Mods sind da. Ein Klick und du bist drin.")
                : t("Vanilla Server, keine Mods nötig.")
            : err
              ? null
              : t("Mods werden geprüft …")}
      </div>
      {err ? <div className="err">{err}</div> : null}
      {p.watched ? (
        <div className="watching">
          <i className="dot wait" />
          <span>{t("Du bekommst eine Meldung, sobald ein Platz frei ist.")}</span>
          <button className="link" onClick={() => p.onWatch(false)}>
            {t("Abbrechen")}
          </button>
        </div>
      ) : full && !p.playing && !err ? (
        <button className="btn btn-ghost" onClick={() => p.onWatch(true)}>
          {t("Melden, wenn ein Platz frei ist")}
        </button>
      ) : null}
    </div>
  );
}

/**
 * Fenster zu einem Beitritts-Link oder einer "Platz frei"-Meldung. Gestartet
 * wird erst auf Klick: Ein Link darf nicht von selbst Mods laden.
 */
export function JoinDialog(
  p: PlayProps & {
    k: string;
    s: Server | null;
    listed?: Listed;
    steamOk: boolean;
    /** fragt den Server direkt */
    ensure: (k: string) => Promise<void>;
    onDetails: () => void;
    onClose: () => void;
  },
) {
  const { s, listed } = p;
  const [state, setState] = useState<"ask" | "off">("ask");
  const [round, setRound] = useState(0);
  const known = s !== null;
  useEffect(() => {
    if (!p.steamOk || known) return;
    let off = false;
    setState("ask");
    p.ensure(p.k).finally(() => !off && setState("off"));
    return () => {
      off = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.k, p.steamOk, known, round]);
  const { d, err } = useDetails(known && p.steamOk ? p.k : null);
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && p.onClose();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [p.onClose]);

  const hero = listed?.banner ?? (s ? MAP_IMAGES[s.map] : undefined);
  return (
    <div className="overlay" onPointerDown={(e) => e.target === e.currentTarget && p.onClose()}>
      <div className="launch launch2 join" role="dialog" aria-modal="true" aria-label={t("Server beitreten")}>
        <div className={`launch-hero ${listed?.banner ? "banner" : ""}`}>
          {hero ? <img src={hero} alt="" /> : null}
          <div className="launch-srv">
            {listed?.logo ? <img className="launch-logo" src={listed.logo} alt="" /> : null}
            <div>
              <small>{t("Server beitreten")}</small>
              <b>{s ? shownName(s.name, listed) : p.k}</b>
            </div>
          </div>
        </div>
        <div className="launch-body">
          {s ? (
            <>
              <div className="join-facts">
                <div>
                  <b>
                    {fmt(s.players)}/{s.maxPlayers}
                  </b>
                  <span>{s.kw.queue ? t("+{n} in der Warteschlange", { n: s.kw.queue }) : t("Spieler")}</span>
                </div>
                <div>
                  <b>{s.map}</b>
                  <span>{perspective(s)}</span>
                </div>
                <div>
                  <b>{d ? fmt(d.mods.length) : "…"}</b>
                  <span>{t("Mods")}</span>
                </div>
                <div>
                  <Ping ms={s.ping} query={s.queryPing} />
                  <span>Ping</span>
                </div>
              </div>
              <PlayBox {...p} s={s} d={d} err={err} />
            </>
          ) : (
            <p className="join-wait">
              {!p.steamOk
                ? t("Warte auf Steam …")
                : state === "ask"
                  ? t("Frage den Server …")
                  : t("Der Server antwortet nicht. Vielleicht startet er gerade neu.")}
            </p>
          )}
          <div className="launch-foot">
            {s ? (
              <button className="btn btn-sm btn-ghost" onClick={p.onDetails}>
                {t("Server ansehen")}
              </button>
            ) : (
              <button className="btn btn-sm btn-ghost" disabled={!p.steamOk || state === "ask"} onClick={() => setRound((n) => n + 1)}>
                {t("Nochmal versuchen")}
              </button>
            )}
            <button className="btn btn-sm btn-ghost" onClick={p.onClose}>
              {t("Schließen")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

/** Leiste oben, sobald auf einem gemerkten Server ein Platz frei ist */
export function SlotBar(p: { slot: SlotFree; onJoin: () => void; onClose: () => void }) {
  return (
    <div className="game playing" role="status">
      <div className="game-txt">
        <small>
          <i className="game-dot" />
          {t("Platz frei")} · {t("{players}/{max} Spieler", { players: fmt(p.slot.players), max: p.slot.maxPlayers })}
        </small>
        <b>{p.slot.name}</b>
      </div>
      <button className="btn btn-sm btn-red" onClick={p.onJoin}>
        {t("Beitreten")}
      </button>
      <button className="btn btn-sm btn-ghost" onClick={p.onClose}>
        {t("Schließen")}
      </button>
    </div>
  );
}
