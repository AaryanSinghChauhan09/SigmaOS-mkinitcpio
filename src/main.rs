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
        eprintln!("Commands: add-hook, remove-hook, list-hooks, add-preset, remove-preset, list-presets, default-hooks, path");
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
        "path" => println!("{}", state_path().display()),
        _ => {
            eprintln!("Unknown command: {}", args[1]);
            process::exit(1);
        }
    }
    Ok(())
}
