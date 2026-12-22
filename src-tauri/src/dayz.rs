//! DayZ-Installation finden, Mods einbinden und das Spiel starten.
//!
//! Vorbild ist der offizielle DayZ Launcher: Workshop-Mods werden als
//! NTFS-Verknüpfung (Junction) in `DayZ\!Workshop\@Name` eingehängt und mit
//! vollen Pfaden über `-mod=` geladen. Gestartet wird über BattlEye:
//! `DayZ_BE.exe 0 1 1 -exe DayZ_x64.exe "-mod=…" -connect=IP:Port:QueryPort`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::dayz_rules::ModRef;

/// Sucht DayZ in allen Steam-Bibliotheken (Fallback, falls Steam selbst
/// keinen Pfad liefert).
pub fn find_dayz_dir() -> Option<PathBuf> {
    let steam = steam_root()?;
    let vdf = fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).ok()?;
    let mut libs = vec![steam.clone()];
    for line in vdf.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("\"path\"") {
            let p = rest.trim().trim_matches('"').replace("\\\\", "\\");
            libs.push(PathBuf::from(p));
        }
    }
    libs.into_iter()
        .map(|l| l.join("steamapps").join("common").join("DayZ"))
        .find(|d| d.join("DayZ_x64.exe").is_file())
}

fn steam_root() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam").ok()?;
    let p: String = key.get_value("SteamPath").ok()?;
    Some(PathBuf::from(p.replace('/', "\\")))
}

/// Ordnernamen für die Verknüpfung: Name des Mods ohne verbotene Zeichen.
fn link_name(m: &ModRef) -> String {
    let clean: String = m
        .name
        .chars()
        .map(|c| if "<>:\"/\\|?*;".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_end_matches('.').to_string();
    if clean.is_empty() {
        format!("@{}", m.workshop_id)
    } else {
        format!("@{clean}")
    }
}

/// Hängt alle Mods unter `DayZ\!Workshop` ein und gibt die Pfade für `-mod=`
/// zurück. Bestehende Verknüpfungen auf denselben Workshop-Ordner (z. B. vom
/// offiziellen Launcher) werden weiterverwendet.
pub fn link_mods(
    dayz_dir: &Path,
    mods: &[ModRef],
    folders: &HashMap<u64, PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    let ws = dayz_dir.join("!Workshop");
    fs::create_dir_all(&ws).map_err(|e| crate::msg("!Workshop anlegen: {0}", &[&e]))?;

    // Vorhandene Verknüpfungen: Ziel → Pfad
    let mut existing: HashMap<PathBuf, PathBuf> = HashMap::new();
    if let Ok(rd) = fs::read_dir(&ws) {
        for e in rd.flatten() {
            let p = e.path();
            if let Ok(t) = junction::get_target(&p) {
                existing.insert(normalize(&t), p);
            }
        }
    }

    let mut out = Vec::with_capacity(mods.len());
    for m in mods {
        let target = folders
            .get(&m.workshop_id)
            .ok_or_else(|| crate::msg("Mod {0} ({1}) ist nicht installiert", &[&m.name, &m.workshop_id]))?;
        if let Some(p) = existing.get(&normalize(target)) {
            out.push(p.clone());
            continue;
        }
        let mut link = ws.join(link_name(m));
        if link.exists() || junction::exists(&link).unwrap_or(false) {
            // Gleicher Name, anderes Ziel: eigenen Namen mit ID wählen.
            link = ws.join(format!("{}-{}", link_name(m), m.workshop_id));
            if junction::exists(&link).unwrap_or(false) {
                let _ = junction::delete(&link);
                let _ = fs::remove_dir(&link);
            }
        }
        junction::create(target, &link)
            .map_err(|e| crate::msg("Verknüpfung für {0} anlegen: {1}", &[&m.name, &e]))?;
        existing.insert(normalize(target), link.clone());
        out.push(link);
    }
    Ok(out)
}

fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix("\\\\?\\").unwrap_or(&s).to_string();
    PathBuf::from(s.trim_end_matches('\\').to_lowercase())
}

/// Ein Ordner ist ein DayZ-Ordner, wenn das Spiel darin liegt.
pub fn is_dayz_dir(dir: &Path) -> bool {
    dir.join("DayZ_x64.exe").is_file()
}

pub struct LaunchArgs<'a> {
    pub ip: &'a str,
    pub game_port: u16,
    pub query_port: u16,
    pub mod_paths: &'a [PathBuf],
    pub profile_name: Option<&'a str>,
    pub password: Option<&'a str>,
    /// Parameter der Schalter, z. B. "-nosplash"
    pub flags: &'a [&'a str],
    /// Eigene Parameter, je Eintrag einer (mehrere mit Leerzeichen erlaubt)
    pub custom: &'a [String],
    pub skip_battleye: bool,
}

pub fn build_args(a: &LaunchArgs) -> Vec<String> {
    let mut args: Vec<String> = if a.skip_battleye {
        Vec::new()
    } else {
        vec!["0".into(), "1".into(), "1".into(), "-exe".into(), "DayZ_x64.exe".into()]
    };
    if !a.mod_paths.is_empty() {
        let list: Vec<String> = a.mod_paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        args.push(format!("-mod={}", list.join(";")));
    }
    args.push(format!("-connect={}:{}:{}", a.ip, a.game_port, a.query_port));
    if let Some(n) = a.profile_name.filter(|n| !n.trim().is_empty()) {
        args.push(format!("-name={}", n.trim()));
    }
    if let Some(p) = a.password.filter(|p| !p.is_empty()) {
        args.push(format!("-password={p}"));
    }
    for f in a.flags {
        if !args.iter().any(|x| x.eq_ignore_ascii_case(f)) {
            args.push((*f).to_string());
        }
    }
    for c in a.custom {
        args.extend(c.split_whitespace().map(str::to_string));
    }
    args
}

