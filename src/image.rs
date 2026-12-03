//! Initramfs image generation — cpio newc packing + compression.
//!
//! `build_initramfs` collects files from a staging directory (the
//! airootfs workdir mkinitcpio assembles from hooks), packs them into
//! a `070701` newc cpio archive, and compresses with the preset's
//! configured compressor (`zstd`, `gzip`, `xz`, `lz4`, `zstd` default).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::MkinitcpioError;

/// A file to include in the initramfs.
#[derive(Debug, Clone)]
pub struct InitramfsEntry {
    /// Archive path (e.g. `etc/mkinitcpio.conf` — relative, no leading `/`).
    pub path: String,
    /// Filesystem source the bytes are read from.
    pub source: PathBuf,
    /// File mode bits (e.g. 0o100644 for regular files).
    pub mode: u32,
}

impl InitramfsEntry {
    /// Regular file entry.
    pub fn file(archive_path: impl Into<String>, source: impl Into<PathBuf>) -> Self {
        Self {
            path: archive_path.into(),
            source: source.into(),
            mode: 0o100644,
        }
    }

    /// Executable regular file.
    pub fn executable(archive_path: impl Into<String>, source: impl Into<PathBuf>) -> Self {
        Self {
            path: archive_path.into(),
            source: source.into(),
            mode: 0o100755,
        }
    }
}

/// Walk `root` and collect every file as an [`InitramfsEntry`],
/// preserving relative paths. Symlinks are stored as their target
/// path text via a generated regular file entry is NOT done here —
/// callers add symlinks explicitly.
pub fn collect_dir(root: &Path) -> std::io::Result<Vec<InitramfsEntry>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            format!("{} not under {}", path.display(), root.display()),
                        )
                    })?
                    .to_string_lossy()
                    .replace('\\', "/");
                let mode = if is_executable(&path) {
                    0o100755
                } else {
                    0o100644
                };
                out.push(InitramfsEntry {
                    path: rel,
                    source: path,
                    mode,
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Write a cpio newc (`070701`) archive containing `entries`.
///
/// Entries are written sorted by path for deterministic output; a
/// `TRAILER!!!` entry terminates the archive.
pub fn build_cpio(entries: &[InitramfsEntry]) -> Result<Vec<u8>, MkinitcpioError> {
    let mut sorted: Vec<&InitramfsEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));

    let mut buf: Vec<u8> = Vec::new();
    let mut write_entry = |name: &str, data: &[u8], mode: u32, ino: u32, buf: &mut Vec<u8>| {
        // newc header: 6 magic + 13 fields of 8 hex chars
        let fields = [
            ino,                   // ino
            mode,                  // mode
            0,                     // uid
            0,                     // gid
            1,                     // nlink
            data.len() as u32,     // filesize
            0,                     // devmajor
            0,                     // devminor
            0,                     // rdevmajor
            0,                     // rdevminor,
            0,                     // mtime
            name.len() as u32 + 1, // namesize (incl NUL)
            0,                     // check
        ];
        buf.extend_from_slice(b"070701");
        for f in fields {
            buf.extend_from_slice(format!("{:08x}", f).as_bytes());
        }
        buf.extend_from_slice(name.as_bytes());
        buf.push(0);
        // pad to 4-byte boundary
        while buf.len() % 4 != 0 {
            buf.push(0);
        }
        buf.extend_from_slice(data);
        while buf.len() % 4 != 0 {
            buf.push(0);
        }
    };

    let mut ino = 1u32;
    for e in &sorted {
        let data = std::fs::read(&e.source).map_err(|err| {
            MkinitcpioError::Io(std::io::Error::new(
                err.kind(),
                format!("reading {}: {err}", e.source.display()),
            ))
        })?;
        write_entry(&e.path, &data, e.mode, ino, &mut buf);
        ino += 1;
    }
    write_entry("TRAILER!!!", &[], 0, 0, &mut buf);
    // trailer padding to 512-byte block
    while buf.len() % 512 != 0 {
        buf.push(0);
    }
    Ok(buf)
}

/// Compress cpio bytes with an external compressor.
///
/// Supported: `zstd`, `gzip`, `xz`, `lz4`, `bzip2`, `none`.
pub fn compress(data: &[u8], algorithm: &str) -> Result<Vec<u8>, MkinitcpioError> {
    let (prog, args): (&str, Vec<&str>) = match algorithm {
        "zstd" => ("zstd", vec!["-q", "-c"]),
        "gzip" | "gz" => ("gzip", vec!["-c"]),
        "xz" => ("xz", vec!["-c"]),
        "lz4" => ("lz4", vec!["-c"]),
        "bzip2" | "bz2" => ("bzip2", vec!["-c"]),
        "none" | "cat" | "" => return Ok(data.to_vec()),
        other => {
            return Err(MkinitcpioError::InvalidSpec(format!(
                "unknown compression `{other}`"
            )))
        }
    };
    let mut child = std::process::Command::new(prog)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            MkinitcpioError::Io(std::io::Error::new(
                e.kind(),
                format!("compressor `{prog}` not available: {e}"),
            ))
        })?;
    child
        .stdin
        .as_mut()
        .expect("stdin piped")
        .write_all(data)
        .map_err(MkinitcpioError::Io)?;
    let out = child.wait_with_output().map_err(MkinitcpioError::Io)?;
    if !out.status.success() {
        return Err(MkinitcpioError::Io(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("compressor `{prog}` failed: {}", out.status),
        )));
    }
    Ok(out.stdout)
}

/// Full pipeline: collect `root`, pack newc cpio, compress.
pub fn build_initramfs(root: &Path, compression: &str) -> Result<Vec<u8>, MkinitcpioError> {
    let entries = collect_dir(root).map_err(MkinitcpioError::Io)?;
    let cpio = build_cpio(&entries)?;
    compress(&cpio, compression)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpio_has_newc_magic_and_trailer() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("hello.txt");
        std::fs::write(&f, b"hi").unwrap();
        let entries = vec![InitramfsEntry::file("hello.txt", &f)];
        let img = build_cpio(&entries).unwrap();
        assert!(img.starts_with(b"070701"));
        assert!(img.windows(8).any(|w| w == b"TRAILER!"));
    }

    #[test]
    fn collect_dir_finds_files_sorted() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("etc")).unwrap();
        std::fs::write(tmp.path().join("b.txt"), b"b").unwrap();
        std::fs::write(tmp.path().join("etc/a.conf"), b"a").unwrap();
        let entries = collect_dir(tmp.path()).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "b.txt");
        assert_eq!(entries[1].path, "etc/a.conf");
    }

    #[test]
    fn executable_bit_preserved() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("run.sh");
        std::fs::write(&f, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let entries = collect_dir(tmp.path()).unwrap();
        assert_eq!(entries[0].mode & 0o111, 0o111);
    }

    #[test]
    fn none_compression_is_identity() {
        let data = b"cpio-bytes";
        assert_eq!(compress(data, "none").unwrap(), data);
    }

    #[test]
    fn gzip_roundtrip_when_available() {
        if std::process::Command::new("gzip")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let compressed = compress(b"hello initramfs", "gzip").unwrap();
        assert_ne!(compressed, b"hello initramfs");
        // decompress to verify
        let mut child = std::process::Command::new("gzip")
            .arg("-dc")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&compressed)
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.stdout, b"hello initramfs");
    }

    #[test]
    fn build_initramfs_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("init"), b"#!/bin/sh\n").unwrap();
        let img = build_initramfs(tmp.path(), "none").unwrap();
        assert!(img.starts_with(b"070701"));
    }
}
