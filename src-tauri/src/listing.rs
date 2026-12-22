//! Daten von dzserverlist.com: eingetragene Server mit Banner, Votes und
//! Beschreibung. Die Steam-Liste kennt das alles nicht; der Launcher legt es
//! über die Adresse (IP + Query-Port) auf die Live-Daten.

use serde::{Deserialize, Serialize};

pub const SITE: &str = "https://dzserverlist.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub ip: Option<String>,
    pub game_port: Option<u32>,
    pub query_port: Option<u32>,
    pub votes30: u32,
    pub banner: Option<String>,
    pub tags: Vec<String>,
    pub description: String,
    pub discord: Option<String>,
    pub website: Option<String>,
    pub rewards: bool,
    pub claimed: bool,
    /// Per Code im Servernamen bestätigter Inhaber
    #[serde(default)]
    pub verified: bool,
    /// Nur mit Supporter-Abo: längerer Anzeigename und Logo
    #[serde(default)]
    pub long_name: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    /// Gesponsert; sponsor_rank ist die frisch geloste Reihenfolge (1 = zuerst)
    #[serde(default)]
    pub sponsored: bool,
    #[serde(default)]
    pub sponsor_rank: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Response {
    servers: Vec<Listed>,
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("DZServerListLauncher/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

/// Spielerverlauf eines eingetragenen Servers, unverändert für die Oberfläche
#[tauri::command]
pub async fn player_history(id: String, range: String) -> Result<serde_json::Value, String> {
    let mut site = SITE.to_string();
    // Entwicklerversion: gegen eine lokale Webseite prüfen
    if cfg!(debug_assertions) {
        site = std::env::var("DZ_SITE").unwrap_or(site);
    }
    let mut url = reqwest::Url::parse(&site).map_err(|e| e.to_string())?;
    url.path_segments_mut().map_err(|_| String::from("URL"))?.extend(["api", "serverlist", &id, "history"]);
    url.query_pairs_mut().append_pair("range", &range);
    let res = client()?.get(url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(crate::msg("dzserverlist.com antwortet mit {0}", &[&res.status()]));
    }
    res.json().await.map_err(|e| e.to_string())
}

pub async fn fetch() -> Result<Vec<Listed>, String> {
    let res = client()?
        .get(format!("{SITE}/api/launcher/listed"))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(crate::msg("dzserverlist.com antwortet mit {0}", &[&res.status()]));
    }
    #[allow(unused_mut)]
    let mut body: Response = res.json().await.map_err(|e| e.to_string())?;
    // Nur in der Entwicklerversion: DZ_FAKE_SPONSOR=n macht die n Server mit den
    // meisten Votes (z. B. 200 für alle) zu gesponserten Supporter-Servern (mit Logo und langem
    // Namen), um die Anzeige ohne echtes Abo zu prüfen.
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("DZ_FAKE_SPONSOR").ok().and_then(|v| v.parse::<usize>().ok()) {
        let logo = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'%3E%3Crect width='64' height='64' fill='%231b1f24'/%3E%3Ccircle cx='32' cy='32' r='22' fill='%23e5383b'/%3E%3Ctext x='32' y='39' font-size='18' text-anchor='middle' fill='white' font-family='Arial' font-weight='bold'%3ETS%3C/text%3E%3C/svg%3E";
        let mut idx: Vec<usize> = (0..body.servers.len()).filter(|&i| body.servers[i].ip.is_some()).collect();
        idx.sort_by_key(|&i| std::cmp::Reverse(body.servers[i].votes30));
        for (rank, &i) in idx.iter().take(n).enumerate() {
            let l = &mut body.servers[i];
            l.sponsored = true;
            l.sponsor_rank = Some(rank as u32 + 1);
            l.verified = true;
            l.long_name = Some(format!("{} | Testname mit Supporter-Abo, bis 120 Zeichen lang", l.name));
            l.logo = Some(logo.to_string());
        }
    }
    Ok(body.servers)
}
