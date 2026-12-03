//! SigmaOS mkinitcpio — initramfs generation with hooks.
//!
//! Generates initramfs images with modular hooks, similar to Arch Linux's
//! mkinitcpio. Manages hook lists, compression, kernel version, and presets.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub mod image;

pub use image::{build_cpio, build_initramfs, collect_dir, compress, InitramfsEntry};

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
    #[error("Invalid spec: {0}")]
    InvalidSpec(String),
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

impl Compression {
    /// Compressor name understood by [`image::compress`].
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::Bzip2 => "bzip2",
            Self::Xz => "xz",
            Self::Zstd => "zstd",
            Self::None => "none",
            // No external compressor wired for these yet.
            Self::Lzma | Self::Lzop => "none",
        }
    }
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
                for h in p.hooks {
                    hooks.insert(h.id.clone(), h);
                }
                for pr in p.presets {
                    presets.insert(pr.id.clone(), pr);
                }
                default_hooks = p.default_hooks;
            }
        }

        Ok(Self {
            hooks,
            presets,
            default_hooks,
            state_path,
        })
    }

    pub fn save(&self) -> Result<(), MkinitcpioError> {
        #[derive(Serialize)]
        struct Persist<'a> {
            hooks: Vec<&'a Hook>,
            presets: Vec<&'a Preset>,
            default_hooks: &'a [String],
        }
        if let Some(parent) = self.state_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let p = Persist {
            hooks: self.hooks.values().collect(),
            presets: self.presets.values().collect(),
            default_hooks: &self.default_hooks,
        };
        fs::write(&self.state_path, serde_json::to_string_pretty(&p)?)?;
        Ok(())
    }

    pub fn add_hook(&mut self, hook: Hook) {
        self.hooks.insert(hook.id.clone(), hook);
    }

    pub fn remove_hook(&mut self, id: &str) -> Result<(), MkinitcpioError> {
        self.hooks
            .remove(id)
            .ok_or_else(|| MkinitcpioError::HookNotFound(id.to_string()))?;
        Ok(())
    }

    pub fn add_preset(&mut self, preset: Preset) {
        self.presets.insert(preset.id.clone(), preset);
    }

    pub fn remove_preset(&mut self, id: &str) -> Result<(), MkinitcpioError> {
        self.presets
            .remove(id)
            .ok_or_else(|| MkinitcpioError::PresetNotFound(id.to_string()))?;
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

    /// Ordered hook execution plan for a preset's hook list.
    ///
    /// Orders by lifecycle phase (early → preinstall → install →
    /// postinstall → cleanup) and topologically sorts within/across
    /// phases by declared dependencies. Unknown hook names fail fast.
    pub fn build_plan(&self, preset: &Preset) -> Result<Vec<&Hook>, MkinitcpioError> {
        let phase_rank = |k: &HookType| match k {
            HookType::Early => 0,
            HookType::PreInstall => 1,
            HookType::Install => 2,
            HookType::PostInstall => 3,
            HookType::Cleanup => 4,
        };
        let mut selected: Vec<&Hook> = Vec::new();
        for name in &preset.hooks {
            selected.push(
                self.hooks
                    .get(name)
                    .ok_or_else(|| MkinitcpioError::HookNotFound(name.clone()))?,
            );
        }
        // Hooks execute in lifecycle phase order regardless of the
        // order they appear in the preset; within a phase, declared
        // dependencies must run first. Repeatedly pick the eligible
        // hook with the smallest (phase, preset position).
        let pos: std::collections::BTreeMap<&str, usize> = selected
            .iter()
            .enumerate()
            .map(|(i, h)| (h.id.as_str(), i))
            .collect();
        let mut done: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut plan: Vec<&Hook> = Vec::new();
        let mut remaining: Vec<&Hook> = selected;
        while !remaining.is_empty() {
            let mut best_idx: Option<usize> = None;
            for (i, h) in remaining.iter().enumerate() {
                let deps_met = h
                    .dependencies
                    .iter()
                    .all(|d| done.contains(d) || !self.hooks.contains_key(d));
                if !deps_met {
                    continue;
                }
                let better = match best_idx {
                    None => true,
                    Some(b) => {
                        let bh = remaining[b];
                        (phase_rank(&h.kind), pos[h.id.as_str()])
                            < (phase_rank(&bh.kind), pos[bh.id.as_str()])
                    }
                };
                if better {
                    best_idx = Some(i);
                }
            }
            match best_idx {
                Some(i) => {
                    let h = remaining.remove(i);
                    done.insert(h.id.clone());
                    plan.push(h);
                }
                None => {
                    let stuck = remaining
                        .iter()
                        .map(|h| h.id.clone())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(MkinitcpioError::HookNotFound(format!(
                        "dependency cycle among hooks: {stuck}"
                    )));
                }
            }
        }
        Ok(plan)
    }

    /// Build an initramfs image from a parsed `mkinitcpio.conf`.
    ///
    /// Assembles a staging tree from the config:
    /// - `HOOKS` → hook scripts copied to `hooks/<name>` (resolved from
    ///   the hook registry, falling back to the conventional
    ///   `/usr/lib/initcpio/hooks/<name>` path)
    /// - `MODULES` → kernel modules located under the modules root
    ///   (`$SIGMAOS_MODULES_DIR`, default `/lib/modules`)
    /// - `BINARIES` → resolved via `PATH` into `bin/`
    /// - `FILES` → `src`, `src=dest`, or `src:dest` copies
    ///
    /// The tree is packed as a newc cpio archive and compressed with
    /// `cfg.compression` (default `zstd`), written to `out`.
    pub fn build(&self, cfg: &MkinitcpioConfig, out: &Path) -> Result<(), MkinitcpioError> {
        let staging =
            std::env::temp_dir().join(format!("sigmaos-initramfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging)?;

        let mut hook_scripts: Vec<(String, PathBuf)> = Vec::new();
        for name in cfg.effective_hooks() {
            if name.contains('/') || name.split('/').any(|c| c == "..") {
                return Err(MkinitcpioError::InvalidSpec(format!(
                    "invalid hook name: {name}"
                )));
            }
            let script = self
                .hooks
                .get(&name)
                .map(|h| h.script_path.clone())
                .unwrap_or_else(|| PathBuf::from(format!("/usr/lib/initcpio/hooks/{name}")));
            if script.is_file() {
                let dest = staging.join("hooks").join(&name);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&script, &dest)?;
                hook_scripts.push((name.clone(), script));
            }
        }

        let modules_root = std::env::var_os("SIGMAOS_MODULES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/lib/modules"));
        for m in &cfg.modules {
            if let Some(src) = find_kernel_module(&modules_root, m) {
                let rel = src.strip_prefix(&modules_root).unwrap_or(&src);
                let dest = staging.join("lib").join("modules").join(rel);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&src, &dest)?;
            }
        }

        for b in &cfg.binaries {
            if b.contains('/') || b.contains("..") {
                return Err(MkinitcpioError::InvalidSpec(format!(
                    "invalid binary name: {b}"
                )));
            }
            if let Some(src) = resolve_on_path(b) {
                let dest = staging.join("bin").join(b);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&src, &dest)?;
            }
        }

        for f in &cfg.files {
            copy_config_file(f, &staging)?;
        }

        // Run each hook's `.install` companion script — upstream
        // mkinitcpio executes `build()` then `install()` from
        // `<hook>.install` inside the staging tree.
        for (name, script) in &hook_scripts {
            run_hook_install(name, script, &staging)?;
        }

        let algo = cfg.compression.as_deref().unwrap_or("zstd");
        let img = image::build_initramfs(&staging, algo)?;
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out, &img)?;
        let _ = std::fs::remove_dir_all(&staging);
        Ok(())
    }

    /// Render a `.preset` file for systemd-based boot (Arch format).
    pub fn render_preset(&self, preset: &Preset) -> String {
        let img = preset.output_path.display();
        let fallback = preset
            .output_path
            .with_file_name(format!("{}-fallback.img", preset.kernel_version));
        format!(
            "# mkinitcpio preset for {}\n\
             ALL_config={conf}\n\
             ALL_kver={kver}\n\
             PRESETS=('{id}' '{id}-fallback')\n\n\
             '{id}'_config='{conf}'\n\
             '{id}'_image='{img}'\n\n\
             '{id}-fallback'_config='{conf}'\n\
             '{id}-fallback'_image='{fb}'\n",
            preset.name,
            conf = preset.config_file.display(),
            kver = preset.kernel_version,
            id = preset.id,
            img = img,
            fb = fallback.display(),
        )
    }
}

