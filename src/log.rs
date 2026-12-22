use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
}

pub struct RotatingLogger {
    log_path: PathBuf,
    max_bytes: u64,
    max_archives: usize,
    min_level: LogLevel,
    inner: Mutex<()>,
}

impl RotatingLogger {
    pub fn new(
        data_dir: &Path,
        max_bytes: u64,
        max_archives: usize,
        min_level: LogLevel,
    ) -> io::Result<Self> {
        let logs = data_dir.join("logs");
        fs::create_dir_all(&logs)?;
        Ok(Self {
            log_path: logs.join("trun.log"),
            max_bytes: max_bytes.max(4096),
            max_archives,
            min_level,
            inner: Mutex::new(()),
        })
    }
    pub fn log(&self, level: LogLevel, message: &str) {
        if level > self.min_level {
            return;
        }
        let Ok(_g) = self.inner.lock() else {
            return;
        };
        let sanitized: String = message
            .chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
            .collect();
        let line = format!(
            "{} [{}] {}\r\n",
            unix_epoch_secs(),
            level.as_str(),
            sanitized
        );
        let len = fs::metadata(&self.log_path).map(|m| m.len()).unwrap_or(0);
        if len.saturating_add(line.len() as u64) > self.max_bytes {
            let _ = self.rotate_locked();
        }
        if let Ok(mut f) = self.open_append() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    pub fn info(&self, m: &str) {
        self.log(LogLevel::Info, m);
    }
    pub fn warn(&self, m: &str) {
        self.log(LogLevel::Warn, m);
    }
    pub fn error(&self, m: &str) {
        self.log(LogLevel::Error, m);
    }
    fn open_append(&self) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
    }
    fn rotate_locked(&self) -> io::Result<()> {
        if self.max_archives == 0 {
            let _ = fs::remove_file(&self.log_path);
            return Ok(());
        }
        for idx in (1..self.max_archives).rev() {
            let older = archive_path(&self.log_path, idx + 1);
            let newer = archive_path(&self.log_path, idx);
            if newer.exists() {
                if older.exists() {
                    let _ = fs::remove_file(&older);
                }
                fs::rename(&newer, &older)?;
            }
        }
        let first = archive_path(&self.log_path, 1);
        if first.exists() {
            let _ = fs::remove_file(&first);
        }
        if self.log_path.exists() {
            fs::rename(&self.log_path, &first)?;
        }
        Ok(())
    }
}

fn archive_path(base: &Path, index: usize) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(format!(".{index}"));
    PathBuf::from(os)
}

fn unix_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
