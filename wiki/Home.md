# SigmaOS-mkinitcpio

Initramfs generation with hooks

**Status:** Implemented · rust · GPL-3.0-or-later

## Component Contract

- **Provides:** `sigmaos-mkinitcpio`, `initramfs-hooks`, `compression`, `presets`
- **Depends on:** none declared
- **Test evidence:** `component-ci workflow runs fmt/clippy/build/test`

## Modules

- `image`

## Overview

Initramfs generation with hooks for SigmaOS.

## Features

- **Hook System**: Early, preinstall, install, postinstall, cleanup hooks
- **Compression**: Gzip, Bzip2, XZ, LZMA, LZOP, Zstd, or no compression
- **Presets**: Predefined initramfs configurations per kernel
- **Default Hooks**: base, udev, autodetect, modconf, block, filesystems, keyboard, keymap, consolefont
- **Hook Dependencies**: Track hook dependencies for proper ordering
- **JSON Persistence**: `$XDG_STATE_HOME/sigmaos/mkinitcpio.json`

## CLI

```
sigmaos-mkinitcpio add-hook <id> <name> <type> <script>
sigmaos-mkinitcpio remove-hook <id>
sigmaos-mkinitcpio list-hooks
sigmaos-mkinitcpio add-preset <id> <name> <kernel> <hooks> <compression> <output> <config>
sigmaos-mkinitcpio remove-preset <id>
sigmaos-mkinitcpio list-presets
sigmaos-mkinitcpio default-hooks
sigmaos-mkinitcpio path
```

## What's next

- Harden edge cases, extend differential tests against the reference behavior, and wire the component into the ISO image / dependent suites.
- Agent entry points: `AGENTS.md` (rules), `STATUS.md` (current state + fleet connections), `COMPONENT.toml` (contract), `wiki/` (full docs).

## See Also

- [SigmaOS-initramfs](https://github.com/AaryanSinghChauhan09/SigmaOS-initramfs)
- [SigmaOS-dracut](https://github.com/AaryanSinghChauhan09/SigmaOS-dracut) — dracut multicall CLI - backend dispatch over system tools
- [SigmaOS-kernel](https://github.com/AaryanSinghChauhan09/SigmaOS-kernel) — Kernel interface for SigmaOS userspace — read-only inspection: release/version, boot cmdline, loaded modules, sysctl params, feature probes (namespaces, cgroups, eBPF, io_uring, LSM)

## Links

- [Repository](https://github.com/AaryanSinghChauhan09/SigmaOS-mkinitcpio)
- [README](../README.md) · [AGENTS](../AGENTS.md) · [COMPONENT.toml](../COMPONENT.toml)
- [SigmaOS Fleet Registry](https://github.com/AaryanSinghChauhan09/SigmaOS)
- [SigmaOS Documentation](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki)
