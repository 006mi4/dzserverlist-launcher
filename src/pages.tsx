import { UpdateRow } from "./update";
import type { UpdateInfo } from "./api";
import { useEffect, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, bytes, fmt, type Data, type InstalledMod, type LaunchOptions, type Settings, type Status } from "./api";
import { errText, lang, LANGS, setLang, t, tNodes, type Lang } from "./i18n";

export function ModsPage({ steamOk }: { steamOk: boolean }) {
  const [mods, setMods] = useState<InstalledMod[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    if (!steamOk) return;
    api.installedMods().then(setMods).catch((e) => setErr(errText(e)));
  }, [steamOk]);
  const total = (mods ?? []).reduce((a, m) => a + m.size, 0);
  return (
    <section className="page scroll">
      <h1 className="h1">{t("Mods")}</h1>
      <p className="live">
        {mods ? (
          mods.length === 1 ? (
            tNodes("{n} abonnierter Workshop-Mod, {size}", { n: <strong>{fmt(1)}</strong>, size: <strong>{bytes(total)}</strong> })
          ) : (
            tNodes("{n} abonnierte Workshop-Mods, zusammen {size}", {
              n: <strong>{fmt(mods.length)}</strong>,
              size: <strong>{bytes(total)}</strong>,
            })
          )
        ) : steamOk ? (
          t("Frage Steam nach deinen Mods …")
        ) : (
          t("Steam ist nicht verbunden.")
        )}
      </p>
      {err ? <p className="err">{err}</p> : null}
      <div className="table">
        {(mods ?? []).map((m) => (
          <div className="trow trow-mod" key={m.workshopId}>
            <b>{m.title ?? m.workshopId}</b>
            <span className="muted">{m.workshopId}</span>
            <span className="muted">{bytes(m.size)}</span>
            <span className={m.needsUpdate ? "lock" : m.installed ? "" : "muted"}>
              {m.needsUpdate ? t("Update ausstehend") : m.installed ? t("installiert") : t("nicht geladen")}
            </span>
            <button
              className="btn btn-sm btn-ghost"
              title={t("Workshop-Seite im Steam-Client öffnen")}
              onClick={() => api.openWorkshop(m.workshopId).catch((e) => setErr(errText(e)))}
            >
              Workshop ↗
            </button>
          </div>
        ))}
      </div>
    </section>
  );
}

/** Schalter für die Startparameter; Texte erst beim Rendern übersetzen. */
const flags = (): { key: keyof LaunchOptions; title: string; flag: string; text: string }[] => [
  { key: "noSplash", title: "No Splash", flag: "-nosplash", text: t("Ohne Intro-Logos, DayZ ist schneller da.") },
  { key: "noPause", title: "No Pause", flag: "-nopause", text: t("Läuft weiter, wenn das Fenster im Hintergrund ist.") },
  { key: "window", title: t("Fenstermodus"), flag: "-window", text: t("DayZ im Fenster statt im Vollbild.") },
  { key: "noBenchmark", title: "No Benchmark", flag: "-noBenchmark", text: t("Überspringt den Leistungstest beim Start.") },
  { key: "scriptDebug", title: "Script Debug", flag: "-scriptDebug=true", text: t("Zeigt Skriptfehler an. Für Modder.") },
];

const SUGGEST = ["-skipIntro", "-cpuCount=", "-exThreads=", "-maxMem=", "-world=empty"];

function Switch({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label: string }) {
  return (
    <button type="button" role="switch" aria-checked={on} aria-label={label} className="switch" onClick={() => onChange(!on)}>
      <i />
    </button>
  );
}

