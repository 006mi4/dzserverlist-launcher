//! Gemerkte Server-Passwörter in der Windows-Anmeldeinformationsverwaltung,
//! verschlüsselt an das Windows-Konto gebunden. Die Oberfläche bekommt ein
//! gespeichertes Passwort nie zu sehen, nur die Info, dass es eines gibt.

/// Derselbe Dienstname wie beim Konto (account.rs), eigener Eintrag je Server
fn entry(key: &str) -> Option<keyring::Entry> {
    let dev = if cfg!(debug_assertions) { "dev:" } else { "" };
    keyring::Entry::new("DZServerList Launcher", &format!("{dev}server:{key}")).ok()
}

pub fn get(key: &str) -> Option<String> {
    entry(key)?.get_password().ok().filter(|p| !p.is_empty())
}

pub fn set(key: &str, password: &str) -> bool {
    entry(key).is_some_and(|e| e.set_password(password).is_ok())
}

pub fn forget(key: &str) {
    if let Some(e) = entry(key) {
        let _ = e.delete_credential();
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn vault_roundtrip() {
        let key = format!("192.0.2.1:{}", std::process::id() % 60000 + 1);
        assert_eq!(super::get(&key), None);
        assert!(super::set(&key, "geheim ä 123"));
        assert_eq!(super::get(&key).as_deref(), Some("geheim ä 123"));
        super::forget(&key);
        assert_eq!(super::get(&key), None);
    }
}