/// Startet DayZ über BattlEye (DayZ_BE.exe) oder, mit `skip_battleye`,
/// DayZ_x64.exe direkt. `as_admin` fragt Windows nach Administratorrechten.
pub fn launch(dayz_dir: &Path, args: &[String], skip_battleye: bool, as_admin: bool) -> Result<(), String> {
    let exe = dayz_dir.join(if skip_battleye { "DayZ_x64.exe" } else { "DayZ_BE.exe" });
    if !exe.is_file() {
        return Err(crate::msg("{0} fehlt", &[&exe.display()]));
    }
    if as_admin {
        return run_elevated(&exe, args, dayz_dir);
    }
    Command::new(&exe)
        .args(args)
        .current_dir(dayz_dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| crate::msg("DayZ starten: {0}", &[&e]))
}

/// Windows-Kommandozeile: Argumente mit Leerzeichen in Anführungszeichen.
fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|a| if a.contains(' ') || a.is_empty() { format!("\"{}\"", a.replace('"', "")) } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(windows)]
fn run_elevated(exe: &Path, args: &[String], dir: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(hwnd: isize, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let op = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let params = wide(command_line(args).as_ref());
    let wd = wide(dir.as_os_str());
    // SW_SHOWNORMAL = 1; Rückgabe > 32 heißt Erfolg
    let r = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), wd.as_ptr(), 1) };
    if r > 32 {
        Ok(())
    } else if r == 5 {
        Err(crate::msg("Start als Administrator abgelehnt", &[]))
    } else {
        Err(crate::msg("DayZ als Administrator starten fehlgeschlagen (Fehler {0})", &[&r]))
    }
}

#[cfg(not(windows))]
fn run_elevated(_: &Path, _: &[String], _: &Path) -> Result<(), String> {
    Err(crate::msg("Nur unter Windows", &[]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_like_official_launcher() {
        let mods = vec![PathBuf::from(r"E:\DayZ\!Workshop\@CF"), PathBuf::from(r"E:\DayZ\!Workshop\@VPP")];
        let a = build_args(&LaunchArgs {
            ip: "1.2.3.4",
            game_port: 2302,
            query_port: 27016,
            mod_paths: &mods,
            profile_name: Some("Survivor"),
            password: None,
            flags: &["-nosplash", "-window"],
            custom: &["-skipIntro".to_string(), "-cpuCount=4 -exThreads=7".to_string()],
            skip_battleye: false,
        });
        assert_eq!(
            a,
            vec![
                "0", "1", "1", "-exe", "DayZ_x64.exe",
                r"-mod=E:\DayZ\!Workshop\@CF;E:\DayZ\!Workshop\@VPP",
                "-connect=1.2.3.4:2302:27016", "-name=Survivor", "-nosplash", "-window",
                "-skipIntro", "-cpuCount=4", "-exThreads=7"
            ]
        );
    }

    #[test]
    fn skip_battleye_and_quoting() {
        let mods = vec![PathBuf::from(r"E:\DayZ\!Workshop\@Dabs Framework")];
        let a = build_args(&LaunchArgs {
            ip: "1.2.3.4",
            game_port: 2302,
            query_port: 27016,
            mod_paths: &mods,
            profile_name: None,
            password: None,
            flags: &[],
            custom: &[],
            skip_battleye: true,
        });
        assert_eq!(a[0], r"-mod=E:\DayZ\!Workshop\@Dabs Framework");
        assert_eq!(command_line(&a), r#""-mod=E:\DayZ\!Workshop\@Dabs Framework" -connect=1.2.3.4:2302:27016"#);
    }

    #[test]
    fn link_names() {
        let m = ModRef { workshop_id: 5, name: "Mod: A/B?".into() };
        assert_eq!(link_name(&m), "@Mod_ A_B_");
        let e = ModRef { workshop_id: 7, name: "  ".into() };
        assert_eq!(link_name(&e), "@7");
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Gegen die echte Installation: cargo test dayz::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reuses_existing_links() {
        let dir = find_dayz_dir().expect("DayZ nicht gefunden");
        let ws = dir.join("!Workshop");
        let before = fs::read_dir(&ws).unwrap().count();
        let content = dir.parent().unwrap().parent().unwrap().join("workshop").join("content").join("221100");
        let mods = vec![
            ModRef { workshop_id: 1559212036, name: "Community Framework".into() },
            ModRef { workshop_id: 1564026768, name: "Community Online Tools".into() },
            ModRef { workshop_id: 2545327648, name: "Dabs Framework".into() },
        ];
        let folders = mods.iter().map(|m| (m.workshop_id, content.join(m.workshop_id.to_string()))).collect();
        let paths = link_mods(&dir, &mods, &folders).unwrap();
        for p in &paths {
            println!("{}", p.display());
            assert!(p.join("addons").is_dir(), "{} zeigt nicht auf einen Mod", p.display());
        }
        let after = fs::read_dir(&ws).unwrap().count();
        println!("!Workshop Einträge: vorher {before}, nachher {after}");
        assert_eq!(before, after);
        println!("{:?}", build_args(&LaunchArgs { ip: "203.0.113.7", game_port: 2302, query_port: 27016, mod_paths: &paths, profile_name: None, password: None, flags: &[], custom: &[], skip_battleye: false }));
    }
}
