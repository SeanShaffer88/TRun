use std::{env, path::PathBuf, process::ExitCode};
use trun::{cli, storage};
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("TRun: {e}");
            ExitCode::FAILURE
        }
    }
}
fn run() -> Result<(), String> {
    let options = cli::parse_cli(env::args())?;
    if options.help {
        println!("TRun 0.1.0\n--popup | --manager\n--validate | --dry-run ID\n--data-dir PATH --clean --log-level error|warn|info|debug\n--select ID (manager selection)");
        return Ok(());
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let root = exe
        .parent()
        .ok_or("TRun has no executable folder")?
        .to_owned();
    let data = if let Some(path) = options.data_dir.clone() {
        if path.is_absolute() {
            path
        } else {
            env::current_dir().map_err(|e| e.to_string())?.join(path)
        }
    } else if root.join("TRun.portable").is_file() {
        root.join("Data")
    } else {
        PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA missing")?).join("TRun")
    };
    let catalog_path = data.join("catalog.json");
    let (file, catalog) = match storage::CatalogFile::open(catalog_path) {
        Ok(v) => v,
        Err(e) => {
            #[cfg(windows)]
            if !options.validate_only && options.dry_run_id.is_none() {
                trun::ui::report_startup_error(&e)
            }
            return Err(e);
        }
    };
    if options.validate_only {
        catalog.validate()?;
        println!("Catalog valid: {} items", catalog.items.len());
        return Ok(());
    }
    #[cfg(windows)]
    {
        if let Some(id) = options.dry_run_id.as_deref() {
            let item = catalog.get(id).ok_or("Unknown catalog ID")?;
            let spec = trun::exec::LaunchSpec::from_item(&root, item)?;
            spec.validate(trun::exec::LaunchModifier::Default)?;
            println!("{}", trun::exec::format_dry_run(&spec));
            return Ok(());
        }
        unsafe {
            windows_sys::Win32::System::Console::FreeConsole();
        }
        trun::ui::run(file, catalog, root, data, options)
    }
    #[cfg(not(windows))]
    {
        let _ = (catalog, file, root, data);
        Err("TRun GUI requires Windows".into())
    }
}
