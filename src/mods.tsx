import { useCallback, useEffect, useMemo, useState } from "react";
import { api, bytes, fmt, onRepair, type InstalledMod } from "./api";
import { errText, t, tNodes } from "./i18n";
import { ModThumb } from "./parts";

const title = (m: InstalledMod) => m.title ?? m.workshopId;

/** `mine`: Favoriten und zuletzt gespielte Server, für sie bleiben Mods nötig */
export function ModsPage(p: { steamOk: boolean; mine: string[]; say: (t: string, bad?: boolean) => void }) {
  const { steamOk, say } = p;
  const [mods, setMods] = useState<InstalledMod[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [job, setJob] = useState<{ id: string; pct: number } | null>(null);
  const [tidy, setTidy] = useState(false);

  const load = useCallback(
    () =>
      api
        .installedMods()
        .then((m) => {
          setMods(m);
          setErr(null);
        })
        .catch((e) => setErr(errText(e))),
    [],
  );
  useEffect(() => {
    if (steamOk) load();
  }, [steamOk, load]);
  useEffect(() => {
    const un = onRepair((r) => setJob({ id: r.id, pct: r.total ? Math.min(99, Math.floor((r.bytes / r.total) * 100)) : 0 }));
    return () => {
      un.then((f) => f());
    };
  }, []);

  const total = (mods ?? []).reduce((a, m) => a + m.size, 0);
  const broken = (mods ?? []).filter((m) => m.damaged);

  const repair = async (list: InstalledMod[]) => {
    try {
      for (const m of list) {
        setJob({ id: m.workshopId, pct: 0 });
        await api.repairMod(m.workshopId);
      }
      say(list.length === 1 ? t("{name} ist neu geladen", { name: title(list[0]) }) : t("{n} Mods sind neu geladen", { n: list.length }));
    } catch (e) {
      say(errText(e), true);
    } finally {
      setJob(null);
      load();
    }
  };

  return (
    <section className="page scroll">
      <div className="headrow">
        <div>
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
        </div>
        {mods?.length ? (
          <div className="mod-tools">
            <button className="btn btn-ghost" disabled={job !== null} onClick={() => setTidy(true)}>
              {t("Aufräumen")}
            </button>
            <button
              className="btn btn-ghost"
              title={t("Steam prüft alle Dateien von DayZ und allen Mods und ersetzt beschädigte. Das dauert einige Minuten.")}
              disabled={job !== null}
              onClick={() => api.steamVerify().then(() => say(t("Steam prüft jetzt alle Dateien. Den Fortschritt siehst du in Steam.")), (e) => say(errText(e), true))}
            >
              {t("Von Steam prüfen lassen")}
            </button>
          </div>
        ) : null}
      </div>
      {err ? <p className="err">{err}</p> : null}
      {mods?.length ? (
        broken.length ? (
          <div className="warn mod-health">
            <div>
              <b>{broken.length === 1 ? t("1 Mod ist beschädigt") : t("{n} Mods sind beschädigt", { n: broken.length })}</b>
              {t("Dateien fehlen oder sind unvollständig. DayZ startet damit nicht oder der Server wirft dich raus.")}
            </div>
            <button className="btn btn-red" disabled={job !== null} onClick={() => repair(broken)}>
              {broken.length === 1 ? t("Reparieren") : t("Alle reparieren")}
            </button>
          </div>
        ) : (
          <p className="mod-ok">✓ {t("Alle geladenen Mods sind vollständig.")}</p>
        )
      ) : null}
      <div className="table">
        {[...(mods ?? [])]
          .sort((a, b) => Number(b.damaged) - Number(a.damaged))
          .map((m) => {
            const mine = job?.id === m.workshopId;
            return (
              <div className={`trow trow-mod ${m.damaged ? "broken" : ""}`} key={m.workshopId}>
                <ModThumb src={m.preview} name={m.title ?? "?"} />
                <b>{title(m)}</b>
                <span className="muted">{m.workshopId}</span>
                <span className="muted">{bytes(m.size)}</span>
                <span className={m.damaged ? "bad" : m.needsUpdate ? "lock" : m.installed ? "" : "muted"}>
                  {mine
                    ? t("Lädt neu: {n} %", { n: job.pct })
                    : m.damaged
                      ? t("beschädigt")
                      : m.needsUpdate
                        ? t("Update ausstehend")
                        : m.installed
                          ? t("installiert")
                          : t("nicht geladen")}
                </span>
                {mine ? (
                  <button className="btn btn-sm btn-ghost" onClick={() => api.cancelPlay()}>
                    {t("Abbrechen")}
                  </button>
                ) : (
                  <button
                    className={`btn btn-sm ${m.damaged ? "btn-red" : "btn-ghost"}`}
                    title={t("Lädt den Mod über Steam komplett neu. Der alte Stand bleibt, bis der neue vollständig ist.")}
                    disabled={job !== null}
                    onClick={() => repair([m])}
                  >
                    {t("Reparieren")}
                  </button>
                )}
                <button
                  className="btn btn-sm btn-ghost"
                  title={t("Workshop-Seite im Steam-Client öffnen")}
                  onClick={() => api.openWorkshop(m.workshopId).catch((e) => say(errText(e), true))}
                >
                  Workshop ↗
                </button>
              </div>
            );
          })}
      </div>
      {tidy && mods ? (
        <TidyDialog
          mods={mods}
          mine={p.mine}
          onClose={() => setTidy(false)}
          onRemoved={(n) => {
            setTidy(false);
            say(n === 1 ? t("1 Mod entfernt. Steam löscht die Dateien, sobald der Launcher zu ist.") : t("{n} Mods entfernt. Steam löscht die Dateien, sobald der Launcher zu ist.", { n }));
            load();
          }}
        />
      ) : null}
    </section>
  );
}

function TidyDialog(p: { mods: InstalledMod[]; mine: string[]; onClose: () => void; onRemoved: (n: number) => void }) {
  const [need, setNeed] = useState<{ used: Set<string>; silent: number } | null>(null);
  const [pick, setPick] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let off = false;
    api
      .modIndex(p.mine)
      .then((ix) => {
        if (!off) setNeed({ used: new Set(ix.mods.map((m) => m.id)), silent: p.mine.filter((k) => !(k in ix.servers)).length });
      })
      .catch((e) => !off && setErr(errText(e)));
    return () => {
      off = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && !busy && p.onClose();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, p.onClose]);

  const spare = useMemo(
    () => (need ? p.mods.filter((m) => !need.used.has(m.workshopId)).sort((a, b) => b.size - a.size) : []),
    [need, p.mods],
  );
  const size = spare.filter((m) => pick.has(m.workshopId)).reduce((a, m) => a + m.size, 0);
  const toggle = (id: string) =>
    setPick((old) => {
      const n = new Set(old);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  const remove = async () => {
    setBusy(true);
    setErr(null);
    try {
      const gone = await api.removeMods([...pick]);
      if (gone.length) p.onRemoved(gone.length);
      else setErr(t("Steam hat keinen Mod abbestellt. Versuch es später noch einmal."));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="overlay">
      <div className="launch tidy" role="dialog" aria-modal="true" aria-label={t("Mods aufräumen")}>
        <h2 className="h1">{t("Mods aufräumen")}</h2>
        {!need ? (
          <p>{err ?? t("Frage deine Server nach ihren Mods …")}</p>
        ) : !spare.length ? (
          <p>{t("Deine Favoriten und zuletzt gespielten Server brauchen alle deine Mods. Hier gibt es nichts aufzuräumen.")}</p>
        ) : (
          <>
            <p>{t("Diese Mods braucht keiner deiner Favoriten und zuletzt gespielten Server. Wähle aus, was weg kann.")}</p>
            {!p.mine.length ? <p className="warn">{t("Du hast noch keine Favoriten und noch nichts gespielt. Deshalb steht hier jeder Mod.")}</p> : null}
            {need.silent ? (
              <p className="warn">
                {need.silent === 1
                  ? t("1 deiner Server hat nicht geantwortet. Seine Mods können hier auftauchen, obwohl du sie noch brauchst.")
                  : t("{n} deiner Server haben nicht geantwortet. Deren Mods können hier auftauchen, obwohl du sie noch brauchst.", { n: need.silent })}
              </p>
            ) : null}
            <div className="tidy-list">
              {spare.map((m) => (
                <label key={m.workshopId}>
                  <input type="checkbox" checked={pick.has(m.workshopId)} disabled={busy} onChange={() => toggle(m.workshopId)} />
                  <ModThumb src={m.preview} name={m.title ?? "?"} />
                  <b>{title(m)}</b>
                  <span>{bytes(m.size)}</span>
                </label>
              ))}
            </div>
            {err ? <p className="err">{err}</p> : null}
          </>
        )}
        <div className="launch-foot">
          {spare.length ? (
            <button className="link" disabled={busy} onClick={() => setPick(pick.size === spare.length ? new Set() : new Set(spare.map((m) => m.workshopId)))}>
              {pick.size === spare.length ? t("Nichts auswählen") : t("Alle auswählen")}
            </button>
          ) : (
            <span />
          )}
          <div className="tidy-btns">
            <button className="btn btn-ghost" disabled={busy} onClick={p.onClose}>
              {t("Schließen")}
            </button>
            {spare.length ? (
              <button className="btn btn-red" disabled={busy || !pick.size} onClick={remove}>
                {busy
                  ? t("Entfernt …")
                  : pick.size === 1
                    ? t("1 Mod entfernen ({size})", { size: bytes(size) })
                    : t("{n} Mods entfernen ({size})", { n: pick.size, size: bytes(size) })}
              </button>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