/// Parsed `mkinitcpio.conf`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MkinitcpioConfig {
    /// HOOKS=(base udev ...)
    pub hooks: Vec<String>,
    /// MODULES=(...)
    pub modules: Vec<String>,
    /// BINARIES=(...)
    pub binaries: Vec<String>,
    /// FILES=(...)
    pub files: Vec<String>,
    /// COMPRESSION="zstd" etc.
    pub compression: Option<String>,
    /// HOOKS override via `HOOKS=(` only; `!` prefix excludes.
    pub excludes: Vec<String>,
}

impl MkinitcpioConfig {
    /// Parse mkinitcpio.conf syntax: `KEY=(a b c)` arrays and
    /// `KEY=value` scalars; `#` comments; `!hook` exclusions.
    pub fn parse(text: &str) -> Self {
        let mut cfg = MkinitcpioConfig::default();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_uppercase();
            let val = val.trim();
            let items: Vec<String> = if val.starts_with('(') && val.ends_with(')') {
                val[1..val.len() - 1]
                    .split_whitespace()
                    .map(|s| s.trim_matches('"').trim_matches('\'').to_string())
                    .collect()
            } else {
                vec![val.trim_matches('"').trim_matches('\'').to_string()]
            };
            match key.as_str() {
                "HOOKS" => {
                    for i in items {
                        if let Some(ex) = i.strip_prefix('!') {
                            cfg.excludes.push(ex.to_string());
                        } else {
                            cfg.hooks.push(i);
                        }
                    }
                }
                "MODULES" => cfg.modules = items,
                "BINARIES" => cfg.binaries = items,
                "FILES" => cfg.files = items,
                "COMPRESSION" => cfg.compression = items.into_iter().next(),
                _ => {}
            }
        }
        cfg
    }

    /// Effective hook list: configured hooks minus exclusions, plus
    /// any hooks referenced only via `!` removal already handled.
    pub fn effective_hooks(&self) -> Vec<String> {
        self.hooks
            .iter()
            .filter(|h| !self.excludes.contains(h))
            .cloned()
            .collect()
    }
}

