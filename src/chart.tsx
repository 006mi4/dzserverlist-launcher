import { useEffect, useMemo, useRef, useState } from "react";
import { api, fmt, type HistoryRange, type PlayerHistory } from "./api";
import { errText, locale, t } from "./i18n";

const W = 412;
const H = 120;
const PAD = 18; // Platz für die Zeitachse

/** Spielerzahlen eines eingetragenen Servers, aufgezeichnet von dzserverlist.com */
export function PlayerChart({ id }: { id: string }) {
  const [range, setRange] = useState<HistoryRange>("7d");
  const [d, setD] = useState<PlayerHistory | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [at, setAt] = useState<number | null>(null);
  const box = useRef<SVGSVGElement>(null);

  useEffect(() => {
    let off = false;
    setErr(null);
    setAt(null);
    api
      .playerHistory(id, range)
      .then((x) => !off && setD(x))
      .catch((e) => !off && (setD(null), setErr(errText(e))));
    return () => {
      off = true;
    };
  }, [id, range]);

  const g = useMemo(() => {
    if (!d || d.points.length === 0) return null;
    const top = Math.max(5, ...d.points.map((x) => x[1])) * 1.1;
    const span = Math.max(1, d.to - d.from);
    const x = (sec: number) => ((sec - d.from) / span) * W;
    const y = (v: number) => H - PAD - (v / top) * (H - PAD - 6);
    // Nicht gemessene Zeiten bleiben eine Lücke
    const runs: [number, number, number][][] = [];
    let prev = -Infinity;
    for (const pt of d.points) {
      if (pt[0] - prev > d.step * 1.5) runs.push([]);
      runs[runs.length - 1].push(pt);
      prev = pt[0];
    }
    const paths = runs.map((r) => {
      const line = r.map((pt, i) => `${i ? "L" : "M"}${x(pt[0]).toFixed(1)},${y(pt[1]).toFixed(1)}`).join("");
      const x0 = x(r[0][0]).toFixed(1);
      const x1 = x(r[r.length - 1][0]).toFixed(1);
      return { line, area: `${line}L${x1},${H - PAD}L${x0},${H - PAD}Z`, dot: r.length === 1 ? r[0] : null };
    });
    return { x, y, paths };
  }, [d]);

  const long = d ? d.to - d.from > 2 * 86400 : true;
  const axis = new Intl.DateTimeFormat(locale(), long ? { day: "numeric", month: "short" } : { hour: "2-digit", minute: "2-digit" });
  const full = new Intl.DateTimeFormat(
    locale(),
    d && d.step >= 86400 ? { dateStyle: "medium" } : { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" },
  );
  const hit = d && at !== null ? d.points[at] : undefined;

  const move = (e: React.PointerEvent) => {
    const r = box.current?.getBoundingClientRect();
    if (!r || !d || !d.points.length) return;
    const sec = d.from + ((e.clientX - r.left) / r.width) * (d.to - d.from);
    let best = 0;
    d.points.forEach((pt, i) => {
      if (Math.abs(pt[0] - sec) < Math.abs(d.points[best][0] - sec)) best = i;
    });
    setAt(best);
  };

  const ranges: [HistoryRange, string][] = [
    ["24h", t("24 Std.")],
    ["7d", t("7 Tage")],
    ["30d", t("30 Tage")],
    ["all", t("Alles")],
  ];

  return (
    <div className="pchart">
      <div className="pchart-h">
        <b>{t("Spielerverlauf")}</b>
        <div className="pchart-r">
          {ranges.map(([k, l]) => (
            <button key={k} aria-pressed={range === k} onClick={() => setRange(k)}>
              {l}
            </button>
          ))}
        </div>
      </div>
      {d && g ? (
        <>
          <div className="pchart-n">
            {hit ? (
              <>
                <span>{full.format(hit[0] * 1000)}</span>
                <span>
                  {t("Ø {avg}, höchstens {peak} Spieler", { avg: fmt(Math.round(hit[1])), peak: fmt(hit[2]) })}
                </span>
              </>
            ) : (
              <>
                <span>{t("Ø {n} Spieler", { n: fmt(Math.round(d.avg ?? 0)) })}</span>
                <span>{t("Höchstwert {n}", { n: fmt(d.peak ?? 0) })}</span>
              </>
            )}
          </div>
          <svg
            ref={box}
            viewBox={`0 0 ${W} ${H}`}
            role="img"
            aria-label={`${t("Spielerverlauf")}: ${t("Ø {n} Spieler", { n: fmt(Math.round(d.avg ?? 0)) })}, ${t("Höchstwert {n}", { n: fmt(d.peak ?? 0) })}`}
            tabIndex={0}
            onKeyDown={(e) => {
              const by = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
              if (!by) return;
              e.preventDefault();
              const n = d.points.length;
              setAt((i) => Math.min(n - 1, Math.max(0, (i ?? n) + by)));
            }}
            onBlur={() => setAt(null)}
            onPointerMove={move}
            onPointerLeave={() => setAt(null)}
          >
            <line x1={0} x2={W} y1={H - PAD} y2={H - PAD} className="ax" />
            {g.paths.map((r, i) => (
              <g key={i}>
                <path d={r.area} className="ar" />
                <path d={r.line} className="ln" />
                {r.dot ? <circle cx={g.x(r.dot[0])} cy={g.y(r.dot[1])} r={2.5} className="pt" /> : null}
              </g>
            ))}
            {hit ? (
              <>
                <line x1={g.x(hit[0])} x2={g.x(hit[0])} y1={0} y2={H - PAD} className="cr" />
                <circle cx={g.x(hit[0])} cy={g.y(hit[1])} r={4} className="pt" />
              </>
            ) : null}
            <text x={0} y={H - 4}>
              {axis.format(d.from * 1000)}
            </text>
            <text x={W} y={H - 4} textAnchor="end">
              {axis.format(d.to * 1000)}
            </text>
          </svg>
        </>
      ) : (
        <div className="pchart-e">{err ?? (d ? t("Noch keine Daten in diesem Zeitraum.") : t("Lade den Verlauf …"))}</div>
      )}
    </div>
  );
}
