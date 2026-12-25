import type { Server } from "./api";

/**
 * Welche Server melden Spieler, die es nicht gibt?
 *
 * Steams Liste für DayZ ist voll gefälschter Einträge: wenige IPs mit bis zu
 * 3 200 Ports, die Namen bekannter Server kopieren und sich als voll ausgeben.
 * Am 25.12.2026 waren das 39 000 von 45 000 Einträgen mit zusammen 4 Mio.
 * Spielern, Steam selbst zählte 48 000. Gemessen an 5 318 echten Servern:
 *
 *  - DayZ meldet nie Bots. Fast alle Fälschungen tragen ihre Spieler dagegen
 *    als Bots ein. Einzelne echte Server tun das auch (eigene Server-Software),
 *    höchstens 4 auf einer IP.
 *  - Auf einer IP liegen höchstens 10 echte Server.
 *  - Echte Server schicken auf Nachfrage eine Spielerliste, die zur gemeldeten
 *    Zahl passt. Bei Fälschungen ist sie leer, oder es kommt nichts.
 *
 * Die Menge je IP reicht allein nicht: Beim ersten Start kennt der Launcher erst
 * einen Teil der Liste, und die Fälschungen verteilen sich auf viele IPs. Wer
 * Bots meldet, zählt deshalb erst, wenn seine Spielerliste die Zahl bestätigt.
 *
 * Nicht geeignet: mehr als 127 Plätze (gibt es auch echt, etwa 208 von 210
 * Spielern laut Spielerliste), volle Server und mehr Spieler als Plätze (kam
 * nirgends vor).
 */
const BOT_HOST = 5;
const CROWDED_HOST = 50;

/** Server.key, und ob seine Spielerliste die gemeldete Zahl bestätigt hat */
export type Lists = ReadonlyMap<string, boolean>;

export type Trust = {
  /** Server.key aller Server mit unglaubwürdiger Spielerzahl */
  bad: Set<string>;
  /** Noch nicht geprüft: zählen nicht mit, gelten aber auch nicht als unglaubwürdig */
  open: Set<string>;
  /** Die offenen, deren Spielerliste das klärt */
  ask: string[];
  /** Summen ohne diese Server */
  players: number;
  servers: number;
};

const none = (): Trust => ({ bad: new Set(), open: new Set(), ask: [], players: 0, servers: 0 });
export const NO_TRUST: Trust = none();

export function assess(servers: Iterable<Server>, lists: Lists = new Map()): Trust {
  const all = [...servers];
  const perIp = new Map<string, number>();
  for (const s of all) perIp.set(s.ip, (perIp.get(s.ip) ?? 0) + 1);
  const out = none();
  for (const s of all) {
    const n = perIp.get(s.ip)!;
    const bots = (s.bots ?? 0) > 0;
    const real = lists.get(s.key);
    if (n >= CROWDED_HOST || (bots && (n >= BOT_HOST || real === false))) {
      out.bad.add(s.key);
    } else if (s.bots === null || (bots && !real)) {
      // null: alter Zwischenspeicher ohne Bot-Angabe, zählt erst nach der Antwort
      out.open.add(s.key);
      if (bots && s.players > 0) out.ask.push(s.key);
    } else {
      out.players += s.players;
      out.servers++;
    }
  }
  return out;
}

/**
 * Bestätigt eine Spielerliste mit `listed` Einträgen die gemeldete Zahl? Beides
 * kommt nicht im selben Moment an, deshalb reicht die Hälfte.
 */
export const confirms = (listed: number | undefined, players: number): boolean => (listed ?? 0) * 2 >= players;

/** Zählt dieser Server mit? */
export const counts = (t: Trust, key: string): boolean => !t.bad.has(key) && !t.open.has(key);

/** Meiste Spieler zuerst, unglaubwürdige und noch nicht bestätigte Zahlen dahinter */
export function byPlayers(t: Trust): (a: Server, b: Server) => number {
  return (a, b) => Number(counts(t, b.key)) - Number(counts(t, a.key)) || b.players - a.players;
}
