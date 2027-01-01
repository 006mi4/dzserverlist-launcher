# DZServerList Launcher

A free, open source DayZ launcher for Windows, built with Rust, Tauri 2 and React. It shows the full DayZ server list together with the servers listed on [dzserverlist.com](https://dzserverlist.com), loads the mods a server needs and starts the game.

**Download:** [dzserverlist.com/download](https://dzserverlist.com/en/download) or from the [releases on GitHub](https://github.com/006mi4/dzserverlist-launcher/releases/latest). It is the same file, so you can compare the SHA-256 checksum.

![Server list with votes, banners and favorites](docs/screenshots/servers.webp)

## Features

- Full DayZ server list from your running Steam client, no API key needed.
- Servers from dzserverlist.com with banner, votes, description, Discord and player history.
- Search, sorting and filters (1PP, 3PP, free slots, no password and more), also by mod. Favorites are always on top, and you can hide servers.
- Join links: `dzserverlist.com/join/IP:QueryPort` opens the launcher on that server. Nothing starts before you click.
- Server details: players, queue, ping, in-game time, version and the complete mod list with download sizes.
- One click to play: subscribes to missing mods on Steam, downloads them and starts DayZ through BattlEye on the server.
- Finds damaged mods and loads them again, and removes mods you no longer need.
- Tells you when a full server has a free slot.
- Warns you when a server runs another DayZ version, and supports DayZ Experimental.
- Remembers server passwords if you want, in the Windows Credential Manager.
- History with your last visit, and playtime per server, counted to the second.
- Keeps counting playtime from the tray after you close the window. You can turn this off in the settings.
- Ten languages.

## Screenshots

**Server details** with mod download and player history

![Server details with mods and player history](docs/screenshots/details.webp)

**History** with your last visit and playtime

![History with playtime per server](docs/screenshots/history.webp)

**Friends** who are playing right now, ready to join

![Steam friends in DayZ](docs/screenshots/friends.webp)

Names of players and friends in the screenshots are made up, and so is the playtime.

## Requirements

- Windows 10 or 11 with Steam running and DayZ in your library.
- To build: Rust (stable, MSVC), Node.js 20 or newer, Visual Studio Build Tools.

## Build

```
npm install
npm run tauri dev                      # development
npm run tauri build -- --no-bundle     # dzlauncher.exe in src-tauri/target/release
npm run typecheck
node scripts/i18n-check.mjs            # translations
npm test                               # rule for implausible player counts (Node.js 24)
cd src-tauri && cargo test --lib       # unit tests
```

`steam_api64.dll` is not part of this repository. The build copies it from the `steamworks-sys` crate.

Official installers and updates are signed. The launcher only installs an update that carries this signature, and the private key is not part of this repository. Without that key `npm run tauri build` stops when it signs the installer, so use `--no-bundle` for your own builds.

## How it is organised

- `src-tauri/src/steam.rs`: Steamworks thread (server list, ping, rules, workshop).
- `src-tauri/src/a2s.rs`, `dayz_rules.rs`: server queries and the DayZ mod list inside them.
- `src-tauri/src/dayz.rs`: finds DayZ, links mods, start parameters.
- `src-tauri/src/mods.rs`: mod lists of the servers, mod sizes, finding and repairing damaged mods.
- `src-tauri/src/link.rs`: join links.
- `src-tauri/src/icmp.rs`: real ping for servers whose queries are answered by a proxy.
- `src-tauri/src/slots.rs`, `passwords.rs`: free slot alert, saved passwords.
- `src-tauri/src/game.rs`: detects from the DayZ process and log whether and where you play.
- `src-tauri/src/playtime.rs`: playtime.
- `src-tauri/src/instance.rs`, `background.rs`: main process, window and tray.
- `src-tauri/src/listing.rs`, `account.rs`: dzserverlist.com.
- `src-tauri/src/update.rs`: signed self-update.
- `src/plausible.ts`: which servers report made-up player counts. They do not count towards the total and rank last.
- `src/`: user interface (React). Texts are written in German and translated in `src/locales`.

The launcher signs in to Steam as DayZ (app ID 221100), because only then it may query the DayZ server list and load workshop mods. Steam therefore shows "playing DayZ" while the window is open. Only the window process connects to Steam. The main process starts the window, waits for it, and keeps counting playtime from the tray once the window is closed.

## Privacy

- Settings, favorites, history and playtime stay on your computer in `%APPDATA%\com.dzserverlist.launcher`.
- The launcher loads the server list, banners, player history and updates from dzserverlist.com, and queries game servers directly.
- Connecting an account on dzserverlist.com is optional. Only then the launcher sends your computer name (so you recognise the connection) and the server you are playing on (so your friends can see it, you can hide it). The login token is stored in the Windows Credential Manager.

## License

The source code is available under the [MIT License](LICENSE).

The license does not cover the names and logos of DZServerList. The map pictures in `public/maps` show DayZ terrains and belong to their respective owners, as do the server banners in the screenshots. This is a community project and is not affiliated with Bohemia Interactive or Valve. DayZ is a trademark of Bohemia Interactive, Steam is a trademark of Valve Corporation.
