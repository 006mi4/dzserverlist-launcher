//! DayZ-spezifische Auswertung der Steam-Serverdaten.
//!
//! * `parse_keywords`: die Steam-"tags" eines DayZ-Servers
//!   ("battleye,no3rd,lqs0,etm4.000000,entm6.000000,privHive,shard015,15:47").
//! * `parse_mods`: DayZ versteckt seine Modliste als Binärblock in den
//!   A2S-Regeln. Der Block ist auf Regeln mit zwei Byte langen Schlüsseln
//!   verteilt (Byte 1 = laufende Nummer, Byte 2 = Anzahl der Teile) und so
//!   maskiert, dass er keine Null-Bytes enthält.

use serde::Serialize;

#[derive(Debug, Default, Clone, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Keywords {
    pub game_time: Option<String>,
    pub queue: Option<u32>,
    pub battleye: bool,
    pub first_person: bool,
    pub time_accel: Option<f32>,
    pub night_accel: Option<f32>,
    pub shard: Option<String>,
    pub private_hive: Option<bool>,
    pub external: bool,
    /// Lädt Mods. "external" heißt nur: kein offizieller Server. Geprüft am
    /// 01.01.2027 an 888 Servern: "mod" stimmte immer mit der Modliste überein.
    #[serde(default)]
    pub modded: bool,
}

pub fn parse_keywords(raw: &str) -> Keywords {
    let mut k = Keywords::default();
    for part in raw.split(',') {
        let p = part.trim();
        let lower = p.to_ascii_lowercase();
        if lower == "battleye" {
            k.battleye = true;
        } else if lower == "no3rd" {
            k.first_person = true;
        } else if lower == "external" {
            k.external = true;
        } else if lower == "mod" {
            k.modded = true;
        } else if let Some(n) = lower.strip_prefix("lqs").and_then(|s| s.parse().ok()) {
            k.queue = Some(n);
        } else if let Some(v) = lower.strip_prefix("entm") {
            k.night_accel = positive(v);
        } else if let Some(v) = lower.strip_prefix("etm") {
            k.time_accel = positive(v);
        } else if let Some(v) = lower.strip_prefix("shard") {
            if !v.is_empty() {
                k.shard = Some(v.to_string());
            }
        } else if lower == "privhive" {
            k.private_hive = Some(true);
        } else if lower == "publhive" || lower == "publichive" {
            k.private_hive = Some(false);
        } else if is_clock(p) {
            k.game_time = Some(p.to_string());
        }
    }
    k
}

