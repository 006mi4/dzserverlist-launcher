import { createContext, useContext, useState } from "react";
import type { Listed, Server } from "./api";
import { fmt, initials } from "./api";
import { t } from "./i18n";
import { NO_TRUST, type Trust } from "./plausible";

/** Bewertung der Spielerzahlen (plausible.ts) für Zeilen und Details */
export const TrustCtx = createContext<Trust>(NO_TRUST);

/** Meldet dieser Server Spieler, die es wohl nicht gibt? */
export const useDubious = (s: Server) => useContext(TrustCtx).bad.has(s.key) && s.players > 0;

export const MAP_IMAGES: Record<string, string> = {
  Chernarus: "/maps/map_chernarus.jpg",
  Livonia: "/maps/map_livonia.jpg",
  Namalsk: "/maps/map_namalsk.jpg",
  Sakhal: "/maps/map_sakhal.jpg",
};

export function Segments({ players, max }: { players: number; max: number }) {
  const ratio = max > 0 ? players / max : 0;
  const filled = players > 0 ? Math.max(1, Math.round(ratio * 10)) : 0;
  const tone = ratio >= 1 ? "r" : ratio >= 0.75 ? "y" : "g";
  return (
    <div className={`segs ${tone}`} aria-hidden>
      {Array.from({ length: 10 }, (_, i) => (
        <i key={i} className={i < filled ? "f" : ""} />
      ))}
    </div>
  );
}

export function Players({ s }: { s: Server }) {
  const dubious = useDubious(s);
  return (
    <div className={`pl ${dubious ? "dubious" : ""}`}>
      <div className="num">
        {fmt(s.players)}
        <small>/{s.maxPlayers}</small>
        {s.kw.queue ? <span className="q">+{s.kw.queue}</span> : null}
      </div>
      <Segments players={s.players} max={s.maxPlayers} />
    </div>
  );
}

export function Ping({ ms, query }: { ms: number; query?: number | null }) {
  const tone = ms <= 0 ? "" : ms < 70 ? "g" : ms < 140 ? "y" : "r";
  return (
    <div
      className={`ping ${tone}`}
      title={query ? t("Weg bis zum Server. Die Serverabfrage antwortet schon nach {n} ms, aber aus einem Zwischenspeicher.", { n: query }) : undefined}
    >
      {ms > 0 ? ms : "?"}
      <small>ms</small>
    </div>
  );
}

/** Banner des Betreibers, sonst ein Ausschnitt der Karte. */
export function Thumb({ s, listed }: { s: Server; listed?: Listed }) {
  if (listed?.banner) {
    return (
      <div className="thumb">
        <img src={listed.banner} alt="" loading="lazy" />
      </div>
    );
  }
  const img = MAP_IMAGES[s.map];
  if (img) {
    return (
      <div className="thumb mapthumb">
        <img src={img} alt="" loading="lazy" />
        <span className="lbl">{s.map}</span>
      </div>
    );
  }
  return (
    <div className="thumb ph">
      <span className="lbl" style={{ color: "#8b949c" }}>
        {s.map || initials(s.name)}
      </span>
    </div>
  );
}

/** Vorschaubild eines Mods; ohne Bild oder offline die Anfangsbuchstaben. */
export function ModThumb({ src, name }: { src: string | null; name: string }) {
  const [failed, setFailed] = useState<string | null>(null);
  return (
    <span className="modthumb">
      {src && src !== failed ? (
        <img src={src} alt="" loading="lazy" onError={() => setFailed(src)} />
      ) : (
        initials(name)
      )}
    </span>
  );
}

export function perspective(s: Server): string {
  return s.kw.firstPerson ? "1PP" : "3PP";
}
