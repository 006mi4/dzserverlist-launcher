import { useEffect, useState } from "react";
import { shownName, type Game, type Listed, type Server } from "./api";
import { MAP_IMAGES } from "./parts";
import { t } from "./i18n";

export const isStarting = (g: Game | null): boolean => g?.phase === "starting" || g?.phase === "joining";

/** Was DayZ beim Starten gerade tut */
export function startText(g: Game, full: boolean): string {
  if (g.phase !== "joining") return t("DayZ lädt das Spiel und die Mods.");
  return full
    ? t("Der Server ist voll. DayZ stellt dich in die Warteschlange.")
    : t("DayZ verbindet sich mit dem Server und lädt die Karte.");
}

function duration(since: number, now: number): string {
  const min = Math.max(0, Math.floor((now / 1000 - since) / 60));
  return min < 60 ? t("seit {n} min", { n: min }) : t("seit {h} h {m} min", { h: Math.floor(min / 60), m: min % 60 });
}

/** Leiste oben, solange DayZ startet oder läuft. */
export function GameBar(p: { g: Game; server?: Server; listed?: Listed; onOpen: (key: string) => void }) {
  const { g, server, listed } = p;
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!g.since) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 15000);
    return () => window.clearInterval(id);
  }, [g.since]);

  if (g.phase === "idle") return null;
  const starting = isStarting(g);
  const name = g.server ? shownName(server?.name ?? g.server.name ?? g.server.key, listed) : null;
  const map = server?.map ?? g.server?.map;
  const img = listed?.banner ?? (map ? MAP_IMAGES[map] : undefined);
  const head = starting
    ? t("DayZ wird gerade gestartet")
    : g.phase === "playing"
      ? name
        ? t("Du spielst gerade auf")
        : t("Du spielst gerade DayZ")
      : t("DayZ läuft");
  const sub = starting
    ? startText(g, !!server && server.maxPlayers > 0 && server.players >= server.maxPlayers)
    : g.phase === "menu"
      ? t("Du bist im Hauptmenü.")
      : [map, g.since ? duration(g.since, now) : null].filter(Boolean).join(" · ");

  return (
    <div className={`game ${g.phase}`} role="status">
      {img ? <img className={listed?.banner ? "game-banner" : "game-map"} src={img} alt="" /> : null}
      <div className="game-txt">
        <small>
          <i className="game-dot" />
          {head}
        </small>
        {name ? <b>{name}</b> : null}
        {sub ? <span>{sub}</span> : null}
      </div>
      {starting ? (
        <>
          <div className="pbar game-pbar">
            <i style={{ width: `${Math.max(2, g.pct)}%` }} />
          </div>
          <div className="game-pct">{g.pct}%</div>
        </>
      ) : g.server ? (
        <button className="btn btn-sm btn-ghost" onClick={() => p.onOpen(g.server!.key)}>
          {t("Server ansehen")}
        </button>
      ) : null}
    </div>
  );
}