fn positive(v: &str) -> Option<f32> {
    v.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

fn is_clock(p: &str) -> bool {
    let Some((h, m)) = p.split_once(':') else { return false };
    (1..=2).contains(&h.len())
        && m.len() == 2
        && h.bytes().all(|b| b.is_ascii_digit())
        && m.bytes().all(|b| b.is_ascii_digit())
}

/// "chernarusplus" → "Chernarus" (dieselbe Tabelle wie auf dzserverlist.com)
pub fn pretty_map(raw: &str) -> String {
    let v = raw.trim();
    let known = match v.to_ascii_lowercase().as_str() {
        "chernarusplus" | "chernarus" => "Chernarus",
        "enoch" | "livonia" => "Livonia",
        "sakhal" => "Sakhal",
        "nasdara" => "Nasdara",
        "namalsk" => "Namalsk",
        "deerisle" => "Deer Isle",
        "esseker" => "Esseker",
        "banov" => "Banov",
        "chiemsee" => "Chiemsee",
        "takistanplus" => "Takistan",
        "pnw" => "PNW",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    let mut c = v.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModRef {
    pub workshop_id: u64,
    pub name: String,
}

/// Setzt den Binärblock aus den Regeln zusammen und liest die Mods heraus.
pub fn parse_mods(rules: &[(Vec<u8>, Vec<u8>)]) -> Vec<ModRef> {
    let mut parts: Vec<(u8, &[u8])> = rules
        .iter()
        .filter(|(k, _)| k.len() == 2 && !k.iter().all(|b| b.is_ascii_alphanumeric()))
        .map(|(k, v)| (k[0], v.as_slice()))
        .collect();
    if parts.is_empty() {
        return Vec::new();
    }
    parts.sort_by_key(|(i, _)| *i);
    let mut blob = Vec::new();
    for (_, v) in parts {
        blob.extend_from_slice(v);
    }
    parse_mod_blob(&unescape(&blob)).unwrap_or_default()
}

/// 0x01 0x01 → 0x01, 0x01 0x02 → 0x00, 0x01 0x03 → 0xFF
fn unescape(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if src[i] == 0x01 && i + 1 < src.len() {
            out.push(match src[i + 1] {
                0x01 => 0x01,
                0x02 => 0x00,
                0x03 => 0xff,
                other => other,
            });
            i += 2;
        } else {
            out.push(src[i]);
            i += 1;
        }
    }
    out
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(s)
    }
    fn uint_le(&mut self, n: usize) -> Option<u64> {
        let s = self.take(n)?;
        Some(s.iter().rev().fold(0u64, |acc, b| (acc << 8) | *b as u64))
    }
}

fn parse_mod_blob(b: &[u8]) -> Option<Vec<ModRef>> {
    let mut r = Reader { b, p: 0 };
    let _protocol = r.u8()?;
    let _overflow = r.u8()?;
    let dlc_flags = r.u8()?;
    let _reserved = r.u8()?;
    // Pro gesetztem DLC-Bit folgt ein 4-Byte-Hash.
    for _ in 0..dlc_flags.count_ones() {
        r.take(4)?;
    }
    let count = r.u8()? as usize;
    let mut mods = Vec::with_capacity(count);
    for _ in 0..count {
        let _hash = r.take(4)?;
        let id_len = (r.u8()? & 0x0f) as usize;
        if id_len == 0 || id_len > 8 {
            return None;
        }
        let workshop_id = r.uint_le(id_len)?;
        let name_len = r.u8()? as usize;
        let name = String::from_utf8_lossy(r.take(name_len)?).into_owned();
        mods.push(ModRef { workshop_id, name });
    }
    Some(mods)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords() {
        let k = parse_keywords(
            "battleye,external,lqs3,etm4.000000,entm6.000000,no3rd,privHive,shard015,mod,15:47",
        );
        assert!(k.battleye && k.first_person && k.external && k.modded);
        assert!(!parse_keywords("battleye,external,lqs0").modded);
        assert_eq!(k.queue, Some(3));
        assert_eq!(k.time_accel, Some(4.0));
        assert_eq!(k.night_accel, Some(6.0));
        assert_eq!(k.shard.as_deref(), Some("015"));
        assert_eq!(k.private_hive, Some(true));
        assert_eq!(k.game_time.as_deref(), Some("15:47"));
    }

    #[test]
    fn mods_roundtrip() {
        // Ein Block mit zwei Mods, maskiert und auf zwei Regeln verteilt.
        let mut raw = vec![2u8, 0, 0, 0, 2];
        for (id, name) in [(1559212036u64, "CF"), (2291785308u64, "DayZ-Expansion-Core")] {
            raw.extend_from_slice(&[0xaa, 0x01, 0x00, 0xff]);
            raw.push(0x04);
            raw.extend_from_slice(&(id as u32).to_le_bytes());
            raw.push(name.len() as u8);
            raw.extend_from_slice(name.as_bytes());
        }
        let mut esc = Vec::new();
        for b in raw {
            match b {
                0x01 => esc.extend_from_slice(&[0x01, 0x01]),
                0x00 => esc.extend_from_slice(&[0x01, 0x02]),
                0xff => esc.extend_from_slice(&[0x01, 0x03]),
                o => esc.push(o),
            }
        }
        let (a, b) = esc.split_at(9);
        let rules = vec![
            (b"dedicated".to_vec(), b"1".to_vec()),
            (vec![2, 2], b.to_vec()),
            (vec![1, 2], a.to_vec()),
        ];
        let mods = parse_mods(&rules);
        assert_eq!(
            mods,
            vec![
                ModRef { workshop_id: 1559212036, name: "CF".into() },
                ModRef { workshop_id: 2291785308, name: "DayZ-Expansion-Core".into() },
            ]
        );
    }

    #[test]
    fn maps() {
        assert_eq!(pretty_map("chernarusplus"), "Chernarus");
        assert_eq!(pretty_map("enoch"), "Livonia");
        assert_eq!(pretty_map("melkart"), "Melkart");
    }
}
