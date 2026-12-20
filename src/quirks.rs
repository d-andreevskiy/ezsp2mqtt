use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::sync::{Mutex, OnceLock};

const DEFAULT_QUIRKS_YAML: &str = include_str!("../quirks.yaml");
const QUIRKS_PATH: &str = "/etc/zigbee_quirks.yaml";
const KNOWN_PATH: &str = "/etc/zigbee_known.yaml";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct QuirkRule {
    pub vendor: Option<String>,
    pub model: String,
    #[serde(rename = "type")]
    pub dev_type: String,
    pub name: String,
    pub endpoints: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct KnownDevice {
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred_type: Option<String>,
    pub endpoints: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color_temp_eps: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_nwk: Option<u16>,
}

static RULES: OnceLock<Vec<QuirkRule>> = OnceLock::new();
static KNOWN: OnceLock<Mutex<HashMap<String, KnownDevice>>> = OnceLock::new();

pub fn init() {
    let rules = load_rules();
    let _ = RULES.set(rules);

    let known = load_known();
    let _ = KNOWN.set(Mutex::new(known));
}

fn load_rules() -> Vec<QuirkRule> {
    if let Ok(text) = fs::read_to_string(QUIRKS_PATH) {
        if let Ok(parsed) = serde_yml::from_str::<Vec<QuirkRule>>(&text) {
            return parsed;
        }
    }
    let _ = fs::write(QUIRKS_PATH, DEFAULT_QUIRKS_YAML);
    serde_yml::from_str::<Vec<QuirkRule>>(DEFAULT_QUIRKS_YAML).unwrap_or_default()
}

fn load_known() -> HashMap<String, KnownDevice> {
    fs::read_to_string(KNOWN_PATH)
        .ok()
        .and_then(|t| serde_yml::from_str::<HashMap<String, KnownDevice>>(&t).ok())
        .unwrap_or_default()
}

fn save_known(map: &HashMap<String, KnownDevice>) {
    if let Ok(yaml) = serde_yml::to_string(map) {
        let tmp = format!("{}.tmp", KNOWN_PATH);
        if fs::write(&tmp, yaml).is_ok() {
            let _ = fs::rename(&tmp, KNOWN_PATH);
        }
    }
}

/// Сохраняет прочитанные из кластера 0x0000 vendor и model на диск
pub fn register_device_identity(mac_hex: &str, vendor: &str, model: &str) {
    let key = mac_hex.to_lowercase();
    let mutex = KNOWN.get_or_init(|| Mutex::new(load_known()));
    if let Ok(mut map) = mutex.lock() {
        let entry = map.entry(key).or_default();
        let mut changed = false;
        if !vendor.is_empty() && entry.vendor != vendor {
            entry.vendor = vendor.to_string();
            changed = true;
        }
        if !model.is_empty() && entry.model != model {
            entry.model = model.to_string();
            changed = true;
        }
        if changed {
            save_known(&map);
        }
    }
}

/// Возвращает (vendor, display_name, dev_type, forced_endpoints) по MAC-адресу
pub fn resolve_device(
    mac_hex: &str,
    fallback_is_sensor: bool,
) -> (String, String, String, Option<Vec<u8>>) {
    let key = mac_hex.to_lowercase();
    let known = KNOWN
        .get_or_init(|| Mutex::new(load_known()))
        .lock()
        .ok()
        .and_then(|m| m.get(&key).cloned());

    let Some(kd) = known else {
        return (
            "Zigbee".into(),
            if fallback_is_sensor {
                "Датчик (не опознан)".into()
            } else {
                "Неизвестное устройство".into()
            },
            if fallback_is_sensor {
                "sensor".into()
            } else {
                "unknown".into()
            },
            None,
        );
    };

    let rules = RULES.get_or_init(load_rules);
    for rule in rules {
        let vendor_ok = rule
            .vendor
            .as_ref()
            .map(|v| v.eq_ignore_ascii_case(&kd.vendor))
            .unwrap_or(true);
        let model_ok = kd.model.eq_ignore_ascii_case(&rule.model)
            || kd
                .model
                .to_lowercase()
                .starts_with(&rule.model.to_lowercase());

        if vendor_ok && model_ok {
            return (
                if kd.vendor.is_empty() {
                    "Zigbee".into()
                } else {
                    kd.vendor
                },
                rule.name.clone(),
                rule.dev_type.clone(),
                rule.endpoints.clone(),
            );
        }
    }

    let resolved_type = kd.inferred_type.clone().unwrap_or_else(|| {
        if fallback_is_sensor {
            "sensor".into()
        } else {
            "unknown".into()
        }
    });

    let resolved_name = if !kd.model.is_empty() {
        kd.model
    } else {
        match resolved_type.as_str() {
            "dimmer" => "Диммер Zigbee".into(),
            "light" => "Выключатель / Лампа".into(),
            "sensor" => "Датчик Zigbee".into(),
            _ => "Неизвестное устройство".into(),
        }
    };

    (
        if kd.vendor.is_empty() {
            "Zigbee".into()
        } else {
            kd.vendor
        },
        resolved_name,
        resolved_type,
        kd.endpoints,
    )
}

/// Сохраняет тип устройства и его эндпоинты, определённые по Simple_Desc_rsp (0x8004)
pub fn register_device_clusters(mac_hex: &str, dev_type: &str, eps: &[u8]) {
    let key = mac_hex.to_lowercase();
    let mutex = KNOWN.get_or_init(|| Mutex::new(load_known()));
    if let Ok(mut map) = mutex.lock() {
        let entry = map.entry(key).or_default();
        let mut changed = false;

        if entry.inferred_type.as_deref() != Some(dev_type) {
            entry.inferred_type = Some(dev_type.to_string());
            changed = true;
        }
        if !eps.is_empty() && entry.endpoints.as_deref() != Some(eps) {
            entry.endpoints = Some(eps.to_vec());
            changed = true;
        }
        if changed {
            save_known(&map);
        }
    }
}

pub fn register_endpoint_capabilities(mac_hex: &str, ep: u8, has_color_temp: bool) {
    let key = mac_hex.to_lowercase();
    let mutex = KNOWN.get_or_init(|| Mutex::new(load_known()));
    if let Ok(mut map) = mutex.lock() {
        let entry = map.entry(key).or_default();
        let mut changed = false;

        let eps = entry.endpoints.get_or_insert_with(Vec::new);
        if !eps.contains(&ep) {
            eps.push(ep);
            eps.sort_unstable();
            changed = true;
        }

        if has_color_temp && !entry.color_temp_eps.contains(&ep) {
            entry.color_temp_eps.push(ep);
            entry.color_temp_eps.sort_unstable();
            changed = true;
        }

        if changed {
            save_known(&map);
        }
    }
}

pub fn get_color_temp_eps(mac_hex: &str) -> Vec<u8> {
    let key = mac_hex.to_lowercase();
    KNOWN
        .get_or_init(|| Mutex::new(load_known()))
        .lock()
        .ok()
        .and_then(|m| m.get(&key).map(|kd| kd.color_temp_eps.clone()))
        .unwrap_or_default()
}

pub fn update_device_nwk(mac_hex: &str, nwk: u16) {
    if nwk == 0x0000 || nwk == 0xFFFF {
        return;
    }
    let key = mac_hex.to_lowercase();
    let mutex = KNOWN.get_or_init(|| Mutex::new(load_known()));
    if let Ok(mut map) = mutex.lock() {
        let entry = map.entry(key).or_default();
        if entry.last_nwk != Some(nwk) {
            entry.last_nwk = Some(nwk);
            save_known(&map);
        }
    }
}

pub fn get_all_known_nwk() -> Vec<([u8; 8], u16)> {
    let mutex = KNOWN.get_or_init(|| Mutex::new(load_known()));
    let mut out = Vec::new();
    if let Ok(map) = mutex.lock() {
        for (mac_str, kd) in map.iter() {
            if let (Some(mac), Some(nwk)) = (crate::utils::parse_eui64_hex(mac_str), kd.last_nwk) {
                out.push((mac, nwk));
            }
        }
    }
    out
}
