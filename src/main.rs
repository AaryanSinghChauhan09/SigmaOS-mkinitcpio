// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
use sigmaos_mkinitcpio::{Compression, Hook, HookType, MkinitcpioManager, Preset};
use std::path::PathBuf;
use std::process;

fn state_path() -> PathBuf {
    dirs::state_dir()
        .map(|p| p.join("sigmaos/mkinitcpio.json"))
        .unwrap_or_else(|| PathBuf::from("/var/lib/sigmaos/mkinitcpio.json"))
}

fn parse_compression(s: &str) -> Compression {
    match s {
        "gzip" => Compression::Gzip,
        "bzip2" => Compression::Bzip2,
        "xz" => Compression::Xz,
        "lzma" => Compression::Lzma,
        "lzop" => Compression::Lzop,
        "zstd" => Compression::Zstd,
        _ => Compression::None,
    }
}

fn parse_hook_type(s: &str) -> HookType {
    match s {
        "early" => HookType::Early,
        "preinstall" => HookType::PreInstall,
        "install" => HookType::Install,
        "postinstall" => HookType::PostInstall,
        "cleanup" => HookType::Cleanup,
        _ => HookType::Install,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: {} <command> [args]", args[0]);
        eprintln!("Commands: add-hook, remove-hook, list-hooks, add-preset, remove-preset, list-presets, default-hooks, build, path");
        process::exit(1);
    }

    let mut mgr = MkinitcpioManager::new(state_path())?;

    match args[1].as_str() {
        "add-hook" => {
            if args.len() < 6 {
                eprintln!("Usage: {} add-hook <id> <name> <type> <script>", args[0]);
                process::exit(1);
            }
            let hook = Hook {
                id: args[2].clone(),
                name: args[3].clone(),
                kind: parse_hook_type(&args[4]),
                script_path: PathBuf::from(&args[5]),
                enabled: true,
                dependencies: vec![],
            };
            mgr.add_hook(hook);
            mgr.save()?;
            println!("Hook added");
        }
        "remove-hook" => {
            if args.len() < 3 {
                eprintln!("Usage: {} remove-hook <id>", args[0]);
                process::exit(1);
            }
            mgr.remove_hook(&args[2])?;
            mgr.save()?;
            println!("Hook removed");
        }
        "list-hooks" => {
            for h in mgr.hooks.values() {
                println!(
                    "{} {} - {:?} - enabled: {}",
                    h.id, h.name, h.kind, h.enabled
                );
            }
        }
        "add-preset" => {
            if args.len() < 9 {
                eprintln!(
                    "Usage: {} add-preset <id> <name> <kernel> <output> <config> <compression>",
                    args[0]
                );
                process::exit(1);
            }
            let preset = Preset {
                id: args[2].clone(),
                name: args[3].clone(),
                kernel_version: args[4].clone(),
                hooks: args
                    .get(5)
                    .map(|s| s.split(',').map(|x| x.to_string()).collect())
                    .unwrap_or_default(),
                compression: parse_compression(&args[6]),
                output_path: PathBuf::from(&args[7]),
                config_file: PathBuf::from(&args[8]),
            };
            mgr.add_preset(preset);
            mgr.save()?;
            println!("Preset added");
        }
        "remove-preset" => {
            if args.len() < 3 {
                eprintln!("Usage: {} remove-preset <id>", args[0]);
                process::exit(1);
            }
            mgr.remove_preset(&args[2])?;
            mgr.save()?;
            println!("Preset removed");
        }
        "list-presets" => {
            for p in mgr.presets.values() {
                println!(
                    "{} {} - kernel: {} - {:?} - {}",
                    p.id,
                    p.name,
                    p.kernel_version,
                    p.compression,
                    p.output_path.display()
                );
            }
        }
        "default-hooks" => {
            println!("Default hooks:");
            for h in &mgr.default_hooks {
                println!("  {}", h);
            }
        }
        "build" => {
            // build [--conf <mkinitcpio.conf>] [--out <image>]
            //       [--preset <name>]  (mkinitcpio -p; builds every preset
            //                           in <dir>/<name>.preset)
            let preset_dir = std::env::var_os("SIGMAOS_MKINITCPIO_PRESET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/mkinitcpio.d"));
            let mut conf = std::env::var_os("SIGMAOS_MKINITCPIO_CONF")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/mkinitcpio.conf"));
            let mut out = PathBuf::from("initramfs.img");
            let mut preset: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--conf" => {
                        conf = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    "--out" => {
                        out = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    "--preset" | "-p" => {
                        preset = Some(args[i + 1].clone());
                        i += 2;
                    }
                    other => {
                        eprintln!("Unknown build option: {other}");
                        process::exit(1);
                    }
                }
            }

            if let Some(p) = preset {
                // Resolve the preset file: explicit path or <dir>/<name>.preset.
                let pfile = {
                    let direct = PathBuf::from(&p);
                    if direct.is_file() {
                        direct
                    } else {
                        preset_dir.join(format!("{p}.preset"))
                    }
                };
                let text = std::fs::read_to_string(&pfile)
                    .map_err(|e| format!("cannot read {}: {e}", pfile.display()))?;
                let entries = sigmaos_mkinitcpio::parse_preset_file(&text);
                if entries.is_empty() {
                    eprintln!("No presets defined in {}", pfile.display());
                    process::exit(1);
                }
                for entry in &entries {
                    let ctext = std::fs::read_to_string(&entry.config)
                        .map_err(|e| format!("cannot read {}: {e}", entry.config.display()))?;
                    let cfg = sigmaos_mkinitcpio::MkinitcpioConfig::parse(&ctext);
                    mgr.build(&cfg, &entry.image)?;
                    println!(
                        "Preset '{}' -> {} (config {})",
                        entry.name,
                        entry.image.display(),
                        entry.config.display()
                    );
                }
            } else {
                let text = std::fs::read_to_string(&conf)
                    .map_err(|e| format!("cannot read {}: {e}", conf.display()))?;
                let cfg = sigmaos_mkinitcpio::MkinitcpioConfig::parse(&text);
                mgr.build(&cfg, &out)?;
                println!("Initramfs written to {}", out.display());
            }
        }
        "path" => println!("{}", state_path().display()),
        _ => {
            eprintln!("Unknown command: {}", args[1]);
            process::exit(1);
        }
    }
    Ok(())
}