/// One preset entry parsed from a `.preset` file.
#[derive(Debug, Clone)]
pub struct PresetEntry {
    /// Preset name (e.g. `linux`, `linux-fallback`).
    pub name: String,
    /// mkinitcpio.conf path for this preset.
    pub config: PathBuf,
    /// Output image path.
    pub image: PathBuf,
    /// Extra mkinitcpio options (e.g. `-S autodetect`); currently
    /// recorded but not applied.
    pub options: String,
}

/// Parse a `.preset` file (Arch mkinitcpio format).
///
/// Handles `PRESETS=('a' 'b')`, `ALL_config`/`default_config` fallbacks,
/// and per-preset `<name>_config`/`_image`/`_options` keys, with or
/// without shell quoting. Preset names may contain dashes.
pub fn parse_preset_file(text: &str) -> Vec<PresetEntry> {
    // First pass: collect raw assignments.
    let mut presets: Vec<String> = Vec::new();
    let mut fields: HashMap<String, String> = HashMap::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        // Strip all single quotes from the key (`'linux-fallback'_config`).
        let key: String = key.chars().filter(|c| *c != '\'').collect();
        let key = key.trim().to_string();
        let val = val.trim().trim_matches('\'').to_string();
        if key == "PRESETS" {
            // PRESETS=('a' 'b') — extract quoted names.
            for part in val.split(|c: char| c == '(' || c == ')' || c.is_whitespace()) {
                let p = part.trim_matches('\'');
                if !p.is_empty() {
                    presets.push(p.to_string());
                }
            }
            continue;
        }
        fields.insert(key, val);
    }

    let get = |k: &str| fields.get(k).cloned();
    let all_config = get("ALL_config").or_else(|| get("default_config"));
    let all_image = get("ALL_image").or_else(|| get("default_image"));

    presets
        .into_iter()
        .map(|name| {
            let config = get(&format!("{name}_config"))
                .or_else(|| all_config.clone())
                .unwrap_or_else(|| "/etc/mkinitcpio.conf".to_string());
            let image = get(&format!("{name}_image"))
                .or_else(|| all_image.clone())
                .unwrap_or_else(|| format!("/boot/initramfs-{name}.img"));
            let options = get(&format!("{name}_options")).unwrap_or_default();
            PresetEntry {
                name,
                config: PathBuf::from(config),
                image: PathBuf::from(image),
                options,
            }
        })
        .collect()
}