export function SettingsPage(p: {
  data: Data | null;
  status: Status | null;
  onSaved: () => void;
  say: (t: string, bad?: boolean) => void;
  onUpdate: (u: UpdateInfo) => void;
}) {
  const [s, setS] = useState<Settings | null>(null);
  const [param, setParam] = useState("");
  const [saved, setSaved] = useState(false);
  const timer = useRef(0);
  useEffect(() => {
    if (p.data && !s) setS(p.data.settings);
  }, [p.data, s]);

  // Jede Änderung wird gleich gespeichert (Textfelder kurz verzögert).
  const update = (next: Settings, delay = 0) => {
    setS(next);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(async () => {
      try {
        await api.saveSettings(next);
        p.onSaved();
        setSaved(true);
        window.setTimeout(() => setSaved(false), 1400);
      } catch (e) {
        p.say(errText(e), true);
      }
    }, delay);
  };

  if (!s) return <section className="page scroll" />;
  const opt = (k: keyof LaunchOptions, v: boolean) => update({ ...s, launch: { ...s.launch, [k]: v } });
  const FLAGS = flags();

  const addParam = (raw: string) => {
    const v = raw.trim();
    if (!v) return;
    if (!v.startsWith("-")) {
      p.say(t("Startparameter beginnen mit einem Minus, z. B. -skipIntro"), true);
      return;
    }
    if (!s.customParams.includes(v)) update({ ...s, customParams: [...s.customParams, v] });
    setParam("");
  };

  const browse = async () => {
    const sel = await openDialog({ directory: true, title: t("DayZ-Ordner wählen"), defaultPath: s.dayzDir || undefined });
    if (typeof sel !== "string") return;
    try {
      const dir = await api.setDayzDir(sel);
      setS((o) => (o ? { ...o, dayzDir: dir } : o));
      p.onSaved();
      p.say(t("DayZ-Ordner eingetragen"));
    } catch (e) {
      p.say(errText(e), true);
    }
  };
  const detect = async () => {
    const dir = await api.detectDayzDir();
    if (dir) {
      setS((o) => (o ? { ...o, dayzDir: dir } : o));
      p.onSaved();
      p.say(t("DayZ gefunden"));
    } else p.say(t("Kein DayZ gefunden. Wähle den Ordner über Durchsuchen."), true);
  };

  const dirOk = !!p.status?.dayzDir;
  const exe = s.launch.skipBattleye ? "DayZ_x64.exe" : "DayZ_BE.exe";
  const preview = [
    exe,
    ...FLAGS.filter((f) => s.launch[f.key]).map((f) => f.flag),
    ...s.customParams,
    "-mod=… -connect=…",
  ].join(" ");

  return (
    <section className="page scroll">
      <div className="headrow">
        <h1 className="h1">{t("Einstellungen")}</h1>
        <span className={`saved ${saved ? "on" : ""}`}>{t("Gespeichert")}</span>
      </div>
      <UpdateRow onFound={p.onUpdate} say={p.say} />
      <div className="form">
        <div className="sec">
          <div className="field">
            <label htmlFor="lang">{t("Sprache")}</label>
            <div className="sel" style={{ display: "inline-flex" }}>
              <select id="lang" style={{ paddingLeft: 11 }} value={lang} onChange={(e) => setLang(e.target.value as Lang)}>
                {LANGS.map((l) => (
                  <option key={l.code} value={l.code}>
                    {l.label}
                  </option>
                ))}
              </select>
            </div>
          </div>
        </div>

        <div className="sec">
          <h2>{t("Spiel")}</h2>
          <div className="field">
            <label htmlFor="pn">{t("Name im Spiel")}</label>
            <input
              id="pn"
              className="input"
              value={s.profileName}
              maxLength={32}
              placeholder={t("leer = Name aus deinem DayZ-Profil")}
              onChange={(e) => update({ ...s, profileName: e.target.value }, 500)}
            />
          </div>
          <div className="field">
            <label>{t("DayZ-Ordner")}</label>
            <div className="pathrow">
              <div className={`pathbox ${dirOk ? "ok" : "bad"}`} title={p.status?.dayzDir ?? s.dayzDir}>
                <i />
                {p.status?.dayzDir || s.dayzDir || t("nicht gefunden")}
              </div>
              <button className="btn btn-ghost" onClick={browse}>
                {t("Durchsuchen")}
              </button>
              <button className="btn btn-ghost" onClick={detect}>
                {t("Automatisch suchen")}
              </button>
            </div>
            <p>{dirOk ? t("Gefunden und eingetragen.") : t("Wähle den Ordner, in dem DayZ_x64.exe liegt.")}</p>
          </div>
        </div>

        <div className="sec">
          <h2>{t("Startparameter")}</h2>
          <div className="opts">
            {FLAGS.map((f) => (
              <label className={`opt ${s.launch[f.key] ? "on" : ""}`} key={f.key}>
                <Switch on={s.launch[f.key]} onChange={(v) => opt(f.key, v)} label={f.title} />
                <span>
                  <b>{f.title}</b>
                  <code>{f.flag}</code>
                  <small>{f.text}</small>
                </span>
              </label>
            ))}
          </div>
        </div>

        <div className="sec">
          <h2>{t("Zusätzliche Startparameter")}</h2>
          <div className="params">
            {s.customParams.map((c) => (
              <span className="param" key={c}>
                <code>{c}</code>
                <button
                  aria-label={t("{param} entfernen", { param: c })}
                  onClick={() => update({ ...s, customParams: s.customParams.filter((x) => x !== c) })}
                >
                  ×
                </button>
              </span>
            ))}
            {s.customParams.length === 0 ? <span className="muted">{t("Noch keine eigenen Parameter.")}</span> : null}
          </div>
          <div className="pathrow">
            <input
              className="input mono"
              value={param}
              placeholder={t("Parameter eingeben, z. B. -exThreads=7")}
              onChange={(e) => setParam(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") addParam(param);
              }}
            />
            <button className="btn btn-red" onClick={() => addParam(param)}>
              {t("Hinzufügen")}
            </button>
          </div>
          <div className="suggest">
            {t("Vorschläge:")}
            {SUGGEST.filter((x) => !s.customParams.some((c) => c.startsWith(x))).map((x) => (
              <button key={x} className="chip" onClick={() => (x.endsWith("=") ? setParam(x) : addParam(x))}>
                {x}
              </button>
            ))}
          </div>
        </div>

        <div className="sec">
          <h2>{t("Launcher-Optionen")}</h2>
          <div className="opts">
            <label className={`opt ${s.closeQuits ? "" : "on"}`}>
              <Switch on={!s.closeQuits} onChange={(v) => update({ ...s, closeQuits: !v })} label={t("Im Hintergrund weiterlaufen")} />
              <span>
                <b>{t("Im Hintergrund weiterlaufen")}</b>
                <small>
                  {t(
                    "Beim Schließen bleibt der Launcher als Symbol neben der Uhr und zählt deine Spielzeit weiter. Steam zeigt dich dabei nicht als spielend an.",
                  )}
                </small>
              </span>
            </label>
            <label className={`opt ${s.launch.skipBattleye ? "on warn" : ""}`}>
              <Switch on={s.launch.skipBattleye} onChange={(v) => opt("skipBattleye", v)} label={t("BattlEye überspringen")} />
              <span>
                <b>{t("BattlEye überspringen")}</b>
                <small>{t("Startet DayZ_x64.exe direkt. Nur für Server ohne BattlEye, alle anderen werfen dich raus.")}</small>
              </span>
            </label>
            <label className={`opt ${s.launch.runAsAdmin ? "on" : ""}`}>
              <Switch on={s.launch.runAsAdmin} onChange={(v) => opt("runAsAdmin", v)} label={t("Als Administrator starten")} />
              <span>
                <b>{t("Als Administrator starten")}</b>
                <small>{t("Windows fragt bei jedem Start nach der Freigabe.")}</small>
              </span>
            </label>
          </div>
        </div>

        <div className="card">
          <div className="cmdlabel">{t("So startet DayZ")}</div>
          <code className="cmd">{preview}</code>
        </div>

        <div className="card">
          <dl className="facts" style={{ marginTop: 0 }}>
            <dt>Steam</dt>
            <dd>
              {p.status?.steam.ready
                ? t("verbunden als {name}", { name: p.status.steam.persona ?? "" })
                : p.status?.steam.error != null
                  ? errText(p.status.steam.error)
                  : t("nicht verbunden")}
            </dd>
            <dt>DayZ</dt>
            <dd>{p.status?.dayzDir ?? t("nicht gefunden")}</dd>
            <dt>Launcher</dt>
            <dd>{t("Version {version}", { version: p.status?.version ?? "?" })}</dd>
          </dl>
        </div>
      </div>
    </section>
  );
}

