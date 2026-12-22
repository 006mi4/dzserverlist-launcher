//! Konto auf dzserverlist.com: Kopplung per Einmal-Code, Freunde und
//! Spielstatus. Der Launcher kennt nur seinen eigenen Schlüssel (account.json
//! im App-Ordner); Passwörter oder Discord-Daten sieht er nie.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// Nur in der Entwicklerversion lässt sich der Server umstellen
/// (DZ_API_BASE=http://localhost:3030); der Installer spricht immer mit
/// dzserverlist.com, damit kein Schlüssel woanders landet.
pub fn base() -> String {
    #[cfg(debug_assertions)]
    if let Ok(b) = std::env::var("DZ_API_BASE") {
        return b;
    }
    crate::listing::SITE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Saved {
    token: Option<String>,
}

pub struct Account {
    path: PathBuf,
    token: Mutex<Option<String>>,
    /// Laufende Kopplung: wird bei Abbruch oder neuer Kopplung erhöht
    pub link_gen: std::sync::atomic::AtomicU64,
}

pub enum ApiError {
    /// Schlüssel ungültig oder widerrufen: der Launcher ist abgemeldet
    Unauthorized,
    Other(String),
}

impl From<ApiError> for String {
    fn from(e: ApiError) -> String {
        match e {
            ApiError::Unauthorized => crate::msg("Abgemeldet. Bitte verbinde den Launcher neu.", &[]),
            ApiError::Other(s) => s,
        }
    }
}

fn client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .user_agent(concat!("DZServerListLauncher/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| ApiError::Other(e.to_string()))
}

/// Der Schlüssel liegt in der Windows-Anmeldeinformationsverwaltung
/// (verschlüsselt an das Windows-Konto gebunden), nicht als Klartext in einer
/// Datei. Installer und Entwicklerversion haben getrennte Einträge, damit ein
/// Testlauf nie die echte Anmeldung überschreibt oder löscht.
const VAULT_SERVICE: &str = "DZServerList Launcher";

fn vault_user() -> String {
    if cfg!(debug_assertions) {
        format!("dev:{}", base())
    } else {
        "account".to_string()
    }
}

fn vault() -> Option<keyring::Entry> {
    keyring::Entry::new(VAULT_SERVICE, &vault_user()).ok()
}

impl Account {
    pub fn load(dir: &std::path::Path) -> Self {
        let path = dir.join("account.json");
        let mut token = vault().and_then(|e| e.get_password().ok()).filter(|t| !t.is_empty());
        // Alte Versionen speicherten den Schlüssel in account.json: einmal in den
        // Tresor umziehen und die Datei leeren. Die Entwicklerversion übernimmt nichts.
        let saved: Saved = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if let Some(old) = saved.token.filter(|t| !t.is_empty()) {
            if token.is_none() && !cfg!(debug_assertions) {
                if vault().map(|e| e.set_password(&old).is_ok()).unwrap_or(false) {
                    token = Some(old);
                    let _ = std::fs::write(&path, b"{}");
                } else {
                    // Kein Tresor verfügbar: weiter mit der Datei
                    token = Some(old);
                }
            }
        }
        Self { path, token: Mutex::new(token), link_gen: Default::default() }
    }

    pub fn linked(&self) -> bool {
        self.token.lock().map(|t| t.is_some()).unwrap_or(false)
    }

    pub fn set_token(&self, token: Option<String>) {
        if let Ok(mut t) = self.token.lock() {
            *t = token.clone();
        }
        let stored = match (&token, vault()) {
            (Some(t), Some(e)) => e.set_password(t).is_ok(),
            (None, Some(e)) => {
                let _ = e.delete_credential();
                true
            }
            _ => false,
        };
        // Datei nur noch als Notlösung, wenn der Tresor nicht geht
        let file_token = if stored { None } else { token };
        if cfg!(debug_assertions) && file_token.is_none() {
            return;
        }
        let json = serde_json::to_vec(&Saved { token: file_token }).unwrap_or_default();
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    /// POST an /api/launcher/v1/<path> mit dem eigenen Schlüssel.
    pub async fn call(&self, path: &str, body: Value) -> Result<Value, ApiError> {
        let token = self.token.lock().ok().and_then(|t| t.clone()).ok_or(ApiError::Unauthorized)?;
        let res = client()?
            .post(format!("{}/api/launcher/v1/{path}", base()))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .map_err(|e| ApiError::Other(crate::msg("dzserverlist.com nicht erreichbar: {0}", &[&e])))?;
        let status = res.status();
        let v: Value = res.json().await.unwrap_or(Value::Null);
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.set_token(None);
            return Err(ApiError::Unauthorized);
        }
        if !status.is_success() {
            let code = v.get("error").and_then(Value::as_str).unwrap_or("error");
            return Err(ApiError::Other(match code {
                "rate_limited" => crate::msg("Zu viele Anfragen, versuch es gleich noch einmal.", &[]),
                "bad_code" => crate::msg("Das ist kein gültiger Freundescode.", &[]),
                "not_found" => crate::msg("Diese Anfrage gibt es nicht mehr.", &[]),
                other => crate::msg("dzserverlist.com: {0} ({1})", &[&other, &status]),
            }));
        }
        Ok(v)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

pub async fn link_start(machine: &str) -> Result<LinkStart, String> {
    let res = client()
        .map_err(String::from)?
        .post(format!("{}/api/launcher/v1/link/start", base()))
        .json(&json!({ "name": machine }))
        .send()
        .await
        .map_err(|e| crate::msg("dzserverlist.com nicht erreichbar: {0}", &[&e]))?;
    if !res.status().is_success() {
        return Err(crate::msg("dzserverlist.com antwortet mit {0}", &[&res.status()]));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// pending, approved (mit Schlüssel und Kontoname), denied oder expired
pub async fn link_poll(device_code: &str) -> Result<(String, Option<String>, Option<String>), String> {
    let res = client()
        .map_err(String::from)?
        .post(format!("{}/api/launcher/v1/link/poll", base()))
        .json(&json!({ "deviceCode": device_code }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let v: Value = res.json().await.map_err(|e| e.to_string())?;
    let status = v.get("status").and_then(Value::as_str).unwrap_or("pending").to_string();
    let token = v.get("token").and_then(Value::as_str).map(str::to_string);
    let account = v.get("account").and_then(Value::as_str).map(str::to_string);
    Ok((status, token, account))
}

#[cfg(test)]
mod vault_tests {
    /// Schreibt, liest und löscht einen Testeintrag im Windows-Tresor.
    #[test]
    fn vault_roundtrip() {
        let e = keyring::Entry::new("DZServerList Launcher Test", "roundtrip").unwrap();
        e.set_password("tok_123").unwrap();
        let e2 = keyring::Entry::new("DZServerList Launcher Test", "roundtrip").unwrap();
        assert_eq!(e2.get_password().unwrap(), "tok_123");
        e2.delete_credential().unwrap();
        assert!(e.get_password().is_err());
    }
}
