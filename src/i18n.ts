/**
 * Übersetzungen im gettext-Stil: Der deutsche Text ist der Schlüssel. Für
 * Deutsch kommt er unverändert zurück, sonst aus dem Katalog der Sprache,
 * ersatzweise aus dem englischen. Sprachwechsel lädt die Oberfläche neu.
 */
import { createElement, Fragment, type ReactNode } from "react";
import en from "./locales/en.json";
import fr from "./locales/fr.json";
import es from "./locales/es.json";
import it from "./locales/it.json";
import ru from "./locales/ru.json";
import pl from "./locales/pl.json";
import cs from "./locales/cs.json";
import pt from "./locales/pt.json";
import zh from "./locales/zh.json";

export type Lang = "de" | "en" | "fr" | "es" | "it" | "ru" | "pl" | "cs" | "pt" | "zh";

export const LANGS: { code: Lang; label: string }[] = [
  { code: "de", label: "Deutsch" },
  { code: "en", label: "English" },
  { code: "fr", label: "Français" },
  { code: "es", label: "Español" },
  { code: "it", label: "Italiano" },
  { code: "ru", label: "Русский" },
  { code: "pl", label: "Polski" },
  { code: "cs", label: "Čeština" },
  { code: "pt", label: "Português" },
  { code: "zh", label: "中文" },
];

type Catalog = Record<string, string>;
const catalogs: Record<Exclude<Lang, "de">, Catalog> = { en, fr, es, it, ru, pl, cs, pt, zh };

const LOCALES: Record<Lang, string> = {
  de: "de-DE",
  en: "en-US",
  fr: "fr-FR",
  es: "es-ES",
  it: "it-IT",
  ru: "ru-RU",
  pl: "pl-PL",
  cs: "cs-CZ",
  pt: "pt-BR",
  zh: "zh-CN",
};

const isLang = (v: unknown): v is Lang => typeof v === "string" && LANGS.some((l) => l.code === v);

function detect(): Lang {
  try {
    const saved = localStorage.getItem("lang");
    if (isLang(saved)) return saved;
  } catch {
    /* kein Speicher: Systemsprache */
  }
  const nav = (typeof navigator !== "undefined" ? navigator.language : "").toLowerCase();
  const short = nav.slice(0, 2);
  return isLang(short) ? short : "en";
}

export const lang: Lang = detect();

/** BCP-47-Kennung für Intl (Zahlen, Datum, Sortierung). */
export function locale(): string {
  return LOCALES[lang];
}

/** Sprache speichern und die Oberfläche neu laden. */
export function setLang(l: Lang): void {
  try {
    localStorage.setItem("lang", l);
  } catch {
    /* ohne Speicher gilt die Wahl nur bis zum Neuladen */
  }
  location.reload();
}

function fill(s: string, vars?: Record<string, string | number>): string {
  if (!vars) return s;
  return s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m));
}

/**
 * Übersetzt den deutschen Text `de` und setzt `{name}`-Platzhalter ein.
 * Ein Zusatz nach "##" unterscheidet gleich lautende deutsche Texte (etwa
 * Einzahl und Mehrzahl von "{n} Server") und wird im Deutschen nicht gezeigt.
 */
export function t(de: string, vars?: Record<string, string | number>): string {
  const s = lang === "de" ? undefined : (catalogs[lang][de] ?? catalogs.en[de]);
  return fill(s ?? de.split("##")[0], vars);
}

/**
 * Fehlertext aus dem Rust-Teil: deutsche Vorlage mit {0}, {1} … und die Werte,
 * getrennt durch U+001F (siehe msg() in lib.rs). Unbekannte Texte, etwa von
 * Steam selbst, bleiben wie sie sind.
 */
export function errText(e: unknown): string {
  const [tpl, ...args] = String(e).split("\u001f");
  const vars: Record<string, string> = {};
  args.forEach((a, i) => (vars[i] = a));
  return t(tpl, vars);
}

/**
 * Wie t(), aber Platzhalter dürfen React-Elemente sein (etwa fett gesetzte
 * Zahlen oder <code>). Gibt eine Liste zum direkten Einsetzen in JSX zurück.
 */
export function tNodes(de: string, nodes: Record<string, ReactNode>): ReactNode[] {
  const s = t(de);
  const out: ReactNode[] = [];
  let last = 0;
  let i = 0;
  for (const m of s.matchAll(/\{(\w+)\}/g)) {
    if (!(m[1] in nodes)) continue;
    if (m.index > last) out.push(s.slice(last, m.index));
    out.push(createElement(Fragment, { key: i++ }, nodes[m[1]]));
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push(s.slice(last));
  return out;
}
