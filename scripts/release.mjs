// Baut, signiert und (mit --publish) veröffentlicht ein Launcher-Update.
//
//   node scripts/release.mjs --notes "Was neu ist"            nur bauen und prüfen
//   node scripts/release.mjs --notes "..." --publish          zusätzlich hochladen
//
// Aus demselben Build entstehen zwei Pakete mit derselben Version:
//   - die Installationsdatei für die Webseite (eigener, signierter Updater)
//   - das MSIX für den Microsoft Store (Updates über den Store)
// Das MSIX lädt man in Partner Center unter "Pakete" in einer neuen Übermittlung
// hoch. Mit --no-store entsteht nur die Installationsdatei.
//
// Server und Schlüsselordner stehen nur in release.local.json. Diese Datei und
// der private Schlüssel gehören nie ins Repository. Aufbau:
//   { "host": "user@server", "remote": "/pfad/auf/dem/server", "keyDir": "C:/ordner/mit/schluesseln" }
// Hochgeladen werden die signierte Installationsdatei und
// latest.json, erst die Datei, dann latest.json per atomarem Umbenennen.
import { execFileSync, execSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const opt = (n) => {
  const i = args.indexOf(n);
  return i >= 0 ? args[i + 1] : undefined;
};
const publish = args.includes("--publish");
const skipBuild = args.includes("--skip-build");
const noStore = args.includes("--no-store");
const notes = opt("--notes") ?? "";

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1")), "..");
const conf = JSON.parse(readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const version = conf.version;
const localFile = path.join(root, "release.local.json");
if (!existsSync(localFile)) throw new Error("release.local.json fehlt (Aufbau siehe oben)");
const { host: HOST, remote: REMOTE, keyDir } = JSON.parse(readFileSync(localFile, "utf8"));

if (!skipBuild) {
  const env = {
    ...process.env,
    TAURI_SIGNING_PRIVATE_KEY: readFileSync(path.join(keyDir, "dzlauncher-updater.key"), "utf8"),
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: readFileSync(path.join(keyDir, "dzlauncher-updater.password"), "utf8"),
  };
  execSync("npm run tauri build", { cwd: root, env, stdio: "inherit" });
}

const nsis = path.join(root, "src-tauri", "target", "release", "bundle", "nsis");
const built = path.join(nsis, `${conf.productName}_${version}_x64-setup.exe`);
const sigFile = `${built}.sig`;
if (!existsSync(built) || !existsSync(sigFile)) throw new Error(`Build oder Signatur fehlt: ${built}`);
const signature = readFileSync(sigFile, "utf8").trim();

// Die Signatur muss die Version im signierten Kommentar tragen, sonst lehnt der
// Launcher (requireSignedVersion) das Update ab.
const decoded = Buffer.from(signature, "base64").toString("utf8");
const trusted = decoded.split("\n").find((l) => l.startsWith("trusted comment:")) ?? "";
if (!trusted.split("\t").includes(`version:${version}`)) {
  throw new Error(`Signatur trägt nicht version:${version}: ${trusted}`);
}

const file = `DZServerList-Launcher_${version}_x64-setup.exe`;
const out = path.join(root, "release", version);
mkdirSync(out, { recursive: true });
copyFileSync(built, path.join(out, file));
const latest = { version, notes, pubDate: new Date().toISOString(), file, signature };
writeFileSync(path.join(out, "latest.json"), JSON.stringify(latest, null, 2));
console.log(`\nfertig: ${path.join(out, file)}\n${trusted}`);

// Store-Paket aus genau derselben dzlauncher.exe wie im Installer. Ist die exe
// deutlich neuer als der Installer (z. B. nach einem --no-bundle-Build), passen
// beide nicht zusammen. Ein paar Sekunden sind normal: Tauri schreibt die exe
// nach dem Packen des Installers noch einmal zurück.
let msix;
if (!noStore) {
  const { statSync } = await import("node:fs");
  const exePath = path.join(root, "src-tauri", "target", "release", "dzlauncher.exe");
  if (statSync(exePath).mtimeMs > statSync(built).mtimeMs + 60_000) {
    throw new Error("dzlauncher.exe ist neuer als der Installer. Ohne --skip-build neu bauen.");
  }
  execFileSync(process.execPath, [path.join(root, "scripts", "build-msix.mjs")], { cwd: root, stdio: "inherit" });
  msix = path.join(out, `DZServerList-Launcher_${version}_x64.msix`);
  if (!existsSync(msix)) throw new Error(`MSIX fehlt: ${msix}`);
  const sha = (p) => createHash("sha256").update(readFileSync(p)).digest("hex");
  const exe = path.join(root, "src-tauri", "target", "release", "dzlauncher.exe");
  const inLayout = path.join(root, "src-tauri", "target", "msix", "layout", "dzlauncher.exe");
  if (sha(exe) !== sha(inLayout)) throw new Error("MSIX enthält eine andere dzlauncher.exe als der Installer");
  console.log(`Store-Paket: ${msix}\n  -> in Partner Center unter "Pakete" einer neuen Übermittlung hochladen`);
}

if (publish) {
  const ssh = (cmd) => execFileSync("ssh", ["-o", "BatchMode=yes", HOST, cmd], { stdio: "inherit" });
  ssh(`mkdir -p ${REMOTE}`);
  execFileSync("scp", ["-q", path.join(out, file), `${HOST}:${REMOTE}/${file}.part`], { stdio: "inherit" });
  execFileSync("scp", ["-q", path.join(out, "latest.json"), `${HOST}:${REMOTE}/latest.json.part`], { stdio: "inherit" });
  ssh(`cd ${REMOTE} && mv -f ${file}.part ${file} && mv -f latest.json.part latest.json && sha256sum ${file}`);
  console.log(`veröffentlicht: ${version}`);
}
