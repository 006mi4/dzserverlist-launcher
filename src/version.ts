import type { Server } from "./api";

/** 130164484 → "1.30"; null, wenn der Server keine Version nennt */
export function shortVersion(v: number): string | null {
  const n = Math.floor(v / 1e6);
  return n >= 100 ? `${Math.floor(n / 100)}.${String(n % 100).padStart(2, "0")}` : null;
}

/** 130164484 → "1.30.164484" */
export function longVersion(v: number): string | null {
  const s = shortVersion(v);
  return s && v % 1e6 ? `${s}.${v % 1e6}` : s;
}

export type VersionGap = { server: string; own: string; serverNewer: boolean };

/**
 * Passen Server und installiertes Spiel nicht zusammen? Es zählen nur die
 * ersten beiden Stellen: Mit einem anderen Build derselben Version kommt man
 * auf den Server, mit einer anderen Version nicht.
 */
export function versionGap(s: Pick<Server, "version">, own: string | null | undefined): VersionGap | null {
  const server = shortVersion(s.version);
  const m = /^(\d+)\.(\d+)/.exec(own ?? "");
  if (!server || !m) return null;
  const mine = Number(m[1]) * 100 + Number(m[2]);
  const theirs = Math.floor(s.version / 1e6);
  return mine === theirs ? null : { server, own: `${m[1]}.${m[2]}`, serverNewer: theirs > mine };
}
