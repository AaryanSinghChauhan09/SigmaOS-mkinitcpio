// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use sigmaos_mkinitcpio::{build_cpio, InitramfsEntry};

#[test]
fn build_cpio_produces_trailer_terminated_image() {
    // Arrange
    let src = std::env::temp_dir().join(format!(
        "sigmaos-mkinitcpio-it-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(&src, b"#!/bin/sh\n").unwrap();
    let entries = vec![InitramfsEntry::file("init", &src)];

    // Act
    let image = build_cpio(&entries).expect("build cpio");

    // Assert
    assert!(image.starts_with(b"070701"));
    assert!(image.windows(10).any(|w| w == b"TRAILER!!!"));
    let _ = std::fs::remove_file(&src);
}
