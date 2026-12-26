use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub pinned_ports: Vec<u16>,
    pub dev_roots: Vec<String>,
    pub aliases: BTreeMap<String, String>,
    pub show_system: bool,
    pub auto_refresh_secs: u64,
    #[serde(default)]
    pub confirm_kill: bool,
    #[serde(default)]
    pub notify_port_changes: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            pinned_ports: vec![3000, 3001, 4200, 4717, 5000, 5173, 5174, 5432, 6379, 8000, 8080, 8787],
            dev_roots: vec![r"E:\Projects".to_string()],
            aliases: BTreeMap::new(),
            show_system: false,
            auto_refresh_secs: 3,
            confirm_kill: false,
            notify_port_changes: true,
        }
    }
}

impl AppConfig {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("port-killer").join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}
