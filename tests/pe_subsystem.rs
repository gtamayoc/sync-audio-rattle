#[cfg(windows)]
#[test]
fn windows_binary_uses_gui_subsystem_without_console() {
    let exe_path = env!("CARGO_BIN_EXE_sync-audio-rattle");
    let bytes = std::fs::read(exe_path).expect("failed to read compiled binary");
    assert!(bytes.len() > 0x40, "binary too small to contain DOS header");
    assert_eq!(&bytes[0..2], b"MZ", "missing MZ header");

    let pe_offset = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    assert_eq!(
        &bytes[pe_offset..pe_offset + 4],
        b"PE\0\0",
        "missing PE signature"
    );

    // Optional Header starts at pe_offset + 24; Subsystem field is at +68 for both PE32 and PE32+.
    let subsystem_offset = pe_offset + 24 + 68;
    let subsystem = u16::from_le_bytes(
        bytes[subsystem_offset..subsystem_offset + 2]
            .try_into()
            .unwrap(),
    );
    assert_eq!(
        subsystem, 2,
        "expected IMAGE_SUBSYSTEM_WINDOWS_GUI (2), got {subsystem} (3 = CUI spawns console window)"
    );
}

#[cfg(windows)]
#[test]
fn cli_help_still_prints_with_gui_subsystem() {
    let exe_path = env!("CARGO_BIN_EXE_sync-audio-rattle");
    let output = std::process::Command::new(exe_path)
        .arg("--help")
        .output()
        .expect("failed to run sync-audio-rattle --help");
    assert!(
        output.status.success(),
        "--help exited with {:?}",
        output.status
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("SyncAudio Rattle"),
        "expected help text on stdout, got: {stdout:?}"
    );
}

#[cfg(windows)]
#[test]
fn cli_version_prints_package_version() {
    let exe_path = env!("CARGO_BIN_EXE_sync-audio-rattle");
    let output = std::process::Command::new(exe_path)
        .arg("--version")
        .output()
        .expect("failed to run sync-audio-rattle --version");
    assert!(
        output.status.success(),
        "--version exited with {:?}",
        output.status
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected = format!("sync-audio-rattle {}", env!("CARGO_PKG_VERSION"));
    assert!(
        stdout.contains(&expected),
        "expected {expected:?} on stdout, got: {stdout:?}"
    );
}
