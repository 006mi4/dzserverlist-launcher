import { createContext, useContext, useEffect, useState } from "react";
import { api, fmt, initials, onLinkFailed, onLinked, type Friend, type Server, type SlFriend, type SlSync } from "./api";
import { errText, t, tNodes } from "./i18n";

/** Freunde je Server-Key und die geladenen Avatare, für Liste, Details und Freunde-Seite */
export type FriendsInfo = {
  list: Friend[];
  byServer: Map<string, Friend[]>;
  avatars: Record<string, string>;
};

export const FriendsCtx = createContext<FriendsInfo>({ list: [], byServer: new Map(), avatars: {} });

export const useFriendsOn = (key: string) => useContext(FriendsCtx).byServer.get(key);

export const shownName = (f: Friend) => f.nick ?? f.name;

/** Kennung für Freunde über das dzserverlist.com-Konto, damit sie neben Steam-IDs stehen können */
export const SL_PREFIX = "dzsl:";

/**
 * Spielende Konto-Freunde in dieselbe Form wie Steam-Freunde bringen: So
 * zeigen Serverzeile und Detailbereich beide gleich an.
 */
export function slAsFriends(list: SlFriend[]): { friends: Friend[]; avatars: Record<string, string> } {
  const friends: Friend[] = [];
  const avatars: Record<string, string> = {};
  for (const f of list) {
    if (f.state !== "playing" || !f.serverKey) continue;
    const id = SL_PREFIX + f.userId;
    friends.push({
      steamId: id,
      name: f.name,
      nick: null,
      state: "online",
      appId: 221100,
      inDayz: true,
      server: f.serverKey,
      serverIp: f.serverKey.split(":")[0],
      gamePort: null,
    });
    if (f.image) avatars[id] = f.image;
  }
  return { friends, avatars };
}

/**
 * Ordnet Freunde in DayZ einem Server der Liste zu. Steam liefert die Adresse
 * mit Game-Port und meist auch mit Query-Port; fehlt der Query-Port, hilft die
 * Kombination aus IP und Game-Port.
 */
export function friendsByServer(list: Friend[], servers: Map<string, Server>): Map<string, Friend[]> {
  const out = new Map<string, Friend[]>();
  const playing = list.filter((f) => f.inDayz && f.serverIp);
  if (playing.length === 0) return out;
  let byGame: Map<string, string> | null = null;
  for (const f of playing) {
    let key = f.server && servers.has(f.server) ? f.server : null;
    if (!key && f.gamePort) {
      if (!byGame) {
        byGame = new Map();
        for (const s of servers.values()) byGame.set(`${s.ip}:${s.gamePort}`, s.key);
      }
      key = byGame.get(`${f.serverIp}:${f.gamePort}`) ?? null;
    }
    key ??= f.server;
    if (!key) continue;
    const arr = out.get(key);
    if (arr) arr.push(f);
    else out.set(key, [f]);
  }
  return out;
}

export function Avatar({ f, size = 36 }: { f: Friend; size?: number }) {
  const src = useContext(FriendsCtx).avatars[f.steamId];
  const cls = `ava st-${f.inDayz ? "dayz" : f.appId ? "game" : f.state === "offline" ? "off" : "on"}`;
  return (
    <span className={cls} style={{ width: size, height: size }}>
      {src ? <img src={src} alt="" /> : <i style={{ fontSize: size * 0.38 }}>{initials(shownName(f))}</i>}
    </span>
  );
}

/** Kleine Avatar-Reihe in der Serverzeile: zeigt sofort, wo Freunde spielen */
export function FriendStack({ k }: { k: string }) {
  const fs = useFriendsOn(k);
  if (!fs?.length) return null;
  const names = fs.map(shownName).join(", ");
  return (
    <span className="fstack" title={t("Hier spielen: {names}", { names })}>
      {fs.slice(0, 3).map((f) => (
        <Avatar key={f.steamId} f={f} size={18} />
      ))}
      <em>{fs.length === 1 ? shownName(fs[0]) : t("{n} Freunde", { n: fs.length })}</em>
    </span>
  );
}