/** Erscheint, solange kein gültiger DayZ-Ordner eingetragen ist. */
export function DayzDirDialog({ onDone }: { onDone: () => void }) {
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const browse = async () => {
    const sel = await openDialog({ directory: true, title: t("DayZ-Ordner wählen") });
    if (typeof sel !== "string") return;
    try {
      await api.setDayzDir(sel);
      onDone();
    } catch (e) {
      setErr(errText(e));
    }
  };
  const again = async () => {
    setBusy(true);
    const dir = await api.detectDayzDir().catch(() => null);
    setBusy(false);
    if (dir) onDone();
    else setErr(t("Wieder nichts gefunden. Wähle den Ordner bitte von Hand."));
  };
  return (
    <div className="overlay">
      <div className="launch">
        <h2 className="h1">{t("Wo ist DayZ?")}</h2>
        <p>
          {tNodes("Der Launcher hat DayZ nicht automatisch gefunden. Wähle den Ordner, in dem {exe} liegt, meist {path}.", {
            exe: <code>DayZ_x64.exe</code>,
            path: <code>…\steamapps\common\DayZ</code>,
          })}
        </p>
        {err ? <p className="err">{err}</p> : null}
        <div className="launch-foot" style={{ justifyContent: "flex-start", gap: 10 }}>
          <button className="btn btn-red btn-lg" onClick={browse}>
            {t("Ordner wählen")}
          </button>
          <button className="btn btn-ghost" onClick={again} disabled={busy}>
            {busy ? t("Sucht …") : t("Nochmal suchen")}
          </button>
        </div>
      </div>
    </div>
  );
}
