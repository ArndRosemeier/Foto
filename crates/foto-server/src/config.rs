//! Settings that belong to this computer, not to a library: which library is
//! open, the port, and the pairing secret phones carry in their link.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub library: PathBuf,
    pub port: u16,
    /// Secret in the phone link; anyone without it cannot upload.
    pub token: String,
}

impl Config {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Foto")
            .join("config.json")
    }

    pub fn default_library() -> PathBuf {
        dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Foto")
    }

    pub fn new_token() -> String {
        format!("{:024x}", rand::random::<u128>() & ((1u128 << 96) - 1))
    }

    /// Loads the saved config, or makes the first one.
    pub fn load_or_create(p: &Path) -> Result<Config> {
        if let Ok(text) = std::fs::read_to_string(p) {
            if let Ok(c) = serde_json::from_str::<Config>(&text) {
                return Ok(c);
            }
        }
        let c = Config {
            library: Self::default_library(),
            port: 47321,
            token: Self::new_token(),
        };
        c.save(p)?;
        Ok(c)
    }

    pub fn save(&self, p: &Path) -> Result<()> {
        std::fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }
}