/** Abschnitt im Detailbereich */
export function FriendsHere({ k }: { k: string }) {
  const fs = useFriendsOn(k);
  if (!fs?.length) return null;
  return (
    <div className="d-friends">
      <div className="d-label">{t("Deine Freunde auf diesem Server")}</div>
      {fs.map((f) => (
        <div className="d-friend" key={f.steamId}>
          <Avatar f={f} size={28} />
          <b>{shownName(f)}</b>
          {f.steamId.startsWith(SL_PREFIX) ? (
            <span className="d-src">DZServerList</span>
          ) : (
            <button className="link" onClick={() => api.openChat(f.steamId)}>
              {t("Nachricht")}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

/** Steam-Status als Text, erst beim Rendern übersetzt */
function stateText(state: string): string {
  switch (state) {
    case "away":
      return t("Abwesend");
    case "busy":
      return t("Beschäftigt");
    case "snooze":
      return t("Schläft");
    case "trade":
      return t("Will tauschen");
    case "play":
      return t("Sucht Mitspieler");
    case "offline":
      return t("Offline");
    default:
      return t("Online");
  }
}

export function FriendsPage(p: {
  steamOk: boolean;
  loaded: boolean;
  servers: Map<string, Server>;
  sl: SlSync | null;
  onSlChanged: () => void;
  say: (t: string, bad?: boolean) => void;
  onJoin: (key: string | null) => void;
  onOpen: (key: string) => void;
}) {
  const { list: all, byServer } = useContext(FriendsCtx);
  const list = all.filter((f) => !f.steamId.startsWith(SL_PREFIX));
  const keyOf = new Map<string, string>();
  for (const [k, fs] of byServer) for (const f of fs) keyOf.set(f.steamId, k);

  const dayz = list.filter((f) => f.inDayz);
  const other = list.filter((f) => !f.inDayz && f.appId);
  const online = list.filter((f) => !f.appId && f.state !== "offline");
  const offline = list.filter((f) => !f.appId && f.state === "offline");
  const counts = {
    dayz: <strong className="g">{fmt(dayz.length)}</strong>,
    online: <strong>{fmt(dayz.length + other.length + online.length)}</strong>,
    all: fmt(list.length),
  };

  return (
    <section className="page scroll">
      <h1 className="h1">{t("Freunde")}</h1>
      <SlSection {...p} />
      <h2 className="fr-h2">{t("Steam-Freunde")}</h2>
      <p className="live">
        {!p.steamOk
          ? t("Steam ist nicht verbunden.")
          : !p.loaded
            ? t("Frage Steam nach deinen Freunden …")
            : list.length === 1
              ? tNodes("{dayz} in DayZ · {online} online · {all} Steam-Freund", counts)
              : tNodes("{dayz} in DayZ · {online} online · {all} Steam-Freunde", counts)}
      </p>

      {p.loaded && dayz.length === 0 ? (
        <div className="empty fr-empty">
          <b>{t("Gerade spielt keiner deiner Freunde DayZ")}</b>
          {t("Sobald jemand auf einen Server geht, steht er hier, mit Knopf zum Mitspielen.")}
        </div>
      ) : null}

      {dayz.length ? (
        <div className="fr-grid">
          {dayz.map((f) => {
            const key = keyOf.get(f.steamId) ?? null;
            const s = key ? p.servers.get(key) : undefined;
            const full = s ? s.maxPlayers > 0 && s.players >= s.maxPlayers : false;
            return (
              <div className="fr-card" key={f.steamId}>
                <div className="fr-head">
                  <Avatar f={f} size={48} />
                  <div className="fr-who">
                    <b>{shownName(f)}</b>
                    {f.nick ? <small>{f.name}</small> : null}
                    <span className="fr-st dayz">{t("spielt DayZ")}</span>
                  </div>
                </div>
                <div className="fr-server">
                  {s ? (
                    <>
                      <b>{s.name}</b>
                      <span>
                        {s.map} · {t("{players}/{max} Spieler", { players: fmt(s.players), max: s.maxPlayers })}
                        {s.kw.queue ? ` · ${t("+{n} Warteschlange", { n: s.kw.queue })}` : ""}
                      </span>
                    </>
                  ) : key ? (
                    <>
                      <b>{t("Server wird abgefragt …")}</b>
                      <span>{f.serverIp}:{f.gamePort}</span>
                    </>
                  ) : (
                    <>
                      <b>{t("Im Hauptmenü oder Server unbekannt")}</b>
                      <span>{t("Steam meldet keinen Server.")}</span>
                    </>
                  )}
                </div>
                <div className="fr-act">
                  <button className="btn btn-sm btn-red" disabled={!key} onClick={() => p.onJoin(key)}>
                    {full ? t("Warteschlange") : t("Mitspielen")}
                  </button>
                  {key ? (
                    <button className="btn btn-sm btn-ghost" onClick={() => p.onOpen(key)}>
                      {t("Server ansehen")}
                    </button>
                  ) : null}
                  <button className="btn btn-sm btn-ghost" onClick={() => api.openChat(f.steamId)}>
                    {t("Nachricht")}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      <FriendGroup title={t("In einem anderen Spiel")} list={other} sub={() => t("spielt gerade")} />
      <FriendGroup title={t("Online")} list={online} sub={(f) => stateText(f.state)} />
      <FriendGroup title={t("Offline")} list={offline} sub={() => t("Offline")} dim />
    </section>
  );
}

function FriendGroup(p: { title: string; list: Friend[]; sub: (f: Friend) => string; dim?: boolean }) {
  if (p.list.length === 0) return null;
  return (
    <div className={`fr-group ${p.dim ? "dim" : ""}`}>
      <h2>
        {p.title} <span>{fmt(p.list.length)}</span>
      </h2>
      <div className="fr-chips">
        {p.list.map((f) => (
          <button key={f.steamId} className="fr-chip" title={t("Steam-Chat öffnen")} onClick={() => api.openChat(f.steamId)}>
            <Avatar f={f} size={30} />
            <span>
              <b>{shownName(f)}</b>
              <small>{p.sub(f)}</small>
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}

/* ------------------------------------------------ dzserverlist.com-Konto */

/** Antwort auf eine Freundschaftsanfrage: Text und ob es ein Fehler ist */
function reqMsg(r: string): [string, boolean] {
  switch (r) {
    case "sent":
      return [t("Anfrage geschickt. Sobald sie angenommen ist, steht der Freund hier."), false];
    case "accepted":
      return [t("Ihr seid jetzt Freunde: Er hatte dich schon angefragt."), false];
    case "already":
      return [t("Ihr seid schon befreundet, oder die Anfrage läuft noch."), true];
    case "self":
      return [t("Das ist dein eigener Code."), true];
    case "unknown":
      return [t("Diesen Freundescode gibt es nicht."), true];
    case "limit":
      return [t("Zu viele Freunde oder offene Anfragen."), true];
    default:
      return [t("Erledigt."), false];
  }
}

const fmtCode = (c: string) => (c.length === 8 ? `${c.slice(0, 4)}-${c.slice(4)}` : c);

function SlAvatar({ name, image, state, size = 36 }: { name: string; image: string | null; state: string; size?: number }) {
  const cls = `ava st-${state === "playing" ? "dayz" : state === "launcher" ? "on" : "off"}`;
  return (
    <span className={cls} style={{ width: size, height: size }}>
      {image ? <img src={image} alt="" /> : <i style={{ fontSize: size * 0.38 }}>{initials(name)}</i>}
    </span>
  );
}

function SlSection(p: {
  sl: SlSync | null;
  servers: Map<string, Server>;
  onSlChanged: () => void;
  say: (t: string, bad?: boolean) => void;
  onJoin: (key: string | null) => void;
  onOpen: (key: string) => void;
}) {
  const [link, setLink] = useState<{ userCode: string; url: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [code, setCode] = useState("");
  const [msg, setMsg] = useState<[string, boolean] | null>(null);
  const [sure, setSure] = useState<string | null>(null);
  const { onSlChanged, say } = p;

  useEffect(() => {
    const subs = [
      onLinked((name) => {
        setLink(null);
        say(name ? t("Verbunden mit {name}", { name }) : t("Launcher verbunden"));
        onSlChanged();
      }),
      onLinkFailed((why) => {
        setLink(null);
        say(why === "denied" ? t("Verbindung im Browser abgelehnt") : t("Der Code ist abgelaufen. Starte die Verbindung neu."), true);
      }),
    ];
    return () => {
      subs.forEach((s) => s.then((un) => un()));
    };
  }, [onSlChanged, say]);

  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) say(ok);
      onSlChanged();
    } catch (e) {
      say(errText(e), true);
    } finally {
      setBusy(false);
    }
  };

  if (!p.sl) return null;

  if (!p.sl.linked) {
    return (
      <div className="sl-card">
        {link ? (
          <>
            <div className="sl-card-t">{t("Bestätige im Browser")}</div>
            <p>
              {tNodes("Auf dzserverlist.com ist die Bestätigung offen. Sie muss genau diesen Code zeigen, dann auf {button} klicken.", {
                button: <b>{t("Launcher verbinden")}</b>,
              })}
            </p>
            <div className="sl-code">{link.userCode}</div>
            <div className="fr-act">
              <span className="sl-wait">{t("Warte auf Bestätigung …")}</span>
              <button className="btn btn-sm btn-ghost" onClick={() => api.accountCancelLink().then(() => setLink(null))}>
                {t("Abbrechen")}
              </button>
            </div>
          </>
        ) : (
          <>
            <div className="sl-card-t">{t("Freunde auch ohne Steam")}</div>
            <p>
              {t(
                "Verbinde den Launcher mit deinem dzserverlist.com-Konto. Dann fügst du Freunde per Code hinzu, egal ob ihr auf Steam befreundet seid, und seht gegenseitig, wer gerade wo spielt.",
              )}
            </p>
            <div className="fr-act">
              <button
                className="btn btn-sm btn-red"
                disabled={busy}
                onClick={() => run(async () => setLink(await api.accountLink()))}
              >
                {t("Mit dzserverlist.com verbinden")}
              </button>
              <span className="sl-hint">{t("Anmeldung mit Discord, im Browser")}</span>
            </div>
          </>
        )}
      </div>
    );
  }

  const me = p.sl.me!;
  const friends = p.sl.friends ?? [];
  const incoming = p.sl.incoming ?? [];
  const outgoing = p.sl.outgoing ?? [];
  const playing = friends.filter((f) => f.state === "playing");
  const rest = friends.filter((f) => f.state !== "playing");

  const add = async () => {
    setMsg(null);
    setBusy(true);
    try {
      const r = await api.friendRequest(code);
      setMsg(reqMsg(r));
      if (r === "sent" || r === "accepted") setCode("");
      onSlChanged();
    } catch (e) {
      setMsg([errText(e), true]);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="sl-wrap-f">
      <div className="sl-me">
        <SlAvatar name={me.name} image={me.image} state={me.hidden ? "offline" : "launcher"} size={44} />
        <div className="sl-me-who">
          <b>{me.name}</b>
          <span>{me.hidden ? t("Unsichtbar: Freunde sehen dich offline") : t("Freunde sehen, ob und wo du spielst")}</span>
        </div>
        <div className="sl-me-code">
          <small>{t("Dein Freundescode")}</small>
          <button
            className="sl-codebtn"
            title={t("Kopieren")}
            onClick={() => {
              navigator.clipboard.writeText(fmtCode(me.friendCode));
              say(t("Freundescode kopiert"));
            }}
          >
            {fmtCode(me.friendCode)}
          </button>
        </div>
        <label className="sl-toggle">
          <input type="checkbox" checked={me.hidden} disabled={busy} onChange={(e) => run(() => api.setHidden(e.target.checked))} />
          {t("Unsichtbar")}
        </label>
        <button className="link" disabled={busy} onClick={() => run(() => api.logout(), t("Abgemeldet"))}>
          {t("Abmelden")}
        </button>
      </div>

      <div className="sl-add">
        <input
          value={code}
          placeholder={t("Freundescode, z. B. K7QF-M2XP")}
          maxLength={12}
          spellCheck={false}
          onChange={(e) => setCode(e.target.value.toUpperCase())}
          onKeyDown={(e) => e.key === "Enter" && code.trim() && add()}
        />
        <button className="btn btn-sm btn-red" disabled={busy || code.replace(/[\s-]/g, "").length !== 8} onClick={add}>
          {t("Freund hinzufügen")}
        </button>
        {msg ? <span className={msg[1] ? "sl-msg bad" : "sl-msg"}>{msg[0]}</span> : null}
      </div>

      {incoming.length ? (
        <div className="fr-group">
          <h2>
            {t("Anfragen")} <span>{fmt(incoming.length)}</span>
          </h2>
          <div className="sl-reqs">
            {incoming.map((r) => (
              <div className="sl-req" key={r.userId}>
                <SlAvatar name={r.name} image={r.image} state="launcher" size={32} />
                <b>{r.name}</b>
                <button className="btn btn-sm btn-red" disabled={busy} onClick={() => run(() => api.friendRespond(r.userId, true), t("{name} ist jetzt dein Freund", { name: r.name }))}>
                  {t("Annehmen")}
                </button>
                <button className="btn btn-sm btn-ghost" disabled={busy} onClick={() => run(() => api.friendRespond(r.userId, false))}>
                  {t("Ablehnen")}
                </button>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {playing.length ? (
        <div className="fr-grid">
          {playing.map((f) => {
            const s = f.serverKey ? p.servers.get(f.serverKey) : undefined;
            const full = s ? s.maxPlayers > 0 && s.players >= s.maxPlayers : false;
            return (
              <div className="fr-card" key={f.userId}>
                <div className="fr-head">
                  <SlAvatar name={f.name} image={f.image} state="playing" size={48} />
                  <div className="fr-who">
                    <b>{f.name}</b>
                    <span className="fr-st dayz">{t("spielt DayZ")}</span>
                  </div>
                </div>
                <div className="fr-server">
                  <b>{s?.name ?? f.serverName ?? t("Server wird abgefragt …")}</b>
                  <span>
                    {s ? `${s.map} · ${t("{players}/{max} Spieler", { players: fmt(s.players), max: s.maxPlayers })}` : (f.serverMap ?? f.serverKey)}
                  </span>
                </div>
                <div className="fr-act">
                  <button className="btn btn-sm btn-red" onClick={() => p.onJoin(f.serverKey)}>
                    {full ? t("Warteschlange") : t("Mitspielen")}
                  </button>
                  <button className="btn btn-sm btn-ghost" onClick={() => f.serverKey && p.onOpen(f.serverKey)}>
                    {t("Server ansehen")}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      {rest.length || outgoing.length ? (
        <div className="fr-chips sl-chips">
          {rest.map((f) => (
            <div className="fr-chip" key={f.userId}>
              <SlAvatar name={f.name} image={f.image} state={f.state} size={30} />
              <span>
                <b>{f.name}</b>
                <small>{f.state === "launcher" ? t("Im Launcher") : t("Offline")}</small>
              </span>
              <button
                className={`sl-x ${sure === f.userId ? "sure" : ""}`}
                title={t("Freund entfernen")}
                onClick={() => (sure === f.userId ? (setSure(null), run(() => api.friendRemove(f.userId), t("{name} entfernt", { name: f.name }))) : setSure(f.userId))}
              >
                {sure === f.userId ? t("Entfernen?") : "✕"}
              </button>
            </div>
          ))}
          {outgoing.map((r) => (
            <div className="fr-chip pending" key={r.userId}>
              <SlAvatar name={r.name} image={r.image} state="offline" size={30} />
              <span>
                <b>{r.name}</b>
                <small>{t("Anfrage gesendet")}</small>
              </span>
              <button className="sl-x" title={t("Anfrage zurückziehen")} onClick={() => run(() => api.friendRemove(r.userId))}>
                ✕
              </button>
            </div>
          ))}
        </div>
      ) : !playing.length && !incoming.length ? (
        <p className="sl-empty">{t("Noch keine Freunde hier. Schick deinen Freundescode an deine Leute, oder gib ihren oben ein.")}</p>
      ) : null}
    </div>
  );
}
