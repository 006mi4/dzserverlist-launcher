import { useContext, useEffect, useMemo, useState } from "react";
import { type Data, type Game, type Listed, type Server } from "./api";
import { isStarting } from "./game";
import type { OpenMenu } from "./menu";
import { t } from "./i18n";
import { ago, dateTime, PlaytimeCtx, shortTime, TimeTiles, useLive } from "./playtime";
import { ServerRow, VirtualRows } from "./row";

type Entry = { key: string; name: string; map: string; at: number; secs: number; open: boolean };

/** Platzhalter, solange (oder weil) ein Server nicht antwortet */
function stub(e: Entry): Server {
  const [ip, port] = e.key.split(":");
  return {
    key: e.key,
    ip,
    queryPort: Number(port),
    gamePort: 0,
    name: e.name,
    map: e.map,
    rawMap: e.map,
    players: 0,
    maxPlayers: 0,
    bots: null,
    ping: 0,
    queryPing: null,
    password: false,
    version: 0,
    exp: false,
    kw: {
      gameTime: null,
      queue: null,
      battleye: false,
      firstPerson: false,
      timeAccel: null,
      nightAccel: null,
      shard: null,
      privateHive: null,
      external: false,
      modded: false,
    },
  };
}

export function HistoryPage(p: {
  data: Data | null;
  servers: Map<string, Server>;
  rev: number;
  listed: Map<string, Listed>;
  favorites: Set<string>;
  selected: string | null;
  onSelect: (k: string | null) => void;
  onFav: (k: string) => void;
  onPlay: (s: Server, pw: string | null) => void;
  /** Server mit gemerktem Passwort */
  saved: Set<string>;
  onMenu: OpenMenu;
  game: Game | null;
  ensure: (k: string) => Promise<void>;
}) {
  const time = useContext(PlaytimeCtx);
  const live = useLive(time, time.open);

  // Vom Launcher gestartete Server und alle, auf denen Spielzeit gezählt wurde
  const list = useMemo(() => {
    const m = new Map<string, Entry>();
    for (const h of p.data?.history ?? []) m.set(h.key, { ...h, secs: 0, open: false });
    for (const s of time.servers) {
      const h = m.get(s.key);
      m.set(s.key, {
        key: s.key,
        name: s.name ?? h?.name ?? s.key,
        map: s.map ?? h?.map ?? "",
        at: Math.max(s.last, h?.at ?? 0),
        secs: s.secs,
        open: s.open,
      });
    }
    return [...m.values()].sort((a, b) => Number(b.open) - Number(a.open) || b.at - a.at);
  }, [p.data, time]);

  // Was die Liste nicht kennt, direkt fragen; wer nicht antwortet, gilt als offline
  const [asked, setAsked] = useState<Set<string>>(new Set());
  const keys = list.map((e) => e.key).join();
  useEffect(() => {
    let off = false;
    for (const k of keys ? keys.split(",") : [])
      p.ensure(k).finally(() => !off && setAsked((old) => (old.has(k) ? old : new Set(old).add(k))));
    return () => {
      off = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keys]);

  // "vor 5 Minuten" bleibt aktuell
  const [, tick] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 30000);
    return () => window.clearInterval(id);
  }, []);

  return (
    <section className="page">
      <div className="headrow">
        <div>
          <h1 className="h1">{t("Verlauf")}</h1>
          <p className="live">{t("Die Server, auf denen du zuletzt gespielt hast.")}</p>
        </div>
        {time.total + live > 0 ? (
          <div className="ptotal">
            <span>{t("Spielzeit insgesamt")}</span>
            <TimeTiles secs={time.total + live} />
          </div>
        ) : null}
      </div>
      <p className="hist-note">
        {time.known
          ? t("Gezählt wird, solange der Launcher offen ist oder im Hintergrund läuft.")
          : t("Melde dich bei Steam an, dann zählt der Launcher deine Spielzeit.")}
        {time.unknown > 0
          ? ` ${t("Davon {time} auf Servern, die sich nicht bestimmen ließen.", { time: shortTime(time.unknown) })}`
          : ""}
      </p>
      <VirtualRows
        rows={list}
        render={(e) => {
          const s = p.servers.get(e.key);
          const row = s ?? stub(e);
          return (
            <ServerRow
              s={row}
              down={s ? undefined : asked.has(e.key) ? "off" : "wait"}
              listed={p.listed.get(e.key)}
              fav={p.favorites.has(e.key)}
              selected={!!s && p.selected === e.key}
              onSelect={() => s && p.onSelect(e.key)}
              onFav={() => p.onFav(e.key)}
              onPlay={() => (row.password && !p.saved.has(e.key) ? p.onSelect(e.key) : p.onPlay(row, null))}
              onMenu={(ev) => p.onMenu(ev, row)}
              here={p.game?.server?.key === e.key ? p.game : null}
              busy={isStarting(p.game)}
              extra={
                <div className="r-last" title={dateTime(e.at)}>
                  <b className={e.open ? "on" : ""}>{e.open ? t("Jetzt") : ago(e.at)}</b>
                  <span>
                    {e.secs + (e.open ? live : 0) > 0
                      ? t("{time} gespielt", { time: shortTime(e.secs + (e.open ? live : 0)) })
                      : dateTime(e.at)}
                  </span>
                </div>
              }
            />
          );
        }}
        empty={
          <div className="empty">
            <b>{t("Noch nichts gespielt")}</b>
            {t("Starte einen Server, dann steht er hier.")}
          </div>
        }
      />
    </section>
  );
}
