//! The only process-launch path. No command interpreter, no implicit elevation.
use crate::{
    catalog::{CatalogItem, Elevation, ItemKind, ShowCmd},
    storage::resolve_path,
};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{
        Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW},
        Threading::{
            CreateProcessW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
            STARTUPINFOW,
        },
    },
    UI::{
        Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
        WindowsAndMessaging::{SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL},
    },
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchModifier {
    Default,
    Elevate,
    OpenFolder,
}
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub target: PathBuf,
    pub args: String,
    pub working_dir: PathBuf,
    pub env_overrides: BTreeMap<String, String>,
    pub elevate: bool,
    pub show_cmd: i32,
}
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn local_path(p: &Path) -> bool {
    let s = p.as_os_str().to_string_lossy();
    p.is_absolute()
        && !s.starts_with("\\\\")
        && s.as_bytes().get(1) == Some(&b':')
        && !s.get(2..).is_some_and(|tail| tail.contains(':'))
}
impl LaunchSpec {
    pub fn from_item(root: &Path, i: &CatalogItem) -> Result<Self, String> {
        if i.kind != ItemKind::App {
            return Err("Select an app, not a folder.".into());
        }
        let target = resolve_path(root, i.target.as_deref().ok_or("Missing target")?)?;
        if !local_path(&target) {
            return Err("Choose a local drive target.".into());
        }
        let working_dir = if let Some(dir) = &i.working_dir {
            resolve_path(root, dir)?
        } else {
            target.parent().ok_or("No target parent")?.to_owned()
        };
        if !local_path(&working_dir) {
            return Err("Choose a local working folder.".into());
        }
        Ok(Self {
            target,
            args: i.args.clone().unwrap_or_default(),
            working_dir,
            env_overrides: i.env_overrides.clone(),
            elevate: i.elevation == Elevation::Admin,
            show_cmd: match i.show_cmd {
                ShowCmd::Normal => SW_SHOWNORMAL,
                ShowCmd::Minimized => SW_SHOWMINNOACTIVE,
                ShowCmd::Hidden => SW_HIDE,
            },
        })
    }
    fn executable(&self) -> bool {
        self.target
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
    }
    pub fn validate(&self, modifier: LaunchModifier) -> Result<(), String> {
        if modifier == LaunchModifier::OpenFolder {
            if self.target.parent().is_some_and(Path::is_dir) {
                return Ok(());
            }
            return Err("Target folder is unavailable.".into());
        }
        if !self.target.exists() {
            return Err("Target is unavailable.".into());
        }
        if !self.working_dir.is_dir() {
            return Err("Working folder is unavailable.".into());
        }
        if !self.env_overrides.is_empty()
            && (!self.executable() || self.elevate || modifier == LaunchModifier::Elevate)
        {
            return Err("Environment overrides require a normal .exe launch; elevated or associated-file launches do not support them.".into());
        }
        if (self.elevate || modifier == LaunchModifier::Elevate) && !self.executable() {
            return Err("Elevation requires an explicit .exe target.".into());
        }
        if self.target.is_dir() && !self.args.is_empty() {
            return Err("Folder targets do not accept arguments.".into());
        }
        Ok(())
    }
}
/// Preserve the inherited UTF-16 entries, including drive-current-directory variables, and replace keys case-insensitively.
pub fn build_env_block(overrides: &BTreeMap<String, String>) -> Result<Vec<u16>, String> {
    let mut map: BTreeMap<String, Vec<u16>> = BTreeMap::new();
    unsafe {
        let env = GetEnvironmentStringsW();
        if env.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut p = env;
        loop {
            let mut len = 0;
            while *p.add(len) != 0 {
                len += 1;
            }
            if len == 0 {
                break;
            }
            let raw = std::slice::from_raw_parts(p, len);
            let offset = usize::from(raw[0] == b'=' as u16);
            if let Some(eq) = raw[offset..].iter().position(|&n| n == b'=' as u16) {
                let key = String::from_utf16_lossy(&raw[..offset + eq]).to_uppercase();
                map.insert(key, raw.to_vec());
            }
            p = p.add(len + 1);
        }
        FreeEnvironmentStringsW(env);
    }
    for (k, v) in overrides {
        map.insert(
            k.to_uppercase(),
            format!("{k}={v}").encode_utf16().collect(),
        );
    }
    let mut block = Vec::new();
    for value in map.into_values() {
        block.extend(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0)
    }
    block.push(0);
    if block.len() > 1024 * 1024 {
        return Err("Environment block exceeds TRun's 1 MiB limit.".into());
    }
    Ok(block)
}
pub fn format_dry_run(s: &LaunchSpec) -> String {
    format!(
        "target={}\nworking_dir={}\nelevate={}\nshow={}\nargs={}\nenvironment_keys={:?}",
        s.target.display(),
        s.working_dir.display(),
        s.elevate,
        s.show_cmd,
        s.args,
        s.env_overrides.keys().collect::<Vec<_>>()
    )
}
pub fn launch_item(s: &LaunchSpec, modifier: LaunchModifier) -> Result<(), String> {
    s.validate(modifier)?;
    if modifier == LaunchModifier::OpenFolder {
        let p = s.target.parent().ok_or("No target parent")?;
        return shell_open(p, "", p, false, SW_SHOWNORMAL);
    }
    let elevate = s.elevate || modifier == LaunchModifier::Elevate;
    if s.executable() && !elevate {
        let file = wide(s.target.as_os_str());
        let dir = wide(s.working_dir.as_os_str());
        let mut cmd = Vec::<u16>::new();
        cmd.push(b'"' as u16);
        cmd.extend(s.target.as_os_str().encode_wide());
        cmd.push(b'"' as u16);
        if !s.args.is_empty() {
            cmd.push(b' ' as u16);
            cmd.extend(s.args.encode_utf16())
        }
        cmd.push(0);
        if cmd.len() > 32767 {
            return Err("Windows command line exceeds 32767 UTF-16 characters.".into());
        }
        let mut environment = if s.env_overrides.is_empty() {
            None
        } else {
            Some(build_env_block(&s.env_overrides)?)
        };
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESHOWWINDOW;
        startup.wShowWindow = s.show_cmd as u16;
        let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                file.as_ptr(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT,
                environment
                    .as_mut()
                    .map_or(null_mut(), |e| e.as_mut_ptr().cast()),
                dir.as_ptr(),
                &startup,
                &mut info,
            )
        };
        if ok == 0 {
            return Err(format!(
                "CreateProcess: {}",
                std::io::Error::last_os_error()
            ));
        }
        unsafe {
            CloseHandle(info.hThread);
            CloseHandle(info.hProcess);
        }
        Ok(())
    } else {
        shell_open(&s.target, &s.args, &s.working_dir, elevate, s.show_cmd)
    }
}
fn shell_open(file: &Path, args: &str, dir: &Path, elevate: bool, show: i32) -> Result<(), String> {
    let verb = wide(OsStr::new(if elevate { "runas" } else { "open" }));
    let file = wide(file.as_os_str());
    let args = wide(OsStr::new(args));
    let dir = wide(dir.as_os_str());
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = if args.len() == 1 {
        null()
    } else {
        args.as_ptr()
    };
    info.lpDirectory = dir.as_ptr();
    info.nShow = show;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(format!(
            "Windows could not open target: {}",
            std::io::Error::last_os_error()
        ));
    }
    if !info.hProcess.is_null() {
        unsafe {
            CloseHandle(info.hProcess);
        }
    }
    Ok(())
}
/// Test helper: decode an environment block without reading any external files.
pub fn environment_entries(block: &[u16]) -> Vec<OsString> {
    block
        .split(|x| *x == 0)
        .filter(|s| !s.is_empty())
        .map(OsString::from_wide)
        .collect()
}
