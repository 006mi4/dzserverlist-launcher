/**
 * Prüft die Übersetzungen des Launchers.
 *
 * Schlüssel sind die deutschen Texte aus
 *  - t("…") und tNodes("…") in src/**.ts(x)
 *  - msg("…", …) in src-tauri/src/*.rs (Meldungen des Rust-Teils)
 *
 * Fehler, wenn ein Katalog in src/locales einen Schlüssel nicht hat, einen
 * Schlüssel hat, der nirgends mehr vorkommt, die Platzhalter ({name}, {0})
 * nicht zum Schlüssel passen, ein Text leer ist oder einen langen Gedankenstrich
 * enthält. Ebenso, wenn t() oder tNodes() ohne festen Text aufgerufen wird,
 * denn den fände diese Prüfung nicht.
 *
 * Aufruf: node scripts/i18n-check.mjs        (prüfen)
 *         node scripts/i18n-check.mjs --keys (alle Schlüssel ausgeben)
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(ROOT, "src");
const RUST = join(ROOT, "src-tauri", "src");
const LOCALES = join(SRC, "locales");
const LANGS = ["en", "fr", "es", "it", "ru", "pl", "cs", "pt", "zh"];

const errors = [];
const keys = new Map(); // Schlüssel -> erste Fundstelle

function walk(dir, ext) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p, ext));
    else if (ext.some((e) => name.endsWith(e))) out.push(p);
  }
  return out;
}

function lineOf(text, index) {
  return text.slice(0, index).split("\n").length;
}

function unescape(body, file, line) {
  try {
    return JSON.parse(`"${body}"`);
  } catch {
    errors.push(`${file}:${line}: Text lässt sich nicht lesen: ${body}`);
    return body;
  }
}

function add(key, where) {
  if (!keys.has(key)) keys.set(key, where);
}

// TypeScript: t("…") und tNodes("…"), auch über mehrere Zeilen
for (const file of walk(SRC, [".ts", ".tsx"])) {
  const rel = relative(ROOT, file).replaceAll("\\", "/");
  if (rel === "src/i18n.ts") continue;
  const text = readFileSync(file, "utf8");
  const call = /\b(t|tNodes)\(\s*/g;
  let m;
  while ((m = call.exec(text))) {
    const at = m.index + m[0].length;
    const line = lineOf(text, m.index);
    const lit = /^"((?:\\.|[^"\\\n])*)"/.exec(text.slice(at));
    if (!lit) {
      errors.push(`${rel}:${line}: ${m[1]}() ohne festen Text in doppelten Anführungszeichen`);
      continue;
    }
    add(unescape(lit[1], rel, line), `${rel}:${line}`);
  }
}

// Rust: msg("…", …)
for (const file of walk(RUST, [".rs"])) {
  const rel = relative(ROOT, file).replaceAll("\\", "/");
  const text = readFileSync(file, "utf8");
  const call = /\bmsg\(\s*"((?:\\.|[^"\\])*)"/g;
  let m;
  while ((m = call.exec(text))) {
    const body = m[1].replace(/\\u\{([0-9a-fA-F]+)\}/g, (_, h) => `\\u${h.padStart(4, "0")}`);
    add(unescape(body, rel, lineOf(text, m.index)), `${rel}:${lineOf(text, m.index)}`);
  }
}

if (process.argv.includes("--keys")) {
  console.log(JSON.stringify([...keys.keys()], null, 2));
  process.exit(0);
}

const placeholders = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((x) => x[1]).sort().join(",");

for (const lang of LANGS) {
  const file = `src/locales/${lang}.json`;
  let cat;
  try {
    cat = JSON.parse(readFileSync(join(LOCALES, `${lang}.json`), "utf8"));
  } catch (e) {
    errors.push(`${file}: nicht lesbar (${e.message})`);
    continue;
  }
  for (const [key, where] of keys) {
    if (!(key in cat)) errors.push(`${file}: fehlt "${key}" (${where})`);
  }
  for (const [key, val] of Object.entries(cat)) {
    if (!keys.has(key)) {
      errors.push(`${file}: wird nicht mehr benutzt: "${key}"`);
      continue;
    }
    if (typeof val !== "string" || !val.trim()) {
      errors.push(`${file}: leer: "${key}"`);
      continue;
    }
    const want = placeholders(key.split("##")[0]);
    const got = placeholders(val);
    if (want !== got) errors.push(`${file}: Platzhalter {${want}} statt {${got}} in "${key}" -> "${val}"`);
    if (/[\u2013\u2014]/.test(val)) errors.push(`${file}: Gedankenstrich in "${val}"`);
  }
}

if (errors.length) {
  for (const e of errors) console.error(e);
  console.error(`\ni18n-check: ${errors.length} Fehler`);
  process.exit(1);
}
console.log(`i18n-check: ${keys.size} Schlüssel, ${LANGS.length} Sprachen vollständig`);
