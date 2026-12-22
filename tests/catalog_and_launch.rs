use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use trun::{
    app_state::{ranked, UndoStack},
    catalog::*,
    json,
    storage::{self, CatalogFile},
};
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "trun-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn catalog() -> Catalog {
    let folder = CatalogItem::new_folder("utilities", "Utilities");
    let mut item = CatalogItem::new_app("editor", "Text editor 🚀", r"%TRUN_ROOT%\Editor.exe");
    item.parent_id = Some(folder.id.clone());
    item.args = Some(r#"--label "C:\Files\A B.txt""#.into());
    item.icon_path = Some("editor.ico".into());
    item.icon_index = -1;
    item.working_dir = Some("%TRUN_DRIVE%\\Work".into());
    item.hotkey = Some("Ctrl+Alt+Q".into());
    item.env_overrides
        .insert("TRUN_TEST".into(), "line\nquoted \"value\"".into());
    item.show_cmd = ShowCmd::Minimized;
    Catalog {
        schema_version: 1,
        items: vec![folder, item],
    }
}
#[test]
fn roundtrip_every_catalog_field_and_unicode() {
    let c = catalog();
    assert_eq!(storage::decode(&storage::encode(&c)).unwrap(), c);
    assert_eq!(
        c.breadcrumb(c.get("editor").unwrap()),
        "Utilities / Text editor 🚀"
    )
}
#[test]
fn strict_json_rejects_duplicates_trailing_and_surrogates() {
    for bad in [
        r#"{"a":1,"a":2}"#,
        r#"[1,]"#,
        r#""\uD800""#,
        r#""\uDC00""#,
        "01",
        "true false",
        "[1.5]",
        r#"{"a":}"#,
    ] {
        assert!(json::parse(bad).is_err(), "{bad}")
    }
    assert_eq!(
        json::parse(r#""\uD83D\uDE80""#).unwrap(),
        json::Value::Str("🚀".into())
    );
}
#[test]
fn validation_blocks_invalid_parent_cycles_fields_and_hotkeys() {
    let mut c = catalog();
    c.get_mut("utilities").unwrap().parent_id = Some("utilities".into());
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.get_mut("editor").unwrap().parent_id = Some("missing".into());
    assert!(c.validate().is_err());
    let mut c = catalog();
    let mut i = c.get("editor").unwrap().clone();
    i.id = "other".into();
    c.items.push(i);
    assert!(c.validate().is_err());
    let mut c = catalog();
    let i = c.get_mut("editor").unwrap();
    i.env_overrides
        .insert("trun_test".into(), "collision".into());
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.get_mut("utilities").unwrap().target = Some("not-a-folder".into());
    assert!(c.validate().is_err());
}
#[test]
fn ranking_uses_label_target_breadcrumb_and_omits_folders_in_popup() {
    let c = catalog();
    assert_eq!(ranked(&c, "text ed", true), vec!["editor"]);
    assert_eq!(ranked(&c, "utilities", true), vec!["editor"]);
    assert!(ranked(&c, "abcdef", true).is_empty());
    assert!(ranked(&c, "", false).contains(&"utilities".into()))
}
#[test]
fn snapshot_undo_redo_and_branch_removal() {
    let mut c = catalog();
    let before = c.clone();
    let mut h = UndoStack::default();
    let mut next = c.clone();
    next.remove_branch("utilities");
    assert!(h.apply(&mut c, next).unwrap());
    assert!(c.items.is_empty());
    assert!(h.undo(&mut c));
    assert_eq!(c, before);
    assert!(h.redo(&mut c));
    assert!(c.items.is_empty())
}
#[test]
fn catalog_atomic_save_retains_backup_and_rejects_stale_writer() {
    let d = Scratch::new();
    let p = d.0.join("catalog.json");
    let (mut first, _) = CatalogFile::open(p.clone()).unwrap();
    let (mut stale, _) = CatalogFile::open(p.clone()).unwrap();
    let mut c = catalog();
    first.save(&c).unwrap();
    assert!(stale.save(&c).is_err());
    let old = fs::read(&p).unwrap();
    c.get_mut("editor").unwrap().label = "New label".into();
    first.save(&c).unwrap();
    assert_eq!(fs::read(p.with_extension("bak1")).unwrap(), old);
    assert_eq!(CatalogFile::open(p.clone()).unwrap().1, c);
    for k in 0..6 {
        c.get_mut("editor").unwrap().label = format!("Edit {k}");
        first.save(&c).unwrap()
    }
    assert!(!p.with_extension("bak4").exists());
}
#[test]
fn malformed_catalog_is_not_replaced() {
    let d = Scratch::new();
    let p = d.0.join("catalog.json");
    fs::write(&p, b"broken").unwrap();
    assert!(CatalogFile::open(p.clone()).is_err());
    assert_eq!(fs::read(p).unwrap(), b"broken");
}
#[test]
fn cli_validation_and_dryrun_never_execute() {
    let d = Scratch::new();
    let exe = env!("CARGO_BIN_EXE_trun");
    let mut item = CatalogItem::new_app("self-test", "Fixture", exe);
    item.args = Some("--help".into());
    item.env_overrides
        .insert("SECRET_TEST".into(), "not-printed-in-dry-run".into());
    let c = Catalog {
        schema_version: 1,
        items: vec![item],
    };
    let (mut f, _) = CatalogFile::open(d.0.join("catalog.json")).unwrap();
    f.save(&c).unwrap();
    let result = Command::new(exe)
        .args(["--validate", "--data-dir"])
        .arg(&d.0)
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 items"));
    let result = Command::new(exe)
        .args(["--dry-run", "self-test", "--data-dir"])
        .arg(&d.0)
        .output()
        .unwrap();
    assert!(result.status.success());
    let s = String::from_utf8_lossy(&result.stdout);
    assert!(s.contains("SECRET_TEST"));
    assert!(!s.contains("not-printed-in-dry-run"));
    let bad = Command::new(exe).arg("--no-such-flag").output().unwrap();
    assert!(!bad.status.success());
}
#[test]
fn probe_child() {
    if let Ok(out) = std::env::var("TRUN_TEST_PROBE_FILE") {
        let value = std::env::var("TRUN_TEST_PROBE_VALUE").unwrap();
        let cwd = std::env::current_dir().unwrap();
        fs::write(out, format!("{value}\n{}", cwd.display())).unwrap();
    }
}
#[test]
fn child_launch_honors_windows_environment_and_workdir() {
    let d = Scratch::new();
    let file = d.0.join("child-out.txt");
    let spec = trun::exec::LaunchSpec {
        target: std::env::current_exe().unwrap(),
        args: "--exact probe_child --nocapture".into(),
        working_dir: d.0.clone(),
        env_overrides: BTreeMap::from([
            ("TRUN_TEST_PROBE_FILE".into(), file.display().to_string()),
            (
                "TRUN_TEST_PROBE_VALUE".into(),
                "value with spaces 🚀".into(),
            ),
        ]),
        elevate: false,
        show_cmd: 0,
    };
    trun::exec::launch_item(&spec, trun::exec::LaunchModifier::Default).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    let out = fs::read_to_string(file).unwrap();
    assert!(out.starts_with("value with spaces 🚀\n"));
    assert!(out.ends_with(d.0.to_str().unwrap()));
    assert!(
        spec.validate(trun::exec::LaunchModifier::Elevate).is_err(),
        "Do not silently discard overrides on UAC"
    );
}
#[test]
fn path_macros_preserve_drive_and_root() {
    let root = std::path::Path::new("C:\\Portable\\TRun");
    assert_eq!(
        storage::resolve_path(root, r"%TRUN_ROOT%\a.exe").unwrap(),
        PathBuf::from(r"C:\Portable\TRun\a.exe")
    );
    assert_eq!(
        storage::resolve_path(root, r"%TRUN_DRIVE%\a.exe").unwrap(),
        PathBuf::from(r"C:\a.exe")
    );
    assert!(storage::resolve_path(root, r"\a.exe").is_err());
}

#[test]
fn relocated_portable_marker_uses_only_its_data_directory() {
    let d = Scratch::new();
    let exe = d.0.join("TRun.exe");
    fs::copy(env!("CARGO_BIN_EXE_trun"), &exe).unwrap();
    fs::write(d.0.join("TRun.portable"), []).unwrap();
    let (mut file, _) = CatalogFile::open(d.0.join("Data/catalog.json")).unwrap();
    file.save(&catalog()).unwrap();
    let before = fs::read(d.0.join("Data/catalog.json")).unwrap();
    let trap = d.0.join("must-not-create");
    let result = Command::new(exe)
        .args(["--validate", "--clean"])
        .env("LOCALAPPDATA", &trap)
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("2 items"));
    assert_eq!(fs::read(d.0.join("Data/catalog.json")).unwrap(), before);
    assert!(!trap.exists());
}

#[test]
fn locked_save_cannot_change_the_catalog_or_backup() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = Scratch::new();
    let path = d.0.join("catalog.json");
    let (mut file, _) = CatalogFile::open(path.clone()).unwrap();
    let mut c = catalog();
    file.save(&c).unwrap();
    let before = fs::read(&path).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path.with_extension("lock"))
        .unwrap();
    c.get_mut("editor").unwrap().label = "Blocked edit".into();
    assert!(file.save(&c).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!path.with_extension("bak1").exists());
    drop(lock);
    file.save(&c).unwrap();
    assert_eq!(fs::read(path.with_extension("bak1")).unwrap(), before);
}
