/**
 * Baut das MSIX-Paket für den Microsoft Store.
 *
 * Der Store signiert das Paket selbst mit einem Microsoft-Zertifikat. Dadurch
 * gibt es bei der Installation aus dem Store weder die SmartScreen-Warnung noch
 * die Download-Warnung von Chrome, und das ohne eigenes Zertifikat.
 *
 * Voraussetzung: `npx tauri build --no-bundle` ist gelaufen (dzlauncher.exe).
 * Im Paket schaltet sich der eigene Updater von selbst ab (update.rs,
 * store_package), weil der Store die Updates verteilt.
 *
 * Aufruf:
 *   Für den Store (Identität aus store.json, Werte aus Partner Center):
 *     node scripts/build-msix.mjs
 *   Normal ruft scripts/release.mjs das selbst auf, nach demselben Build wie
 *   für den Installer von der Webseite.
 *   Zum lokalen Testen ohne Zertifikat (Windows 11):
 *     node scripts/build-msix.mjs --test
 *     Add-AppxPackage -Path <datei> -AllowUnsigned
 */
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const TAURI = join(ROOT, "src-tauri");

const args = process.argv.slice(2);
const arg = (k) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : undefined;
};
const test = args.includes("--test");

// Windows erlaubt unsignierte Pakete nur mit diesem OID im Publisher.
const UNSIGNED_OID = "OID.2.25.311729368913984317654407730594956997722=1";
// Ohne Angaben gilt die Store-Identität aus store.json (Partner Center).
const store = existsSync(join(ROOT, "store.json")) ? JSON.parse(readFileSync(join(ROOT, "store.json"), "utf8")) : {};
const name = arg("--name") ?? (test ? "DZServerList.Launcher.LocalTest" : store.name);
const publisher = arg("--publisher") ?? (test ? `CN=DZServerList Local Test, ${UNSIGNED_OID}` : store.publisher);
const publisherName = arg("--publisher-name") ?? (test ? "DZServerList (local test)" : store.publisherName);
if (!name || !publisher || !publisherName) {
  console.error("Fehlt: store.json oder --name, --publisher und --publisher-name (aus Partner Center), oder --test");
  process.exit(1);
}

const conf = JSON.parse(readFileSync(join(TAURI, "tauri.conf.json"), "utf8"));
const version = conf.version;
// Der Store verlangt vier Stellen, die letzte muss 0 sein.
const msixVersion = `${version}.0`;

const exe = join(TAURI, "target", "release", "dzlauncher.exe");
if (!existsSync(exe)) {
  console.error("dzlauncher.exe fehlt. Erst `npx tauri build --no-bundle` ausführen.");
  process.exit(1);
}

function findMakeAppx() {
  const base = "C:\\Program Files (x86)\\Windows Kits\\10\\bin";
  const versions = readdirSync(base)
    .filter((d) => /^10\.\d+\.\d+\.\d+$/.test(d))
    .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
  for (const v of versions) {
    const p = join(base, v, "x64", "makeappx.exe");
    if (existsSync(p)) return p;
  }
  throw new Error("makeappx.exe nicht gefunden (Windows SDK fehlt)");
}

const xml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const layout = join(TAURI, "target", "msix", "layout");
rmSync(layout, { recursive: true, force: true });
mkdirSync(join(layout, "Assets"), { recursive: true });
cpSync(exe, join(layout, "dzlauncher.exe"));
cpSync(join(TAURI, "steam_api64.dll"), join(layout, "steam_api64.dll"));
for (const f of ["StoreLogo.png", "Square44x44Logo.png", "Square150x150Logo.png"]) {
  cpSync(join(TAURI, "icons", f), join(layout, "Assets", f));
}

const manifest = `<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap uap3 rescap">
  <Identity Name="${xml(name)}" Publisher="${xml(publisher)}" Version="${msixVersion}" ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>DZServerList Launcher</DisplayName>
    <PublisherDisplayName>${xml(publisherName)}</PublisherDisplayName>
    <Logo>Assets\\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>
  <Resources>
    <Resource Language="en-us" />
    <Resource Language="de-de" />
  </Resources>
  <Applications>
    <Application Id="DZServerListLauncher" Executable="dzlauncher.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements
        DisplayName="DZServerList Launcher"
        Description="DayZ server browser and launcher"
        BackgroundColor="transparent"
        Square150x150Logo="Assets\\Square150x150Logo.png"
        Square44x44Logo="Assets\\Square44x44Logo.png" />
      <Extensions>
        <uap3:Extension Category="windows.protocol">
          <uap3:Protocol Name="dzserverlist" Parameters="&quot;%1&quot;">
            <uap:DisplayName>DZServerList Launcher</uap:DisplayName>
          </uap3:Protocol>
        </uap3:Extension>
      </Extensions>
    </Application>
  </Applications>
  <Capabilities>
    <Capability Name="internetClient" />
    <rescap:Capability Name="runFullTrust" />
  </Capabilities>
</Package>
`;
writeFileSync(join(layout, "AppxManifest.xml"), manifest, "utf8");

const outDir = join(ROOT, "release", version);
mkdirSync(outDir, { recursive: true });
const out = join(outDir, `DZServerList-Launcher_${version}_x64${test ? "_localtest" : ""}.msix`);
rmSync(out, { force: true });
execFileSync(findMakeAppx(), ["pack", "/d", layout, "/p", out, "/o"], { stdio: "inherit" });
console.log(`\nMSIX: ${out}`);
