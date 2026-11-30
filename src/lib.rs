//! SigmaOS mkinitcpio — initramfs generation with hooks.
//!
//! Generates initramfs images with modular hooks, similar to Arch Linux's
//! mkinitcpio. Manages hook lists, compression, kernel version, and presets.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MkinitcpioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Hook not found: {0}")]
    HookNotFound(String),
    #[error("Preset not found: {0}")]
    PresetNotFound(String),
}

/// Compression type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Compression {
    Gzip,
    Bzip2,
    Xz,
    Lzma,
    Lzop,
    Zstd,
    None,
}

/// Hook type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum HookType {
    Early,
    PreInstall,
    Install,
    PostInstall,
    Cleanup,
}

/// Hook configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hook {
    /// Hook ID.
    pub id: String,
    /// Hook name.
    pub name: String,
    /// Hook type.
    pub kind: HookType,
    /// Hook script path.
    pub script_path: PathBuf,
    /// Enabled.
    pub enabled: bool,
    /// Dependencies.
    pub dependencies: Vec<String>,
}

/// Initramfs preset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    /// Preset ID.
    pub id: String,
    /// Preset name.
    pub name: String,
    /// Kernel version.
    pub kernel_version: String,
    /// Hooks to include.
    pub hooks: Vec<String>,
    /// Compression type.
    pub compression: Compression,
    /// Output path.
    pub output_path: PathBuf,
    /// Config file.
    pub config_file: PathBuf,
}

/// Mkinitcpio manager state.
pub struct MkinitcpioManager {
    /// Available hooks.
    pub hooks: HashMap<String, Hook>,
    /// Presets.
    pub presets: HashMap<String, Preset>,
    /// Default hooks.
    pub default_hooks: Vec<String>,
    /// State file path.
    pub state_path: PathBuf,
}

impl MkinitcpioManager {
    pub fn new(state_path: PathBuf) -> Result<Self, MkinitcpioError> {
        let mut hooks = HashMap::new();
        let mut presets = HashMap::new();
        let mut default_hooks = vec![
            "base".to_string(),
            "udev".to_string(),
            "autodetect".to_string(),
            "modconf".to_string(),
            "block".to_string(),
            "filesystems".to_string(),
            "keyboard".to_string(),
            "keymap".to_string(),
            "consolefont".to_string(),
        ];

        if state_path.exists() {
            #[derive(Deserialize)]
            struct Persist {
                hooks: Vec<Hook>,
                presets: Vec<Preset>,
                default_hooks: Vec<String>,
            }
            let content = fs::read_to_string(&state_path)?;
            if let Ok(p) = serde_json::from_str::<Persist>(&content) {
                for h in p.hooks { hooks.insert(h.id.clone(), h); }
                for pr in p.presets { presets.insert(pr.id.clone(), pr); }
                default_hooks = p.default_hooks;
            }
        }

        Ok(Self { hooks, presets, default_hooks, state_path })
    }

    pub fn save(&self) -> Result<(), MkinitcpioError> {
        #[derive(Serialize)]
        struct Persist<'a> {
            hooks: Vec<&'a Hook>,
            presets: Vec<&'a Preset>,
            default_hooks: &'a [String],
        }
        if let Some(parent) = self.state_path.parent() { fs::create_dir_all(parent)?; }
        let p = Persist { hooks: self.hooks.values().collect(), presets: self.presets.values().collect(), default_hooks: &self.default_hooks };
        fs::write(&self.state_path, serde_json::to_string_pretty(&p)?)?;
        Ok(())
    }

    pub fn add_hook(&mut self, hook: Hook) {
        self.hooks.insert(hook.id.clone(), hook);
    }

    pub fn remove_hook(&mut self, id: &str) -> Result<(), MkinitcpioError> {
        self.hooks.remove(id).ok_or_else(|| MkinitcpioError::HookNotFound(id.to_string()))?;
        Ok(())
    }

    pub fn add_preset(&mut self, preset: Preset) {
        self.presets.insert(preset.id.clone(), preset);
    }

    pub fn remove_preset(&mut self, id: &str) -> Result<(), MkinitcpioError> {
        self.presets.remove(id).ok_or_else(|| MkinitcpioError::PresetNotFound(id.to_string()))?;
        Ok(())
    }

    pub fn get_hook(&self, id: &str) -> Option<&Hook> {
        self.hooks.get(id)
    }

    pub fn get_preset(&self, id: &str) -> Option<&Preset> {
        self.presets.get(id)
    }

    pub fn hooks_by_type(&self, kind: &HookType) -> Vec<&Hook> {
        self.hooks.values().filter(|h| &h.kind == kind).collect()
    }

    pub fn enabled_hooks(&self) -> Vec<&Hook> {
        self.hooks.values().filter(|h| h.enabled).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_manager_creation() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("mkinitcpio.json");
        let mgr = MkinitcpioManager::new(path).unwrap();
        assert_eq!(mgr.hooks.len(), 0);
    }

    #[test]
    fn test_add_hook() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("mkinitcpio.json");
        let mut mgr = MkinitcpioManager::new(path).unwrap();
        let hook = Hook {
            id: "base".to_string(),
            name: "Base".to_string(),
            kind: HookType::Install,
            script_path: PathBuf::from("/usr/lib/initcpio/hooks/base"),
            enabled: true,
            dependencies: vec![],
        };
        mgr.add_hook(hook);
        assert_eq!(mgr.hooks.len(), 1);
    }

    #[test]
    fn test_add_preset() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("mkinitcpio.json");
        let mut mgr = MkinitcpioManager::new(path).unwrap();
        let preset = Preset {
            id: "default".to_string(),
            name: "Default".to_string(),
            kernel_version: "6.0.0".to_string(),
            hooks: vec!["base".to_string(), "udev".to_string()],
            compression: Compression::Zstd,
            output_path: PathBuf::from("/boot/initramfs-linux.img"),
            config_file: PathBuf::from("/etc/mkinitcpio.conf"),
        };
        mgr.add_preset(preset);
        assert_eq!(mgr.presets.len(), 1);
    }

    #[test]
    fn test_hooks_by_type() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("mkinitcpio.json");
        let mut mgr = MkinitcpioManager::new(path).unwrap();
        mgr.add_hook(Hook {
            id: "base".to_string(),
            name: "Base".to_string(),
            kind: HookType::Install,
            script_path: PathBuf::from("/usr/lib/initcpio/hooks/base"),
            enabled: true,
            dependencies: vec![],
        });
        assert_eq!(mgr.hooks_by_type(&HookType::Install).len(), 1);
    }

    #[test]
    fn test_persistence() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("mkinitcpio.json");
        let mut mgr = MkinitcpioManager::new(path.clone()).unwrap();
        mgr.add_hook(Hook {
            id: "base".to_string(),
            name: "Base".to_string(),
            kind: HookType::Install,
            script_path: PathBuf::from("/usr/lib/initcpio/hooks/base"),
            enabled: true,
            dependencies: vec![],
        });
        mgr.save().unwrap();
        let loaded = MkinitcpioManager::new(path).unwrap();
        assert_eq!(loaded.hooks.len(), 1);
    }
}
