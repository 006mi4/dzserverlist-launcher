import { useEffect, useState } from "react";
import { api, onUpdateProgress, type UpdateInfo } from "./api";
import { errText, locale, t } from "./i18n";

const mb = (n: number) => (n / 1048576).toLocaleString(locale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });

/**
 * Leiste oben, sobald ein Update bereitliegt. Geprüft wird kurz nach dem Start
 * und dann alle 6 Stunden; Signatur und Version prüft der Rust-Teil.
 */
export function UpdateBar(p: { info: UpdateInfo | null; onDismiss: () => void }) {
  const [state, setState] = useState<"idle" | "loading" | "installing" | "error">("idle");
  const [prog, setProg] = useState<{ done: number; total: number | null }>({ done: 0, total: null });
  const [err, setErr] = useState("");

  useEffect(() => {
    const un = onUpdateProgress((done, total) => setProg({ done, total }));
    return () => {
      un.then((f) => f());
    };
  }, []);

  if (!p.info) return null;
  const pct = prog.total ? Math.min(100, (prog.done / prog.total) * 100) : 0;

  const go = async () => {
    setState("loading");
    setErr("");
    try {
      await api.updateInstall();
      setState("installing");
    } catch (e) {
      setErr(errText(e));
      setState("error");
    }
  };

  return (
    <div className={`upd ${state}`}>
      <div className="upd-txt">
        <b>{t("Update {version} ist da", { version: p.info.version })}</b>
        <span>
          {state === "loading"
            ? prog.total
              ? t("Lädt {done} von {total} MB …", { done: mb(prog.done), total: mb(prog.total) })
              : t("Lädt …")
            : state === "installing"
              ? t("Signatur geprüft. Wird installiert, der Launcher startet gleich neu.")
              : state === "error"
                ? err
                : (p.info.notes ?? t("Du hast {version}.", { version: p.info.current }))}
        </span>
      </div>
      {state === "loading" ? (
        <div className="upd-bar">
          <i style={{ width: `${pct}%` }} />
        </div>
      ) : null}
      {state === "idle" || state === "error" ? (
        <>
          <button className="btn btn-sm btn-red" onClick={go}>
            {state === "error" ? t("Erneut versuchen") : t("Jetzt aktualisieren")}
          </button>
          <button className="btn btn-sm btn-ghost" onClick={p.onDismiss}>
            {t("Später")}
          </button>
        </>
      ) : null}
    </div>
  );
}

/** Zeile in den Einstellungen: Version und manuelle Suche */
export function UpdateRow(p: { onFound: (u: UpdateInfo) => void; say: (t: string, bad?: boolean) => void }) {
  const [ver, setVer] = useState("");
  const [busy, setBusy] = useState(false);
  const [store, setStore] = useState(false);
  useEffect(() => {
    api.appVersion().then(setVer).catch(() => {});
    api.updateChannel().then((c) => setStore(c === "store")).catch(() => {});
  }, []);
  return (
    <div className="upd-row">
      <span>
        DZServerList Launcher <b>{ver}</b>
      </span>
      {store ? (
        <span className="upd-note">{t("Updates kommen über den Microsoft Store.")}</span>
      ) : (
      <button
        className="btn btn-sm btn-ghost"
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          try {
            const u = await api.updateCheck();
            if (u) p.onFound(u);
            else p.say(t("Du hast die neueste Version"));
          } catch (e) {
            p.say(t("Update-Prüfung fehlgeschlagen: {error}", { error: errText(e) }), true);
          } finally {
            setBusy(false);
          }
        }}
      >
        {busy ? t("Sucht …") : t("Nach Updates suchen")}
      </button>
      )}
    </div>
  );
}
