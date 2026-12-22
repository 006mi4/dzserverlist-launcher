import { createContext, useContext, useEffect, useState } from "react";
import { api, fmt, onPlaytime, type Playtime } from "./api";
import { lang, locale, t } from "./i18n";

const EMPTY: Playtime = { known: false, servers: [], total: 0, unknown: 0, open: false, asOf: 0 };

export const PlaytimeCtx = createContext<Playtime>(EMPTY);

export function usePlaytime(): Playtime {
  const [p, setP] = useState<Playtime>(EMPTY);
  useEffect(() => {
    const sub = onPlaytime(setP);
    // Eine Meldung, die inzwischen kam, ist neuer als diese Antwort
    sub.then(() => api.playtime()).then((x) => setP((cur) => (cur === EMPTY ? x : cur))).catch(() => {});
    return () => {
      sub.then((un) => un());
    };
  }, []);
  return p;
}

/* Feste Längen, damit die Teile zusammen genau die Sekunden ergeben */
const UNITS = [
  ["year", 365 * 86400],
  ["month", 30 * 86400],
  ["week", 7 * 86400],
  ["day", 86400],
  ["hour", 3600],
  ["minute", 60],
  ["second", 1],
] as const;
type Unit = (typeof UNITS)[number][0];

/** Zerlegt Sekunden in Jahre bis Sekunden, ab der größten Einheit, die vorkommt. */
export function split(secs: number, min: Unit = "second"): [Unit, number][] {
  let rest = Math.max(0, Math.floor(secs));
  const all = UNITS.map(([u, n]): [Unit, number] => {
    const v = Math.floor(rest / n);
    rest -= v * n;
    return [u, v];
  });
  const first = all.findIndex(([, v]) => v > 0);
  const least = all.findIndex(([u]) => u === min);
  return all.slice(first < 0 ? least : Math.min(first, least));
}

const unitFmt = new Map<string, Intl.NumberFormat>();
function format(unit: Unit, display: "short" | "long"): Intl.NumberFormat {
  const id = unit + display;
  let f = unitFmt.get(id);
  if (!f) unitFmt.set(id, (f = new Intl.NumberFormat(locale(), { style: "unit", unit, unitDisplay: display })));
  return f;
}

/** Kurzform mit den zwei größten Einheiten, z. B. "3 Std. 12 Min." */
export function shortTime(secs: number): string {
  const parts = split(secs);
  const shown = parts.filter(([, v]) => v > 0).slice(0, 2);
  return (shown.length ? shown : parts.slice(-1)).map(([u, v]) => format(u, "short").format(v)).join(" ");
}

/** Nur das Wort zur Zahl: "Stunden", "Stunde" */
function unitName(unit: Unit, v: number): string {
  return format(unit, "long")
    .formatToParts(v)
    .filter((p) => p.type === "unit")
    .map((p) => p.value)
    .join("");
}

/** Sekunden, die seit dem Stand der Zusammenfassung dazugekommen sind */
export function useLive(p: Playtime, active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active, p]);
  // Der Rust-Teil meldet sich beim Spielen alle 15 s; mehr als eine Minute
  // ohne Meldung hieße, dass er steht, dann nicht weiterzählen.
  return active ? Math.min(60, Math.max(0, Math.floor(now / 1000 - p.asOf))) : 0;
}

const rel = new Intl.RelativeTimeFormat(locale(), { numeric: "auto" });
export function ago(at: number, now = Date.now()): string {
  const s = Math.max(0, now / 1000 - at);
  if (s < 60) return t("gerade eben");
  if (s < 3600) return rel.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return rel.format(-Math.floor(s / 3600), "hour");
  if (s < 30 * 86400) return rel.format(-Math.floor(s / 86400), "day");
  if (s < 365 * 86400) return rel.format(-Math.floor(s / (30 * 86400)), "month");
  return rel.format(-Math.floor(s / (365 * 86400)), "year");
}

const dateFmt = new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short" });
export const dateTime = (at: number) => dateFmt.format(at * 1000);

/** Spielzeit in Kacheln, größte Einheit zuerst, Sekunden ticken beim Spielen */
export function TimeTiles({ secs }: { secs: number }) {
  return (
    <div className="ptiles" lang={lang}>
      {split(secs, "hour").map(([u, v]) => (
        <div key={u}>
          <b>{fmt(v)}</b>
          <span>{unitName(u, v)}</span>
        </div>
      ))}
    </div>
  );
}

/** Detailspalte: eigene Spielzeit auf diesem Server */
export function PlaytimeCard({ k }: { k: string }) {
  const p = useContext(PlaytimeCtx);
  const s = p.servers.find((x) => x.key === k);
  const live = useLive(p, !!s?.open);
  if (!s) return null;
  return (
    <div className={`ptime ${s.open ? "on" : ""}`}>
      <div className="ptime-h">
        <b>{t("Deine Spielzeit hier")}</b>
        <span>{s.open ? t("läuft gerade") : t("zuletzt {when}", { when: ago(s.last) })}</span>
      </div>
      <TimeTiles secs={s.secs + live} />
      <div className="ptime-f">
        <span>{s.sessions === 1 ? t("{n} Besuch", { n: 1 }) : t("{n} Besuche", { n: fmt(s.sessions) })}</span>
        <span>{t("Längster: {time}", { time: shortTime(s.longest) })}</span>
      </div>
    </div>
  );
}
