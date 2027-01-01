import { useEffect, useMemo, useRef, useState } from "react";
import { api, fmt, type Server } from "./api";
import { t } from "./i18n";

/** Gewählte Mods: true = muss der Server haben, false = darf er nicht haben */
export type ModPick = Map<string, boolean>;

// Gilt für die ganze Sitzung, auch über einen Seitenwechsel hinweg
const names = new Map<string, string>();
const byServer = new Map<string, Set<string>>();
const askedAt = new Map<string, number>();
const AGAIN = 5 * 60_000;
/** Auf einmal gefragt; danach erscheint schon ein Zwischenstand */
const PART = 1500;

const waiting = (k: string) => !byServer.has(k) && Date.now() - (askedAt.get(k) ?? 0) > AGAIN;

async function ask(keys: string[]): Promise<void> {
  for (const k of keys) askedAt.set(k, Date.now());
  const ix = await api.modIndex(keys);
  for (const m of ix.mods) names.set(m.id, m.name);
  for (const [k, list] of Object.entries(ix.servers)) byServer.set(k, new Set(list.map((i) => ix.mods[i].id)));
}

/** Modlisten der Server holen, solange `active`. `rev` zählt mit jedem neuen Stand hoch. */
export function useModIndex(active: boolean, servers: Server[]): { rev: number; open: number } {
  const [rev, setRev] = useState(0);
  const busy = useRef(false);
  const todo = useMemo(
    () => (active ? servers.filter((s) => s.kw.modded && waiting(s.key)).map((s) => s.key) : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [active, servers, rev],
  );
  useEffect(() => {
    if (busy.current || !todo.length) return;
    busy.current = true;
    ask(todo.slice(0, PART))
      .catch(() => {})
      .finally(() => {
        busy.current = false;
        setRev((r) => r + 1);
      });
  }, [todo]);
  return { rev, open: todo.length };
}

/** Passt der Server zur Auswahl? Wer seine Mods nicht verrät, passt nie. */
export function modsMatch(s: Server, pick: ModPick): boolean {
  const mods = byServer.get(s.key);
  for (const [id, want] of pick) {
    if (!mods) return !s.kw.modded && [...pick.values()].every((w) => !w);
    if (mods.has(id) !== want) return false;
  }
  return true;
}

/** Auswahlfeld "Mods" in der Filterleiste */
export function ModFilter(p: {
  servers: Server[];
  pick: ModPick;
  onPick: (m: ModPick) => void;
  open: boolean;
  onOpen: (on: boolean) => void;
  index: { rev: number; open: number };
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [q, setQ] = useState("");
  useEffect(() => {
    if (!p.open) return;
    const away = (e: Event) => {
      if (!ref.current?.contains(e.target as Node)) p.onOpen(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") p.onOpen(false);
    };
    document.addEventListener("pointerdown", away);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", away);
      window.removeEventListener("keydown", key);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.open]);

  const list = useMemo(() => {
    if (!p.open) return [];
    const n = new Map<string, number>();
    for (const s of p.servers) for (const id of byServer.get(s.key) ?? []) n.set(id, (n.get(id) ?? 0) + 1);
    for (const id of p.pick.keys()) if (!n.has(id)) n.set(id, 0);
    return [...n].map(([id, count]) => ({ id, count, name: names.get(id) ?? id })).sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.open, p.servers, p.index.rev, p.pick]);

  const needle = q.trim().toLowerCase();
  const shown = list.filter((m) => (needle ? m.name.toLowerCase().includes(needle) || m.id === needle : true)).slice(0, 80);
  const set = (id: string, want: boolean) => {
    const next = new Map(p.pick);
    if (next.get(id) === want) next.delete(id);
    else next.set(id, want);
    p.onPick(next);
  };

  return (
    <div className="modsel" ref={ref}>
      <button className="sel modsel-btn" aria-expanded={p.open} onClick={() => p.onOpen(!p.open)}>
        <span>{t("Mods")}</span>
        <em>{p.pick.size ? t("{n} gewählt", { n: p.pick.size }) : t("Egal")}</em>
      </button>
      {p.open ? (
        <div className="modsel-pop">
          <input className="input" autoFocus placeholder={t("Mod suchen")} value={q} onChange={(e) => setQ(e.target.value)} />
          <p>
            {p.index.open > 0
              ? t("Frage {n} Server nach ihren Mods …", { n: fmt(p.index.open) })
              : t("Zähler: Server, die zu deinen anderen Filtern passen")}
          </p>
          <div className="modsel-list">
            {shown.map((m) => (
              <div key={m.id}>
                <b title={m.name}>{m.name}</b>
                <small>{fmt(m.count)}</small>
                <button aria-pressed={p.pick.get(m.id) === true} onClick={() => set(m.id, true)}>
                  {t("Mit")}
                </button>
                <button aria-pressed={p.pick.get(m.id) === false} onClick={() => set(m.id, false)}>
                  {t("Ohne")}
                </button>
              </div>
            ))}
            {!shown.length && !p.index.open ? <p>{t("Kein Mod gefunden")}</p> : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

/** Gewählte Mods als Chips; ein Klick nimmt sie wieder heraus */
export function ModChips({ pick, onPick }: { pick: ModPick; onPick: (m: ModPick) => void }) {
  return [...pick].map(([id, want]) => (
    <button
      key={id}
      className={`chip chip-mod ${want ? "" : "no"}`}
      title={t("Aus dem Filter nehmen")}
      onClick={() => {
        const next = new Map(pick);
        next.delete(id);
        onPick(next);
      }}
    >
      {want ? t("Mit {mod}", { mod: names.get(id) ?? id }) : t("Ohne {mod}", { mod: names.get(id) ?? id })} ✕
    </button>
  ));
}
