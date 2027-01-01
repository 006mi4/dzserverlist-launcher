import { useEffect, useRef, useState } from "react";
import { fmt, shownName, type Game, type Listed, type Server } from "./api";
import { FriendStack } from "./friends";
import { isStarting } from "./game";
import { t } from "./i18n";
import { perspective, Ping, Players, Thumb, useDubious } from "./parts";
import { useVersionGap } from "./join";

const ROW_H = 70;
const ROW_GAP = 6;
const STEP = ROW_H + ROW_GAP;

/** Rendert nur die sichtbaren Zeilen (die Liste hat oft über 10 000). */
export function VirtualRows<T extends { key: string }>(p: {
  rows: T[];
  head?: React.ReactNode;
  resetKey?: string;
  render: (r: T) => React.ReactNode;
  empty: React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const headRef = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [h, setH] = useState(800);
  const [headH, setHeadH] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      setH(el.clientHeight);
      setHeadH(headRef.current?.offsetHeight ?? 0);
    });
    ro.observe(el);
    if (headRef.current) ro.observe(headRef.current);
    return () => ro.disconnect();
  }, [p.rows.length === 0, !!p.head]);
  // Neue Suche oder neue Filter: wieder oben anfangen
  useEffect(() => {
    if (ref.current) ref.current.scrollTop = 0;
    setTop(0);
  }, [p.resetKey]);
  const head = p.head ? <div ref={headRef}>{p.head}</div> : null;
  if (p.rows.length === 0) {
    return (
      <div className="list" ref={ref}>
        {head}
        {p.empty}
      </div>
    );
  }
  const y = Math.max(0, top - headH);
  const first = Math.max(0, Math.floor(y / STEP) - 4);
  const last = Math.min(p.rows.length, Math.ceil((y + h) / STEP) + 4);
  return (
    <div className="list" ref={ref} onScroll={(e) => setTop(e.currentTarget.scrollTop)}>
      {head}
      <div style={{ position: "relative", height: p.rows.length * STEP }}>
        {p.rows.slice(first, last).map((r, i) => (
          <div key={r.key} style={{ position: "absolute", left: 0, right: 0, top: (first + i) * STEP }}>
            {p.render(r)}
          </div>
        ))}
      </div>
    </div>
  );
}

export function ServerRow(p: {
  ad?: boolean;
  s: Server;
  listed?: Listed;
  fav: boolean;
  selected: boolean;
  onSelect: () => void;
  onFav: () => void;
  onPlay: () => void;
  /** Spielstatus, wenn DayZ gerade auf diesem Server startet oder läuft */
  here: Game | null;
  busy: boolean;
  /** Zusätzliche Spalte vor den Spielerzahlen (Verlauf) */
  extra?: React.ReactNode;
  /** Antwortet nicht: "off", oder wird noch gefragt: "wait" */
  down?: "off" | "wait";
  onMenu?: (e: React.MouseEvent) => void;
}) {
  const { s, listed } = p;
  const full = s.players >= s.maxPlayers && s.maxPlayers > 0;
  const dubious = useDubious(s);
  const gap = useVersionGap(s);
  return (
    <div
      className={`row ${listed ? "listed" : ""} ${p.ad ? "row-ad" : ""} ${p.extra ? "row-extra" : ""} ${p.down ? "row-down" : ""}`}
      aria-selected={p.selected}
      onClick={p.onSelect}
      onContextMenu={p.onMenu}
    >
      <button
        className={`star ${p.fav ? "on" : ""}`}
        title={p.fav ? t("Aus Favoriten entfernen") : t("Zu Favoriten")}
        onClick={(e) => {
          e.stopPropagation();
          p.onFav();
        }}
      >
        ★
      </button>
      <Thumb s={s} listed={listed} />
      <div className="r-name">
        <b>
          {listed?.logo ? <img className="r-logo" src={listed.logo} alt="" loading="lazy" /> : null}
          <span className="r-title">{shownName(s.name, listed)}</span>
          {listed?.verified ? <Verified /> : null}
        </b>
        <div className="meta">
          {p.ad ? <span className="badge-ad">{t("Gesponsert")}</span> : null}
          <FriendStack k={s.key} />
          {dubious && !p.down ? (
            <span className="tag-dubious" title={dubiousText()}>
              {t("Spielerzahl unglaubwürdig")}
            </span>
          ) : null}
          {listed ? (
            <span className="tag-listed">
              ★ {listed.votes30 === 1 ? t("{n} Vote", { n: fmt(1) }) : t("{n} Votes", { n: fmt(listed.votes30) })}
            </span>
          ) : null}
          <span className="on">{s.map}</span>
          {s.exp ? <span className="tag-exp">Experimental</span> : null}
          {gap && !p.down ? <span className="lock">{t("Version {version}", { version: gap.server })}</span> : null}
          {p.down ? null : <span>{perspective(s)}</span>}
          {s.kw.gameTime ? <span>{t("{time} Uhr", { time: s.kw.gameTime })}</span> : null}
          {s.password ? <span className="lock">{t("Passwort")}</span> : null}
          {s.kw.privateHive === false ? <span>Public Hive</span> : null}
        </div>
      </div>
      {p.extra}
      {p.down ? (
        <div className="r-down">{p.down === "wait" ? t("Frage den Server …") : t("Server antwortet nicht")}</div>
      ) : (
        <>
          <Players s={s} />
          <Ping ms={s.ping} query={s.queryPing} />
        </>
      )}
      <button
        className={`btn btn-sm r-play ${full || p.here ? "btn-ghost" : "btn-red"}`}
        title={full && !p.here ? t("Warteschlange") : t("Spielen")}
        disabled={p.busy || p.here !== null || p.down !== undefined}
        onClick={(e) => {
          e.stopPropagation();
          p.onPlay();
        }}
      >
        <span>{p.here ? (isStarting(p.here) ? t("Startet …") : t("Du spielst")) : full ? t("Warteschlange") : t("Spielen")}</span>
        <i aria-hidden>▶</i>
      </button>
    </div>
  );
}

export const dubiousText = () =>
  t("Dieser Server meldet Spieler, die es sehr wahrscheinlich nicht gibt. Er zählt nicht zur Gesamtzahl und steht bei „Meiste Spieler“ hinter den anderen.");

export function Verified() {
  return (
    <span className="verified" title={t("Verifiziert: Inhaber bestätigt")}>
      ✓
    </span>
  );
}
