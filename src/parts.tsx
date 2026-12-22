import type { Listed, Server } from "./api";
import { fmt, initials } from "./api";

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
  return (
    <div className="pl">
      <div className="num">
        {fmt(s.players)}
        <small>/{s.maxPlayers}</small>
        {s.kw.queue ? <span className="q">+{s.kw.queue}</span> : null}
      </div>
      <Segments players={s.players} max={s.maxPlayers} />
    </div>
  );
}

export function Ping({ ms }: { ms: number }) {
  const tone = ms <= 0 ? "" : ms < 70 ? "g" : ms < 140 ? "y" : "r";
  return (
    <div className={`ping ${tone}`}>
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

export function perspective(s: Server): string {
  return s.kw.firstPerson ? "1PP" : "3PP";
}
