//! The catalog is the only persistent launch authority; folders cannot be executed.
use std::collections::{BTreeMap, BTreeSet};
pub const CATALOG_SCHEMA_VERSION: u32 = 1;
pub const MAX_ITEMS: usize = 2048;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    App,
    Folder,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    Normal,
    Admin,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowCmd {
    Normal,
    Minimized,
    Hidden,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    pub id: String,
    pub parent_id: Option<String>,
    pub kind: ItemKind,
    pub label: String,
    pub icon_path: Option<String>,
    pub icon_index: i32,
    pub target: Option<String>,
    pub args: Option<String>,
    pub working_dir: Option<String>,
    pub env_overrides: BTreeMap<String, String>,
    pub elevation: Elevation,
    pub show_cmd: ShowCmd,
    pub hotkey: Option<String>,
}
impl CatalogItem {
    pub fn new_app(id: &str, label: &str, target: &str) -> Self {
        Self {
            id: id.into(),
            parent_id: None,
            kind: ItemKind::App,
            label: label.into(),
            icon_path: None,
            icon_index: 0,
            target: Some(target.into()),
            args: None,
            working_dir: None,
            env_overrides: BTreeMap::new(),
            elevation: Elevation::Normal,
            show_cmd: ShowCmd::Normal,
            hotkey: None,
        }
    }
    pub fn new_folder(id: &str, label: &str) -> Self {
        let mut v = Self::new_app(id, label, "");
        v.kind = ItemKind::Folder;
        v.target = None;
        v
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub schema_version: u32,
    pub items: Vec<CatalogItem>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self {
            schema_version: CATALOG_SCHEMA_VERSION,
            items: vec![],
        }
    }
}
fn limited(s: &str, max: usize) -> bool {
    !s.contains('\0') && s.encode_utf16().count() <= max
}
pub fn hotkey_code(s: &str) -> Option<u32> {
    let suffix = s.strip_prefix("Ctrl+Alt+")?;
    let mut chars = suffix.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && (ch.is_ascii_uppercase() || ch.is_ascii_digit()) {
        Some(ch as u32)
    } else {
        None
    }
}
impl Catalog {
    pub fn get(&self, id: &str) -> Option<&CatalogItem> {
        self.items.iter().find(|i| i.id == id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut CatalogItem> {
        self.items.iter_mut().find(|i| i.id == id)
    }
    pub fn next_id(&self) -> String {
        (1u32..)
            .map(|n| format!("item-{n}"))
            .find(|id| self.get(id).is_none())
            .unwrap()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != CATALOG_SCHEMA_VERSION {
            return Err("Unsupported catalog schema".into());
        }
        if self.items.len() > MAX_ITEMS {
            return Err("Catalog exceeds 2048 items".into());
        }
        let mut ids = BTreeMap::new();
        let mut hotkeys = BTreeSet::new();
        let mut bytes = 0usize;
        for i in &self.items {
            bytes = bytes.saturating_add(
                i.id.len() + i.label.len() + i.parent_id.as_ref().map_or(0, String::len),
            );
            if i.id.is_empty()
                || i.id.len() > 80
                || !i
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || ids.insert(i.id.as_str(), i).is_some()
            {
                return Err("Invalid or duplicate catalog ID".into());
            }
            if i.label.trim().is_empty()
                || !limited(&i.label, 160)
                || i.label.chars().any(char::is_control)
            {
                return Err(format!("Invalid label for {}", i.id));
            }
            for f in [&i.target, &i.args, &i.working_dir, &i.icon_path] {
                bytes = bytes.saturating_add(f.as_ref().map_or(0, String::len));
                if f.as_deref().is_some_and(|s| !limited(s, 16000)) {
                    return Err("Catalog text field exceeds limit or contains NUL".into());
                }
            }
            if i.kind == ItemKind::App {
                if i.target.as_deref().is_none_or(|s| s.trim().is_empty()) {
                    return Err(format!("{} needs a target", i.label));
                }
                if i.env_overrides.len() > 64 {
                    return Err("Too many environment overrides".into());
                }
                let mut keys = BTreeSet::new();
                for (k, v) in &i.env_overrides {
                    bytes = bytes.saturating_add(k.len() + v.len());
                    if k.is_empty()
                        || k.contains('=')
                        || k.chars().any(char::is_control)
                        || !limited(k, 255)
                        || !limited(v, 8000)
                        || !keys.insert(k.to_uppercase())
                    {
                        return Err("Invalid or duplicate environment key".into());
                    }
                }
                if let Some(key) = &i.hotkey {
                    if !hotkeys
                        .insert(hotkey_code(key).ok_or("Hotkey must be Ctrl+Alt+A-Z or 0-9")?)
                    {
                        return Err("Duplicate hotkey".into());
                    }
                }
            } else if i.target.is_some()
                || i.args.is_some()
                || i.working_dir.is_some()
                || !i.env_overrides.is_empty()
                || i.hotkey.is_some()
                || i.elevation != Elevation::Normal
                || i.show_cmd != ShowCmd::Normal
            {
                return Err("Folder contains launch settings".into());
            }
        }
        if bytes > 4 * 1024 * 1024 {
            return Err("Catalog text exceeds the 4 MiB editing budget".into());
        }
        for i in &self.items {
            let mut p = i.parent_id.as_deref();
            let mut seen = BTreeSet::from([i.id.as_str()]);
            while let Some(id) = p {
                if seen.len() > 32 || !seen.insert(id) {
                    return Err("Folder cycle or depth exceeds 32".into());
                }
                let parent = ids.get(id).ok_or("Unknown parent folder")?;
                if parent.kind != ItemKind::Folder {
                    return Err("Parent must be a folder".into());
                }
                p = parent.parent_id.as_deref();
            }
        }
        Ok(())
    }
    pub fn breadcrumb(&self, i: &CatalogItem) -> String {
        let mut names = vec![i.label.as_str()];
        let mut p = i.parent_id.as_deref();
        for _ in 0..32 {
            let Some(parent) = p.and_then(|id| self.get(id)) else {
                break;
            };
            names.push(&parent.label);
            p = parent.parent_id.as_deref();
        }
        names.reverse();
        names.join(" / ")
    }
    pub fn remove_branch(&mut self, id: &str) {
        let mut removed = BTreeSet::from([id.to_owned()]);
        loop {
            let before = removed.len();
            for item in &self.items {
                if item.parent_id.as_ref().is_some_and(|p| removed.contains(p)) {
                    removed.insert(item.id.clone());
                }
            }
            if removed.len() == before {
                break;
            }
        }
        self.items.retain(|i| !removed.contains(&i.id));
    }
}
