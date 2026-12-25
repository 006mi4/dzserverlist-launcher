import type { Friend, Server } from "./api";
import { assess, counts } from "./plausible";

/**
 * Vorführmodus für Screenshots und Werbematerial (nur `npm run tauri dev` mit
 * VITE_DEMO=1, im Release nicht enthalten): statt des echten Steam-Namens und
 * der echten Freundesliste erscheinen erfundene Spieler. So landen keine
 * persönlichen Daten auf der Download-Seite.
 */
export const DEMO = import.meta.env.DEV && import.meta.env.VITE_DEMO === "1";

export const DEMO_PERSONA = "Survivor";

const NAMES: [string, string][] = [
  ["Kasimir", "#c2410c"],
  ["Nadja_77", "#0e7490"],
  ["Wolfsbane", "#4d7c0f"],
  ["Grischa", "#7c3aed"],
  ["Ludmila", "#be123c"],
  ["TinCanTom", "#a16207"],
  ["Pavel.K", "#1d4ed8"],
  ["Mira", "#0f766e"],
  ["Hollow_Point", "#9333ea"],
  ["Jasko", "#b45309"],
  ["Svetlana", "#15803d"],
  ["Oskar", "#475569"],
];

function avatar(name: string, color: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="${color}"/><text x="32" y="42" font-family="Arial" font-size="28" font-weight="700" fill="#fff" text-anchor="middle">${name[0]}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(svg)}`;
}

/** Erfundene Freunde: drei in DayZ auf echten, gut besuchten Servern, der Rest gemischt. */
export function demoFriends(servers: Map<string, Server>): { list: Friend[]; avatars: Record<string, string> } {
  const trust = assess(servers.values());
  const busy = [...servers.values()].filter((s) => counts(trust, s.key) && !s.password && s.players > 20 && s.players < s.maxPlayers).sort((a, b) => b.players - a.players);
  const pick = [busy[3], busy[11], busy[11]].filter(Boolean);
  const states = ["play", "play", "play", "online", "online", "away", "online", "offline", "offline", "offline", "offline", "offline"];
  const list: Friend[] = NAMES.map(([name], i) => {
    const s = i < 3 ? pick[i] : undefined;
    return {
      steamId: `7656119${String(9000000000 + i).padStart(10, "0")}`,
      name,
      nick: null,
      state: states[i],
      appId: i < 3 ? 221100 : i === 4 ? 730 : null,
      inDayz: i < 3 && !!s,
      server: s ? s.key : null,
      serverIp: s ? s.ip : null,
      gamePort: s ? s.gamePort : null,
    };
  });
  const avatars = Object.fromEntries(NAMES.map(([n, c], i) => [list[i].steamId, avatar(n, c)]));
  return { list, avatars };
}
