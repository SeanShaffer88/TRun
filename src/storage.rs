//! Portable catalog JSON with bounded backups and optimistic, exclusively locked saves.
use crate::{
    catalog::*,
    json::{self, Value as V},
};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
fn field(m: &mut BTreeMap<String, V>, name: &str) -> Result<V, String> {
    m.remove(name)
        .ok_or_else(|| format!("Missing field {name}"))
}
fn opt(m: &mut BTreeMap<String, V>, name: &str) -> Result<Option<String>, String> {
    match m.remove(name).unwrap_or(V::Null) {
        V::Null => Ok(None),
        v => Ok(Some(v.string()?)),
    }
}
fn string(m: &mut BTreeMap<String, V>, name: &str) -> Result<String, String> {
    field(m, name)?.string()
}
fn default_string(m: &mut BTreeMap<String, V>, name: &str, d: &str) -> Result<String, String> {
    Ok(opt(m, name)?.unwrap_or_else(|| d.into()))
}
fn expect_empty(m: BTreeMap<String, V>) -> Result<(), String> {
    if m.is_empty() {
        Ok(())
    } else {
        Err(format!("Unsupported field {}", m.keys().next().unwrap()))
    }
}
pub fn decode(raw: &str) -> Result<Catalog, String> {
    let mut root = json::parse(raw)?.obj()?;
    let schema_version = u32::try_from(field(&mut root, "schema_version")?.int()?)
        .map_err(|_| "Bad schema version")?;
    let values = field(&mut root, "items")?.arr()?;
    expect_empty(root)?;
    if values.len() > MAX_ITEMS {
        return Err("Too many catalog items".into());
    }
    let mut items = Vec::with_capacity(values.len());
    for v in values {
        let mut m = v.obj()?;
        let id = string(&mut m, "id")?;
        let label = string(&mut m, "label")?;
        let kind = match string(&mut m, "kind")?.to_ascii_lowercase().as_str() {
            "app" => ItemKind::App,
            "folder" => ItemKind::Folder,
            _ => return Err("Invalid kind".into()),
        };
        let parent_id = opt(&mut m, "parent_id")?;
        let icon_path = opt(&mut m, "icon_path")?;
        let icon_index = i32::try_from(m.remove("icon_index").unwrap_or(V::Int(0)).int()?)
            .map_err(|_| "Icon index out of range")?;
        let target = opt(&mut m, "target")?;
        let args = opt(&mut m, "args")?;
        let working_dir = opt(&mut m, "working_dir")?;
        let env_overrides = m
            .remove("env_overrides")
            .unwrap_or(V::Obj(BTreeMap::new()))
            .obj()?
            .into_iter()
            .map(|(k, v)| Ok((k, v.string()?)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let elevation = match default_string(&mut m, "elevation", "normal")?
            .to_ascii_lowercase()
            .as_str()
        {
            "normal" => Elevation::Normal,
            "admin" => Elevation::Admin,
            _ => return Err("Invalid elevation".into()),
        };
        let show_cmd = match default_string(&mut m, "show_cmd", "normal")?
            .to_ascii_lowercase()
            .as_str()
        {
            "normal" => ShowCmd::Normal,
            "minimized" => ShowCmd::Minimized,
            "hidden" => ShowCmd::Hidden,
            _ => return Err("Invalid show command".into()),
        };
        let hotkey = opt(&mut m, "hotkey")?;
        expect_empty(m)?;
        items.push(CatalogItem {
            id,
            parent_id,
            kind,
            label,
            icon_path,
            icon_index,
            target,
            args,
            working_dir,
            env_overrides,
            elevation,
            show_cmd,
            hotkey,
        });
    }
    let c = Catalog {
        schema_version,
        items,
    };
    c.validate()?;
    Ok(c)
}
pub fn encode(c: &Catalog) -> String {
    fn s(v: &str) -> V {
        V::Str(v.into())
    }
    fn o(v: &Option<String>) -> V {
        v.as_ref().map_or(V::Null, |x| s(x))
    }
    let items = c
        .items
        .iter()
        .map(|i| {
            V::Obj(BTreeMap::from([
                ("id".into(), s(&i.id)),
                ("label".into(), s(&i.label)),
                ("parent_id".into(), o(&i.parent_id)),
                (
                    "kind".into(),
                    s(if i.kind == ItemKind::App {
                        "app"
                    } else {
                        "folder"
                    }),
                ),
                ("icon_path".into(), o(&i.icon_path)),
                ("icon_index".into(), V::Int(i.icon_index as i64)),
                ("target".into(), o(&i.target)),
                ("args".into(), o(&i.args)),
                ("working_dir".into(), o(&i.working_dir)),
                (
                    "env_overrides".into(),
                    V::Obj(
                        i.env_overrides
                            .iter()
                            .map(|(k, v)| (k.clone(), s(v)))
                            .collect(),
                    ),
                ),
                (
                    "elevation".into(),
                    s(if i.elevation == Elevation::Admin {
                        "admin"
                    } else {
                        "normal"
                    }),
                ),
                (
                    "show_cmd".into(),
                    s(match i.show_cmd {
                        ShowCmd::Normal => "normal",
                        ShowCmd::Minimized => "minimized",
                        ShowCmd::Hidden => "hidden",
                    }),
                ),
                ("hotkey".into(), o(&i.hotkey)),
            ]))
        })
        .collect();
    json::stringify(&V::Obj(BTreeMap::from([
        ("schema_version".into(), V::Int(c.schema_version as i64)),
        ("items".into(), V::Arr(items)),
    ])))
}
fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::File::open(path) {
        Ok(f) => {
            let mut b = Vec::new();
            f.take((json::MAX_BYTES + 1) as u64)
                .read_to_end(&mut b)
                .map_err(|e| e.to_string())?;
            if b.len() > json::MAX_BYTES {
                return Err("Catalog exceeds 8 MiB".into());
            }
            Ok(Some(b))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
pub struct CatalogFile {
    path: PathBuf,
    baseline: Option<Vec<u8>>,
}
impl CatalogFile {
    pub fn open(path: PathBuf) -> Result<(Self, Catalog), String> {
        let baseline = read_bytes(&path)?;
        let c = if let Some(bytes) = &baseline {
            decode(std::str::from_utf8(bytes).map_err(|_| "Catalog is not UTF-8")?)?
        } else {
            Catalog::default()
        };
        Ok((Self { path, baseline }, c))
    }
    pub fn save(&mut self, c: &Catalog) -> Result<(), String> {
        c.validate()?;
        let bytes = encode(c).into_bytes();
        if bytes.len() > json::MAX_BYTES {
            return Err("Catalog exceeds 8 MiB".into());
        }
        fs::create_dir_all(self.path.parent().ok_or("No catalog directory")?)
            .map_err(|e| e.to_string())?;
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        opts.share_mode(0);
        let _lock = opts
            .open(self.path.with_extension("lock"))
            .map_err(|e| format!("Catalog is busy: {e}"))?;
        if read_bytes(&self.path)? != self.baseline {
            return Err("Catalog changed on disk. Reopen TRun before saving.".into());
        }
        if self.baseline.as_deref() == Some(bytes.as_slice()) {
            return Ok(());
        }
        if let Some(previous) = &self.baseline {
            for n in (1..=2).rev() {
                let from = self.path.with_extension(format!("bak{n}"));
                if let Some(b) = read_bytes(&from)? {
                    atomic_write(&self.path.with_extension(format!("bak{}", n + 1)), &b)?
                }
            }
            atomic_write(&self.path.with_extension("bak1"), previous)?;
        }
        atomic_write(&self.path, &bytes)?;
        self.baseline = Some(bytes);
        Ok(())
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("No parent directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let tmp = dir.join(format!(".trun-{}-{nonce}.partial", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}
pub fn resolve_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let drive = root
        .components()
        .next()
        .map(|p| p.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_default();
    let expanded = raw
        .replace("%TRUN_ROOT%", &root.to_string_lossy())
        .replace("%TRUN_DRIVE%", &drive);
    if expanded.contains('\0') || expanded.trim().is_empty() {
        return Err("Invalid path".into());
    }
    let p = PathBuf::from(expanded);
    if (p.has_root() || matches!(p.components().next(), Some(std::path::Component::Prefix(_))))
        && !p.is_absolute()
    {
        return Err("Drive-relative or rooted relative paths are not supported".into());
    }
    Ok(if p.is_absolute() { p } else { root.join(p) })
}
