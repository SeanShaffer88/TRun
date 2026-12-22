# Verification

TRun uses actual Windows APIs rather than a mocked desktop. Automated tests use synthetic catalogs and scratch output files. They never access a real catalog or launch an unrelated user application.

## Windows local checks

    cargo fmt --check
    cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo test --locked --target x86_64-pc-windows-msvc
    cargo build --locked --target x86_64-pc-windows-msvc --release

The integration suite covers full catalog round-trip, Unicode/escapes, malformed and duplicate-key JSON, catalog hierarchy and hotkey validation, fuzzy ranking, undo/redo, stale writers, backup retention, CLI validation/dry-run and actual process launch with environment overrides and working directory.

## Native desktop proof

Use the existing public [aitools private-desktop harness](https://github.com/SeanShaffer88/aitools/tree/8fda2a4a32e2584d0898f9f40c929d4bf2edb505/harnesses/windows). Pin the helper to that revision and pass its directory explicitly. It creates a private Windows desktop and bounds the owned test children; it is not a security sandbox.

    rustc --target x86_64-pc-windows-msvc -C target-feature=+crt-static tests/fixtures/launch_probe.rs -o target/trun-native-probe.exe
    python tests/native_ui.py --exe target/x86_64-pc-windows-msvc/release/trun.exe --probe target/trun-native-probe.exe --harness PATH_TO_PINNED_HARNESS

The test exercises real manager controls, window bounds, editing, save/backup, undo/redo, folder creation, native picker cancellation and selection, catalog-only removal, search, reload, popup keyboard messages, actual child launch with Unicode arguments, environment and working directory, switching modes and closing.

Synthetic injected keyboard/control messages are not proof of physical keyboard latency or screen-reader announcements. The installed OS remains untouched: no auto-start, Explorer integration, UAC elevation, registry change or default-app registration is required. Manually verify mixed-monitor DPI, physical keyboard accessibility, configured global hotkeys, ShellExecute association and elevation consent on the target PC before treating the preview as stable. Windows CI runs on a hosted Windows runner and is not a physical Windows 11 device.

## Safety and scope

- A corrupt or concurrently changed catalog cannot be silently replaced.
- Folder hierarchy is validated: no cycles, missing or non-folder parents, or duplicate IDs/hotkeys.
- Catalog parsing, edit memory, fields and undo history have explicit bounds.
- Only explicit launch gestures run targets. Search, load, validate, dry-run and icon preview do not launch them.
- Shell-associated files and explicit UAC launches have no custom environment injection. Normal executable launches use CreateProcess with an explicit executable path and no command interpreter.
- Atomic local replacement protects routine failed saves, not a guarantee against filesystem hardware faults or power loss. Catalogs are local plaintext; avoid storing secret values unless necessary, as saved backups also retain them.