/// Recursively find a kernel module file by name under `root`.
///
/// Matches exact names and `<name>.ko*` variants (e.g. `ext4.ko.xz`).
fn find_kernel_module(root: &Path, name: &str) -> Option<PathBuf> {
    let needle = format!("{name}.ko");
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                if fname == name || fname.starts_with(&needle) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Resolve a command name to an absolute path via `PATH`.
fn resolve_on_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Copy a `FILES` entry into the staging tree.
///
/// Accepts `src`, `src=dest`, or `src:dest`. The default destination
/// is the source path minus its leading slash.
fn copy_config_file(spec: &str, staging: &Path) -> Result<(), MkinitcpioError> {
    let (src, dest) = if let Some((s, d)) = spec.split_once('=') {
        (s.trim(), d.trim())
    } else if let Some((s, d)) = spec.split_once(':') {
        (s.trim(), d.trim())
    } else {
        let s = spec.trim();
        (s, s.trim_start_matches('/'))
    };
    // Never let a destination escape the staging root.
    let dest = dest.trim_start_matches('/');
    if dest.split('/').any(|c| c == "..") {
        return Err(MkinitcpioError::InvalidSpec(format!(
            "FILES destination escapes staging root: {dest}"
        )));
    }
    let src_path = PathBuf::from(src);
    if !src_path.is_file() {
        return Err(MkinitcpioError::InvalidSpec(format!(
            "FILES entry not found: {src}"
        )));
    }
    let dest_path = staging.join(dest);
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(&src_path, &dest_path)?;
    Ok(())
}

/// Locate a hook's `.install` companion script.
///
/// Upstream layout puts them in `../install/<hook>.install` relative
/// to the hooks dir; a `<hook>.install` sibling is also accepted.
fn find_hook_install(hook_name: &str, script: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = script.parent() {
        candidates.push(dir.join(format!("{hook_name}.install")));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("install").join(format!("{hook_name}.install")));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Run a hook's `.install` script inside the staging tree.
///
/// Sources the file and invokes `build()` then `install()` when those
/// functions are defined (upstream mkinitcpio semantics). `KERNELVERSION`
/// is passed through from the environment when set.
fn run_hook_install(hook_name: &str, script: &Path, staging: &Path) -> Result<(), MkinitcpioError> {
    let Some(install) = find_hook_install(hook_name, script) else {
        return Ok(());
    };
    let status = std::process::Command::new("bash")
        .arg("-c")
        .arg(
            "source \"$1\"; rc=0; \
             if declare -F build >/dev/null; then build || rc=$?; fi; \
             if declare -F install >/dev/null; then install || rc=$?; fi; \
             exit $rc",
        )
        .arg("mkinitcpio-hook")
        .arg(&install)
        .current_dir(staging)
        .status()
        .map_err(|e| {
            MkinitcpioError::InvalidSpec(format!(
                "failed to run {}.install for hook {}: {e}",
                hook_name,
                install.display()
            ))
        })?;
    if !status.success() {
        return Err(MkinitcpioError::InvalidSpec(format!(
            "hook {} .install script failed ({})",
            hook_name,
            install.display()
        )));
    }
    Ok(())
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
    fn build_produces_cpio_image() {
        let temp_dir = tempdir().unwrap();
        // A FILES source and a registered hook script.
        let src = temp_dir.path().join("init.conf");
        std::fs::write(&src, b"init").unwrap();
        let hook_script = temp_dir.path().join("myhook");
        std::fs::write(&hook_script, b"#!/bin/sh\n").unwrap();

        let mut mgr = MkinitcpioManager::new(temp_dir.path().join("state.json")).unwrap();
        mgr.add_hook(Hook {
            id: "myhook".to_string(),
            name: "MyHook".to_string(),
            kind: HookType::Install,
            script_path: hook_script,
            enabled: true,
            dependencies: vec![],
        });

        let cfg = MkinitcpioConfig {
            hooks: vec!["myhook".to_string()],
            files: vec![format!("{}=/init", src.display())],
            compression: Some("none".to_string()),
            ..Default::default()
        };
        let out = temp_dir.path().join("initramfs.img");
        mgr.build(&cfg, &out).unwrap();
        let img = std::fs::read(&out).unwrap();
        assert!(img.starts_with(b"070701"));
        assert!(img.windows(8).any(|w| w == b"TRAILER!"));
    }

    #[test]
    fn copy_config_file_rejects_missing_source() {
        let temp_dir = tempdir().unwrap();
        let staging = temp_dir.path().join("stage");
        std::fs::create_dir_all(&staging).unwrap();
        assert!(copy_config_file("/nonexistent/file", &staging).is_err());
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

    fn hook(id: &str, kind: HookType, deps: &[&str]) -> Hook {
        Hook {
            id: id.to_string(),
            name: id.to_string(),
            kind,
            script_path: PathBuf::from(format!("/usr/lib/initcpio/hooks/{id}")),
            enabled: true,
            dependencies: deps.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn preset(hooks: &[&str]) -> Preset {
        Preset {
            id: "default".to_string(),
            name: "Default".to_string(),
            kernel_version: "6.1.0".to_string(),
            hooks: hooks.iter().map(|s| s.to_string()).collect(),
            compression: Compression::Zstd,
            output_path: PathBuf::from("/boot/initramfs-linux.img"),
            config_file: PathBuf::from("/etc/mkinitcpio.conf"),
        }
    }

    #[test]
    fn config_parse_arrays_and_comments() {
        // Arrange
        let text = "# comment\nHOOKS=(base udev !btrfs-filesystems)\nMODULES=(nvme)\nCOMPRESSION=\"zstd\"\n";
        // Act
        let cfg = MkinitcpioConfig::parse(text);
        // Assert
        assert_eq!(cfg.hooks, vec!["base".to_string(), "udev".to_string()]);
        assert_eq!(cfg.excludes, vec!["btrfs-filesystems".to_string()]);
        assert_eq!(cfg.modules, vec!["nvme".to_string()]);
        assert_eq!(cfg.compression.as_deref(), Some("zstd"));
        assert_eq!(cfg.effective_hooks().len(), 2);
    }

    #[test]
    fn build_plan_orders_by_phase_not_preset_order() {
        // Arrange: preset lists cleanup first — plan must still run it last
        let temp_dir = tempdir().unwrap();
        let mut mgr = MkinitcpioManager::new(temp_dir.path().join("m.json")).unwrap();
        mgr.add_hook(hook("early", HookType::Early, &[]));
        mgr.add_hook(hook("install", HookType::Install, &["early"]));
        mgr.add_hook(hook("cleanup", HookType::Cleanup, &[]));
        let p = preset(&["cleanup", "install", "early"]);
        // Act
        let plan = mgr.build_plan(&p).unwrap();
        // Assert
        let ids: Vec<&str> = plan.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, vec!["early", "install", "cleanup"]);
    }

    #[test]
    fn hook_install_finds_sibling_and_install_dir() {
        let tmp = tempdir().unwrap();
        let hooks = tmp.path().join("hooks");
        let install = tmp.path().join("install");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::create_dir_all(&install).unwrap();
        let script = hooks.join("myhook");
        std::fs::write(&script, "#!/bin/bash\n").unwrap();
        // ../install layout wins when sibling absent.
        assert!(find_hook_install("myhook", &script).is_none());
        let inst = install.join("myhook.install");
        std::fs::write(&inst, "build() { :; }\n").unwrap();
        assert_eq!(find_hook_install("myhook", &script), Some(inst));
        // Sibling .install also accepted.
        let sib = hooks.join("otherhook.install");
        let other = hooks.join("otherhook");
        std::fs::write(&other, "x").unwrap();
        std::fs::write(&sib, "install() { :; }\n").unwrap();
        assert_eq!(find_hook_install("otherhook", &other), Some(sib));
    }

    #[test]
    fn hook_install_runs_build_and_install_in_staging() {
        let tmp = tempdir().unwrap();
        let staging = tmp.path().join("stage");
        std::fs::create_dir_all(&staging).unwrap();
        let script = tmp.path().join("hook");
        std::fs::write(&script, "#!/bin/bash\n").unwrap();
        let inst = tmp.path().join("hook.install");
        std::fs::write(
            &inst,
            "build() { echo built > build-marker; }\n\
             install() { mkdir -p lib; echo installed > lib/marker; }\n",
        )
        .unwrap();
        run_hook_install("hook", &script, &staging).unwrap();
        assert_eq!(
            std::fs::read_to_string(staging.join("build-marker")).unwrap(),
            "built\n"
        );
        assert_eq!(
            std::fs::read_to_string(staging.join("lib/marker")).unwrap(),
            "installed\n"
        );
    }

    #[test]
    fn hook_install_propagates_failure() {
        let tmp = tempdir().unwrap();
        let staging = tmp.path().join("stage");
        std::fs::create_dir_all(&staging).unwrap();
        let script = tmp.path().join("hook");
        std::fs::write(&script, "x").unwrap();
        let inst = tmp.path().join("hook.install");
        std::fs::write(&inst, "build() { return 3; }\n").unwrap();
        assert!(run_hook_install("hook", &script, &staging).is_err());
    }

    #[test]
    fn preset_file_parses_arch_format() {
        let text = "# mkinitcpio preset\n\
                    PRESETS=('linux' 'linux-fallback')\n\
                    ALL_config='/etc/mkinitcpio.conf'\n\
                    default_image='/boot/initramfs-linux.img'\n\n\
                    'linux-fallback'_config='/etc/mkinitcpio.conf'\n\
                    'linux-fallback'_image='/boot/initramfs-linux-fallback.img'\n\
                    'linux-fallback'_options='-S autodetect'\n";
        let entries = parse_preset_file(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "linux");
        assert_eq!(entries[0].config, PathBuf::from("/etc/mkinitcpio.conf"));
        assert_eq!(entries[0].image, PathBuf::from("/boot/initramfs-linux.img"));
        assert_eq!(entries[1].name, "linux-fallback");
        assert_eq!(
            entries[1].image,
            PathBuf::from("/boot/initramfs-linux-fallback.img")
        );
        assert_eq!(entries[1].options, "-S autodetect");
    }

    #[test]
    fn build_plan_rejects_unknown_hook() {
        // Arrange
        let temp_dir = tempdir().unwrap();
        let mgr = MkinitcpioManager::new(temp_dir.path().join("m.json")).unwrap();
        // Act & Assert
        assert!(matches!(
            mgr.build_plan(&preset(&["ghost"])),
            Err(MkinitcpioError::HookNotFound(_))
        ));
    }

    #[test]
    fn build_plan_detects_dep_cycle() {
        // Arrange
        let temp_dir = tempdir().unwrap();
        let mut mgr = MkinitcpioManager::new(temp_dir.path().join("m.json")).unwrap();
        mgr.add_hook(hook("x", HookType::Install, &["y"]));
        mgr.add_hook(hook("y", HookType::Install, &["x"]));
        // Act & Assert
        assert!(matches!(
            mgr.build_plan(&preset(&["x", "y"])),
            Err(MkinitcpioError::HookNotFound(_))
        ));
    }

    #[test]
    fn render_preset_produces_arch_format() {
        // Arrange
        let temp_dir = tempdir().unwrap();
        let mgr = MkinitcpioManager::new(temp_dir.path().join("m.json")).unwrap();
        // Act
        let out = mgr.render_preset(&preset(&["base"]));
        // Assert
        assert!(out.contains("PRESETS=('default' 'default-fallback')"));
        assert!(out.contains("'default'_image='/boot/initramfs-linux.img'"));
        assert!(out.contains("ALL_kver=6.1.0"));
    }
}
