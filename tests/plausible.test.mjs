// npm test (Node 24 liest TypeScript direkt)
import assert from "node:assert/strict";
import { test } from "node:test";
import { assess, byPlayers, confirms, counts } from "../src/plausible.ts";

const server = (ip, port, players, maxPlayers, bots = 0) => ({ key: `${ip}:${port}`, ip, queryPort: port, players, maxPlayers, bots });
const host = (ip, n, players, maxPlayers, bots) => Array.from({ length: n }, (_, i) => server(ip, 2302 + i, players, maxPlayers, bots));

test("honest full servers count, also above 127 slots", () => {
  const all = [server("10.0.0.1", 27016, 60, 60), server("10.0.0.2", 27016, 127, 127), server("10.0.0.3", 2303, 208, 210)];
  assert.deepEqual(assess(all), { bad: new Set(), open: new Set(), ask: [], players: 395, servers: 3 });
});

test("a real hoster with ten full servers on one IP counts", () => {
  const t = assess(host("10.0.1.1", 10, 60, 60, 0));
  assert.equal(t.bad.size, 0);
  assert.equal(t.players, 600);
});

test("hosts that report their players as bots do not count", () => {
  const fake = host("10.0.2.1", 5, 127, 127, 127);
  // 127 gemeldet, davon 112 Bots: kommt so vor
  const partly = host("10.0.2.2", 17, 127, 127, 112);
  const t = assess([...fake, ...partly, server("10.0.0.1", 27016, 42, 60)]);
  assert.equal(t.bad.size, 22);
  assert.deepEqual([t.players, t.servers], [42, 1]);
});

test("a server that reports bots counts once its player list confirms the number", () => {
  // Echter Fall: 73 Spieler, 73 "Bots", die Spielerliste zeigt 75 Namen
  const all = [server("10.0.3.1", 2805, 73, 120, 73), ...host("10.0.3.2", 3, 14, 80, 14)];
  const before = assess(all);
  assert.deepEqual([before.bad.size, before.open.size, before.players, before.ask.length], [0, 4, 0, 4]);
  const after = assess(all, new Map(all.map((s) => [s.key, confirms(s.players + 2, s.players)])));
  assert.deepEqual([after.bad.size, after.open.size, after.players, after.servers, after.ask.length], [0, 0, 73 + 42, 4, 0]);
});

test("first start: fakes spread over many IPs do not count, whatever is known so far", () => {
  // Je IP erst ein bis vier bekannte Einträge, die Regel für ganze Hoster greift noch nicht
  const fake = [1, 2, 3, 4].flatMap((n) => host(`10.0.7.${n}`, n, 254, 255, 254));
  const all = [...fake, server("10.0.0.1", 27016, 42, 60)];
  const before = assess(all);
  assert.deepEqual([before.players, before.servers, before.ask.length], [42, 1, 10]);
  assert.equal([...all].sort(byPlayers(before))[0].players, 42);
  // Leere Liste oder keine Antwort: jetzt sicher unglaubwürdig, und niemand fragt noch einmal
  const after = assess(all, new Map(fake.map((s, i) => [s.key, confirms(i % 2 ? 0 : undefined, s.players)])));
  assert.deepEqual([after.players, after.bad.size, after.open.size, after.ask.length], [42, 10, 0, 0]);
});

test("a player list confirms the number if it has at least half as many entries", () => {
  assert.deepEqual([confirms(74, 73), confirms(12, 21), confirms(30, 60)], [true, true, true]);
  assert.deepEqual([confirms(29, 60), confirms(0, 90), confirms(undefined, 1)], [false, false, false]);
});

test("a confirmed list does not rescue a host full of bots, and honest servers need none", () => {
  const all = [...host("10.0.8.1", 5, 127, 127, 127), server("10.0.0.1", 27016, 60, 60), server("10.0.0.2", 27016, 0, 127, 80)];
  const t = assess(all, new Map([["10.0.8.1:2302", true], ["10.0.0.1:27016", false]]));
  assert.deepEqual([t.bad.size, t.players, t.servers], [5, 60, 1]);
  // Ohne Spieler gibt es nichts zu bestätigen
  assert.deepEqual([counts(t, "10.0.0.2:27016"), t.ask], [false, []]);
});

test("an IP with 50 or more servers does not count, even without bots", () => {
  assert.equal(assess(host("10.0.4.1", 49, 60, 60, 0)).bad.size, 0);
  assert.deepEqual(assess(host("10.0.4.1", 50, 60, 60, 0)).players, 0);
});

test("entries from an old cache wait for their first answer", () => {
  const t = assess([server("10.0.5.1", 27016, 90, 100, null), server("10.0.5.2", 27016, 10, 100)]);
  assert.deepEqual([t.bad.size, t.open.size, t.players, t.servers, t.ask.length], [0, 1, 10, 1, 0]);
  const [first] = [server("10.0.5.1", 27016, 254, 255, null), server("10.0.5.2", 27016, 10, 100)].sort(byPlayers(t));
  assert.equal(first.players, 10);
});

test("most players: implausible servers come last but stay in the list", () => {
  const all = [...host("10.0.6.1", 6, 254, 255, 254), server("10.0.0.1", 27016, 20, 60), server("10.0.0.2", 27016, 60, 60)];
  const sorted = [...all].sort(byPlayers(assess(all)));
  assert.equal(sorted.length, all.length);
  assert.deepEqual(sorted.slice(0, 2).map((s) => s.players), [60, 20]);
});
