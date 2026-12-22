use std::path::PathBuf;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    Popup,
    Manager,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub start_mode: StartMode,
    pub validate_only: bool,
    pub dry_run_id: Option<String>,
    pub clean_state: bool,
    pub log_level: Option<LogLevel>,
    pub data_dir: Option<PathBuf>,
    pub select: Option<String>,
    pub help: bool,
}
impl Default for CliOptions {
    fn default() -> Self {
        Self {
            start_mode: StartMode::Popup,
            validate_only: false,
            dry_run_id: None,
            clean_state: false,
            log_level: None,
            data_dir: None,
            select: None,
            help: false,
        }
    }
}
pub fn parse_cli<I: IntoIterator<Item = String>>(args: I) -> Result<CliOptions, String> {
    let mut o = CliOptions::default();
    let mut it = args.into_iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--manager" => o.start_mode = StartMode::Manager,
            "--popup" => o.start_mode = StartMode::Popup,
            "--validate" => o.validate_only = true,
            "--clean" => o.clean_state = true,
            "--help" | "-h" => o.help = true,
            "--dry-run" => o.dry_run_id = Some(it.next().ok_or("--dry-run requires ID")?),
            "--data-dir" => {
                o.data_dir = Some(PathBuf::from(it.next().ok_or("--data-dir requires path")?))
            }
            "--select" => o.select = Some(it.next().ok_or("--select requires ID")?),
            "--log-level" => {
                o.log_level = Some(match it.next().as_deref() {
                    Some("error") => LogLevel::Error,
                    Some("warn") => LogLevel::Warn,
                    Some("info") => LogLevel::Info,
                    Some("debug") => LogLevel::Debug,
                    _ => return Err("Expected error|warn|info|debug".into()),
                })
            }
            _ => return Err(format!("Unknown flag: {a}")),
        }
    }
    if o.validate_only && o.dry_run_id.is_some() {
        return Err("--validate and --dry-run are exclusive".into());
    }
    Ok(o)
}
