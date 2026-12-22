//! One native Win32 window with two modes. RefCell prevents synchronous control
//! notifications from re-entering mutable manager state during a refresh.
use crate::{
    app_state::{ranked, UndoStack},
    catalog::*,
    cli::{CliOptions, StartMode},
    exec::{self, LaunchModifier, LaunchSpec},
    json::{self, Value as V},
    log::{LogLevel, RotatingLogger},
    storage::{self, CatalogFile},
};
use std::os::windows::ffi::OsStrExt;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::*, Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};
const SEARCH: i32 = 100;
const RESULTS: i32 = 101;
const STATUS: i32 = 102;
const ADD_APP: i32 = 103;
const ADD_FOLDER: i32 = 104;
const LAUNCH: i32 = 105;
const MODE: i32 = 106;
const APPLY: i32 = 107;
const SAVE: i32 = 108;
const UNDO: i32 = 109;
const REDO: i32 = 110;
const DELETE: i32 = 111;
const BROWSE: i32 = 112;
const LABEL: i32 = 120;
const TARGET: i32 = 121;
const ARGS: i32 = 122;
const WORKDIR: i32 = 123;
const PARENT: i32 = 124;
const ADMIN: i32 = 125;
const SHOW: i32 = 126;
const ICON: i32 = 127;
const INDEX: i32 = 128;
const HOTKEY: i32 = 129;
const ENV: i32 = 130;
const ENV_ADD: i32 = 131;
const ENV_DEL: i32 = 132;
const ICON_PREVIEW: i32 = 133;
const RESULTS_CAPTION: i32 = 134;
const STATIC_BASE: i32 = 200;
const FIELDS: [i32; 10] = [
    LABEL, TARGET, ARGS, WORKDIR, PARENT, ADMIN, SHOW, ICON, INDEX, HOTKEY,
];
const APP_FIELDS: [i32; 10] = [
    TARGET, ARGS, WORKDIR, ADMIN, SHOW, HOTKEY, ENV, BROWSE, ENV_ADD, ENV_DEL,
];
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn wp(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
unsafe fn msg(h: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    SendMessageW(h, m, a, b)
}
unsafe fn set(h: HWND, s: &str) {
    SetWindowTextW(h, w(s).as_ptr());
}
unsafe fn text(h: HWND) -> String {
    let n = GetWindowTextLengthW(h).clamp(0, 65535);
    let mut b = vec![0; n as usize + 1];
    let n = GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32).max(0);
    String::from_utf16_lossy(&b[..n as usize])
}
unsafe fn notify(h: HWND, s: &str) {
    MessageBoxW(h, w(s).as_ptr(), w("TRun").as_ptr(), MB_OK | MB_ICONWARNING);
}
pub fn report_startup_error(s: &str) {
    unsafe { notify(null_mut(), s) }
}
unsafe fn confirm(h: HWND, s: &str) -> bool {
    MessageBoxW(
        h,
        w(s).as_ptr(),
        w("TRun").as_ptr(),
        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    ) == IDYES
}
unsafe fn ctrl(h: HWND, id: i32) -> HWND {
    GetDlgItem(h, id)
}
unsafe fn put(h: HWND, id: i32, s: &str) {
    set(ctrl(h, id), s)
}
unsafe fn get(h: HWND, id: i32) -> String {
    text(ctrl(h, id))
}
unsafe fn place(h: HWND, id: i32, x: i32, y: i32, width: i32, height: i32) {
    let child = ctrl(h, id);
    if !child.is_null() {
        MoveWindow(child, x, y, width.max(1), height.max(1), 1);
    }
}
unsafe fn selection(h: HWND, id: i32) -> Option<usize> {
    let v = msg(ctrl(h, id), CB_GETCURSEL, 0, 0);
    usize::try_from(v).ok()
}
unsafe fn combo(h: HWND, id: i32, values: impl IntoIterator<Item = String>, chosen: usize) {
    let c = ctrl(h, id);
    msg(c, CB_RESETCONTENT, 0, 0);
    for s in values {
        msg(c, CB_ADDSTRING, 0, w(&s).as_ptr() as isize);
    }
    msg(c, CB_SETCURSEL, chosen, 0);
}
fn option_string(s: String) -> Option<String> {
    if s.trim().is_empty() {
        None
    } else {
        Some(s)
    }
}
fn parent_for(c: &Catalog, id: Option<&str>) -> Option<String> {
    let i = c.get(id?)?;
    if i.kind == ItemKind::Folder {
        Some(i.id.clone())
    } else {
        i.parent_id.clone()
    }
}
#[derive(Clone, Copy)]
struct Bounds {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    maximized: bool,
}
fn load_bounds(path: &Path) -> Option<Bounds> {
    let data = std::fs::read_to_string(path).ok()?;
    let a = json::parse(&data).ok()?.obj().ok()?;
    let f = |name: &str| i32::try_from(a.get(name)?.clone().int().ok()?).ok();
    Some(Bounds {
        x: f("x")?,
        y: f("y")?,
        w: f("width")?,
        h: f("height")?,
        maximized: matches!(a.get("maximized"), Some(V::Bool(true))),
    })
}
unsafe fn monitor_info(mon: HMONITOR) -> MONITORINFO {
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        mi.rcWork = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        mi.rcMonitor = mi.rcWork;
    }
    mi
}
unsafe fn work_area(h: HWND) -> RECT {
    monitor_info(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)).rcWork
}
unsafe fn fit(h: HWND, b: Option<Bounds>, mode: StartMode) {
    let area = if let Some(b) = b {
        let r = RECT {
            left: b.x,
            top: b.y,
            right: b.x.saturating_add(b.w.max(1)),
            bottom: b.y.saturating_add(b.h.max(1)),
        };
        monitor_info(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)).rcWork
    } else {
        work_area(h)
    };
    let dpi = GetDpiForWindow(h).max(96);
    let s = |x: i32| x * (dpi as i32) / 96;
    let (dw, dh) = if mode == StartMode::Manager {
        (s(960), s(660))
    } else {
        (s(440), s(460))
    };
    let work_w = (area.right - area.left).max(1);
    let work_h = (area.bottom - area.top).max(1);
    let (min_w, min_h) = if mode == StartMode::Manager {
        (s(760), s(490))
    } else {
        (s(300), s(220))
    };
    let b = b.unwrap_or(Bounds {
        x: area.left + (work_w - dw) / 2,
        y: area.top + (work_h - dh) / 2,
        w: dw,
        h: dh,
        maximized: false,
    });
    let width = b.w.clamp(min_w.min(work_w), work_w);
    let height = b.h.clamp(min_h.min(work_h), work_h);
    SetWindowPos(
        h,
        null_mut(),
        b.x.clamp(area.left, area.right - width),
        b.y.clamp(area.top, area.bottom - height),
        width,
        height,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}
unsafe fn capture_bounds(h: HWND) -> Option<Bounds> {
    let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(h, &mut wp) == 0 {
        return None;
    }
    let r = wp.rcNormalPosition;
    // WINDOWPLACEMENT for ordinary top-level windows uses work-area coordinates.
    // Capture screen coordinates when not maximized; for maximized retain normal rectangle.
    let mut screen = r;
    if !matches!(wp.showCmd as i32, SW_SHOWMAXIMIZED | SW_SHOWMINIMIZED) {
        GetWindowRect(h, &mut screen);
    } else {
        let mi = monitor_info(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST));
        let dx = mi.rcWork.left - mi.rcMonitor.left;
        let dy = mi.rcWork.top - mi.rcMonitor.top;
        screen.left += dx;
        screen.right += dx;
        screen.top += dy;
        screen.bottom += dy;
    }
    Some(Bounds {
        x: screen.left,
        y: screen.top,
        w: screen.right - screen.left,
        h: screen.bottom - screen.top,
        maximized: wp.showCmd as i32 == SW_SHOWMAXIMIZED,
    })
}
struct App {
    accessibility: Option<crate::accessibility::Names>,
    hwnd: HWND,
    instance: HINSTANCE,
    root: PathBuf,
    data: PathBuf,
    file: CatalogFile,
    catalog: Catalog,
    saved: Catalog,
    undo: UndoStack,
    mode: StartMode,
    selected: Option<String>,
    matches: Vec<String>,
    parents: Vec<Option<String>>,
    form_dirty: bool,
    manager_bounds: Option<Bounds>,
    splitter: i32,
    drag: bool,
    font: HFONT,
    icon: HICON,
    registered: Vec<(i32, String)>,
    logger: Option<RotatingLogger>,
}
impl App {
    unsafe fn add(
        &self,
        id: i32,
        class: &str,
        caption: &str,
        style: u32,
        ex: u32,
    ) -> Result<HWND, String> {
        let h = CreateWindowExW(
            ex,
            w(class).as_ptr(),
            w(caption).as_ptr(),
            style | WS_CHILD | WS_VISIBLE,
            0,
            0,
            1,
            1,
            self.hwnd,
            id as usize as HMENU,
            self.instance,
            null_mut(),
        );
        if h.is_null() {
            return Err(format!(
                "Cannot create {class} control {id}: {}",
                std::io::Error::last_os_error()
            ));
        }
        msg(h, WM_SETFONT, self.font as usize, 1);
        if let Some(names) = &self.accessibility {
            if let Some(name) = match id {
                SEARCH => Some("Find an app"),
                RESULTS => Some(if self.mode == StartMode::Popup {
                    "Matching applications"
                } else {
                    "Catalog tree"
                }),
                LABEL => Some("Label"),
                TARGET => Some("Target"),
                ARGS => Some("Arguments"),
                WORKDIR => Some("Working folder"),
                PARENT => Some("Parent folder"),
                SHOW => Some("Window mode"),
                ICON => Some("Icon path"),
                INDEX => Some("Icon index"),
                HOTKEY => Some("Hotkey"),
                ENV => Some("Environment overrides"),
                ICON_PREVIEW => Some("Icon preview"),
                _ => None,
            } {
                names.annotate(h, name);
            }
        }
        Ok(h)
    }
    unsafe fn button(&self, id: i32, name: &str) -> Result<(), String> {
        self.add(id, "BUTTON", name, WS_TABSTOP | BS_PUSHBUTTON as u32, 0)?;
        Ok(())
    }
    unsafe fn edit(&self, id: i32, multi: bool) -> Result<(), String> {
        let styles = if multi {
            ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | WS_VSCROLL as i32
        } else {
            ES_AUTOHSCROLL
        };
        let h = self.add(id, "EDIT", "", WS_TABSTOP | styles as u32, WS_EX_CLIENTEDGE)?;
        msg(h, EM_SETLIMITTEXT, if multi { 60000 } else { 16000 }, 0);
        Ok(())
    }
    unsafe fn clear_children(&mut self) {
        loop {
            let child = GetWindow(self.hwnd, GW_CHILD);
            if child.is_null() {
                break;
            }
            if let Some(names) = &self.accessibility {
                names.clear(child);
            }
            DestroyWindow(child);
        }
        if !self.icon.is_null() {
            DestroyIcon(self.icon);
            self.icon = null_mut();
        }
        if !self.font.is_null() {
            DeleteObject(self.font);
            self.font = null_mut()
        }
    }
    unsafe fn make_font(&mut self) {
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        self.font = CreateFontW(
            -((14 * dpi + 48) / 96),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            w("Segoe UI").as_ptr(),
        );
        if self.font.is_null() {
            self.font = GetStockObject(DEFAULT_GUI_FONT) as HFONT;
        }
    }
    unsafe fn build(&mut self) -> Result<(), String> {
        self.clear_children();
        self.make_font();
        set(
            self.hwnd,
            if self.mode == StartMode::Manager {
                "TRun — Catalog Manager"
            } else {
                "TRun — Quick Launch"
            },
        );
        self.edit(SEARCH, false)?;
        msg(
            ctrl(self.hwnd, SEARCH),
            EM_SETCUEBANNER,
            1,
            w("Type to find an app...").as_ptr() as isize,
        );
        if self.mode == StartMode::Popup {
            self.add(RESULTS_CAPTION, "STATIC", "Matching applications", 0, 0)?;
            self.add(
                RESULTS,
                "LISTBOX",
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | (LBS_NOTIFY | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT) as u32,
                WS_EX_CLIENTEDGE,
            )?;
            self.button(MODE, "Manage · F2")?;
            self.button(LAUNCH, "Launch · Enter")?;
        } else {
            for (id, name) in [
                (ADD_APP, "Add app"),
                (ADD_FOLDER, "Add folder"),
                (LAUNCH, "Launch"),
                (MODE, "Quick launch"),
            ] {
                self.button(id, name)?;
            }
            self.add(RESULTS_CAPTION, "STATIC", "Catalog tree", 0, 0)?;
            self.add(
                RESULTS,
                "SysTreeView32",
                "",
                WS_TABSTOP
                    | WS_BORDER
                    | TVS_HASLINES
                    | TVS_HASBUTTONS
                    | TVS_LINESATROOT
                    | TVS_SHOWSELALWAYS,
                0,
            )?;
            for (index, (id, label)) in [
                (LABEL, "Label"),
                (TARGET, "Target"),
                (ARGS, "Arguments"),
                (WORKDIR, "Working folder"),
                (PARENT, "Parent folder"),
                (ADMIN, "Run mode"),
                (SHOW, "Window mode"),
                (ICON, "Icon path"),
                (INDEX, "Icon index"),
                (HOTKEY, "Hotkey"),
            ]
            .into_iter()
            .enumerate()
            {
                self.add(STATIC_BASE + index as i32, "STATIC", label, 0, 0)?;
                match id {
                    PARENT | SHOW => {
                        self.add(
                            id,
                            "COMBOBOX",
                            "",
                            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                            0,
                        )?;
                    }
                    ADMIN => {
                        self.add(
                            id,
                            "BUTTON",
                            "Request administrator (UAC)",
                            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                            0,
                        )?;
                    }
                    _ => {
                        self.edit(id, false)?;
                    }
                }
                if id == TARGET {
                    self.button(BROWSE, "Browse")?;
                }
                if id == ICON {
                    self.add(ICON_PREVIEW, "STATIC", "", 3, 0)?;
                }
            }
            self.add(
                STATIC_BASE + 10,
                "STATIC",
                "Environment (KEY=VALUE, one per line)",
                0,
                0,
            )?;
            self.edit(ENV, true)?;
            for (id, name) in [
                (ENV_ADD, "Add env"),
                (ENV_DEL, "Remove line"),
                (APPLY, "Apply"),
                (SAVE, "Save"),
                (UNDO, "Undo"),
                (REDO, "Redo"),
                (DELETE, "Delete"),
            ] {
                self.button(id, name)?;
            }
            msg(
                ctrl(self.hwnd, HOTKEY),
                EM_SETCUEBANNER,
                1,
                w("Ctrl+Alt+A").as_ptr() as isize,
            );
        }
        self.add(STATUS, "STATIC", "", 0, 0)?;
        self.layout();
        self.refresh();
        self.update_hotkeys();
        SetFocus(ctrl(self.hwnd, SEARCH));
        Ok(())
    }
    unsafe fn layout(&mut self) {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let (width, height) = (rc.right.max(1), rc.bottom.max(1));
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        let s = |n: i32| (n * dpi + 48) / 96;
        let pad = s(9);
        let gap = s(6);
        let status = s(23);
        let toolbar = s(29);
        if self.mode == StartMode::Popup {
            place(self.hwnd, SEARCH, pad, pad, width - pad * 2, toolbar);
            let top = pad + toolbar + gap;
            place(self.hwnd, RESULTS_CAPTION, pad, top, width - pad * 2, s(20));
            let top = top + s(20);
            let foot = height - status - toolbar - pad - gap;
            place(
                self.hwnd,
                RESULTS,
                pad,
                top,
                width - pad * 2,
                (foot - top).max(1),
            );
            place(self.hwnd, MODE, pad, foot + gap, s(142), toolbar);
            place(
                self.hwnd,
                LAUNCH,
                (width - pad - s(142)).max(pad),
                foot + gap,
                s(142),
                toolbar,
            );
            place(
                self.hwnd,
                STATUS,
                pad,
                height - status,
                width - pad * 2,
                status,
            );
            return;
        }
        let bw = s(83);
        let total = bw * 4 + gap * 4;
        let search_w = (width - pad * 2 - total).max(s(100));
        place(self.hwnd, SEARCH, pad, pad, search_w, toolbar);
        let mut x = pad + search_w + gap;
        for id in [ADD_APP, ADD_FOLDER, LAUNCH, MODE] {
            place(self.hwnd, id, x, pad, bw, toolbar);
            x += bw + gap
        }
        let top = pad + toolbar + gap;
        let footer = height - status - toolbar - pad;
        let min = s(170).min(width / 3);
        let split = (self.splitter * dpi / 96).clamp(min, (width - s(480)).max(min));
        self.splitter = split * 96 / dpi;
        place(
            self.hwnd,
            RESULTS_CAPTION,
            pad,
            top,
            (split - pad - gap).max(1),
            s(20),
        );
        place(
            self.hwnd,
            RESULTS,
            pad,
            top + s(20),
            (split - pad - gap).max(1),
            footer - top - gap - s(20),
        );
        let left = split + gap;
        let right = width - pad;
        let labelw = s(105);
        let fx = left + labelw;
        let fw = (right - fx).max(1);
        let row = s(24).min(((footer - top - s(85)) / 11).max(s(19)));
        let mut y = top;
        for (i, id) in FIELDS.iter().enumerate() {
            place(
                self.hwnd,
                STATIC_BASE + i as i32,
                left,
                y + s(3),
                labelw,
                row,
            );
            let reserve = if *id == TARGET {
                s(72) + gap
            } else if *id == ICON {
                s(30) + gap
            } else {
                0
            };
            place(
                self.hwnd,
                *id,
                fx,
                y,
                fw - reserve,
                if [PARENT, SHOW].contains(id) {
                    s(260)
                } else {
                    row
                },
            );
            if *id == TARGET {
                place(self.hwnd, BROWSE, right - s(72), y, s(72), row)
            }
            if *id == ICON {
                place(self.hwnd, ICON_PREVIEW, right - s(30), y, s(30), row)
            }
            y += row + gap.min(s(3));
        }
        place(self.hwnd, STATIC_BASE + 10, left, y, right - left, row);
        y += row;
        let env_footer = footer - toolbar - gap;
        place(
            self.hwnd,
            ENV,
            left,
            y,
            right - left,
            (env_footer - y - gap).max(1),
        );
        place(self.hwnd, ENV_ADD, left, env_footer, s(90), toolbar);
        place(
            self.hwnd,
            ENV_DEL,
            left + s(90) + gap,
            env_footer,
            s(100),
            toolbar,
        );
        let button_width = ((right - left - gap * 4) / 5).max(s(50));
        let mut bx = left;
        for id in [APPLY, SAVE, UNDO, REDO, DELETE] {
            place(self.hwnd, id, bx, footer, button_width, toolbar);
            bx += button_width + gap;
        }
        place(
            self.hwnd,
            STATUS,
            pad,
            height - status,
            width - pad * 2,
            status,
        )
    }
    unsafe fn status(&self, s: &str) {
        put(self.hwnd, STATUS, s)
    }
    unsafe fn refresh(&mut self) {
        let query = get(self.hwnd, SEARCH);
        self.matches = ranked(&self.catalog, &query, self.mode == StartMode::Popup);
        if self.mode == StartMode::Popup {
            let list = ctrl(self.hwnd, RESULTS);
            msg(list, LB_RESETCONTENT, 0, 0);
            for id in &self.matches {
                if let Some(i) = self.catalog.get(id) {
                    let line = self.catalog.breadcrumb(i);
                    msg(list, LB_ADDSTRING, 0, w(&line).as_ptr() as isize);
                }
            }
            let idx = self
                .selected
                .as_ref()
                .and_then(|id| self.matches.iter().position(|x| x == id))
                .unwrap_or(0);
            if !self.matches.is_empty() {
                msg(list, LB_SETCURSEL, idx, 0);
            }
            self.selected = self.matches.get(idx).cloned();
            self.status(&format!(
                "{} apps · ↑↓ select · Ctrl=Admin · Shift=Folder · F2 manage",
                self.matches.len()
            ));
        } else {
            self.tree();
            self.inspector();
            self.status(&format!(
                "{} items{}",
                self.catalog.items.len(),
                if self.catalog != self.saved {
                    " · Unsaved catalog"
                } else {
                    " · Saved"
                }
            ));
        }
    }
    unsafe fn tree(&mut self) {
        let tv = ctrl(self.hwnd, RESULTS);
        msg(tv, TVM_DELETEITEM, 0, TVI_ROOT);
        let mut include = BTreeSet::new();
        for id in &self.matches {
            let mut p = Some(id.as_str());
            while let Some(i) = p.and_then(|x| self.catalog.get(x)) {
                include.insert(i.id.clone());
                p = i.parent_id.as_deref();
            }
        }
        let mut handles: BTreeMap<String, HTREEITEM> = BTreeMap::new();
        for _ in 0..33 {
            let before = handles.len();
            let mut indices: Vec<_> = (0..self.catalog.items.len()).collect();
            indices.sort_by_key(|&i| self.catalog.items[i].label.to_lowercase());
            for idx in indices {
                let item = &self.catalog.items[idx];
                if !include.contains(&item.id) || handles.contains_key(&item.id) {
                    continue;
                }
                let parent = match &item.parent_id {
                    None => TVI_ROOT,
                    Some(p) => {
                        let Some(h) = handles.get(p) else { continue };
                        *h
                    }
                };
                let mut label = w(&item.label);
                let mut insert: TVINSERTSTRUCTW = std::mem::zeroed();
                insert.hParent = parent;
                insert.hInsertAfter = TVI_LAST;
                let mut ti: TVITEMW = std::mem::zeroed();
                ti.mask = TVIF_TEXT | TVIF_PARAM;
                ti.pszText = label.as_mut_ptr();
                ti.lParam = (idx + 1) as isize;
                insert.Anonymous.item = ti;
                let h = msg(tv, TVM_INSERTITEMW, 0, &insert as *const _ as isize) as HTREEITEM;
                if h != 0 {
                    handles.insert(item.id.clone(), h);
                }
            }
            if handles.len() == before {
                break;
            }
        }
        for (id, h) in &handles {
            if self
                .catalog
                .get(id)
                .is_some_and(|i| i.kind == ItemKind::Folder)
            {
                msg(tv, TVM_EXPAND, TVE_EXPAND as usize, *h);
            }
        }
        if self
            .selected
            .as_ref()
            .is_none_or(|id| !handles.contains_key(id) || !self.matches.contains(id))
        {
            self.selected = self
                .matches
                .iter()
                .find(|id| handles.contains_key(*id))
                .cloned();
        }
        if let Some(h) = self.selected.as_ref().and_then(|id| handles.get(id)) {
            msg(tv, TVM_SELECTITEM, TVGN_CARET as usize, *h);
        }
    }
    unsafe fn inspector(&mut self) {
        let item = self
            .selected
            .as_ref()
            .and_then(|id| self.catalog.get(id))
            .cloned();
        self.parents = vec![None];
        let mut labels = vec!["(root)".into()];
        for f in &self.catalog.items {
            if f.kind == ItemKind::Folder && Some(&f.id) != self.selected.as_ref() {
                self.parents.push(Some(f.id.clone()));
                labels.push(self.catalog.breadcrumb(f));
            }
        }
        if let Some(i) = item.as_ref() {
            for (id, value) in [
                (LABEL, i.label.as_str()),
                (TARGET, i.target.as_deref().unwrap_or("")),
                (ARGS, i.args.as_deref().unwrap_or("")),
                (WORKDIR, i.working_dir.as_deref().unwrap_or("")),
                (ICON, i.icon_path.as_deref().unwrap_or("")),
                (HOTKEY, i.hotkey.as_deref().unwrap_or("")),
            ] {
                put(self.hwnd, id, value)
            }
            put(self.hwnd, INDEX, &i.icon_index.to_string());
            put(
                self.hwnd,
                ENV,
                &i.env_overrides
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\r\n"),
            );
            msg(
                ctrl(self.hwnd, ADMIN),
                BM_SETCHECK,
                if i.elevation == Elevation::Admin {
                    BST_CHECKED as usize
                } else {
                    BST_UNCHECKED as usize
                },
                0,
            );
            combo(
                self.hwnd,
                PARENT,
                labels,
                self.parents
                    .iter()
                    .position(|p| *p == i.parent_id)
                    .unwrap_or(0),
            );
            combo(
                self.hwnd,
                SHOW,
                ["Normal".into(), "Minimized".into(), "Hidden".into()],
                match i.show_cmd {
                    ShowCmd::Normal => 0,
                    ShowCmd::Minimized => 1,
                    ShowCmd::Hidden => 2,
                },
            );
        } else {
            for id in [LABEL, TARGET, ARGS, WORKDIR, ICON, INDEX, HOTKEY, ENV] {
                put(self.hwnd, id, "")
            }
            combo(self.hwnd, PARENT, labels, 0);
            combo(
                self.hwnd,
                SHOW,
                ["Normal".into(), "Minimized".into(), "Hidden".into()],
                0,
            );
            msg(ctrl(self.hwnd, ADMIN), BM_SETCHECK, 0, 0);
        }
        for id in FIELDS
            .into_iter()
            .chain([ENV, APPLY, DELETE, BROWSE, ENV_ADD, ENV_DEL])
        {
            EnableWindow(
                ctrl(self.hwnd, id),
                i32::from(
                    item.is_some()
                        && (!APP_FIELDS.contains(&id)
                            || item.as_ref().is_some_and(|i| i.kind == ItemKind::App)),
                ),
            );
        }
        self.form_dirty = false;
        self.preview_icon(item.as_ref());
    }
    unsafe fn preview_icon(&mut self, item: Option<&CatalogItem>) {
        let c = ctrl(self.hwnd, ICON_PREVIEW);
        if c.is_null() {
            return;
        }
        msg(c, STM_SETICON, 0, 0);
        if !self.icon.is_null() {
            DestroyIcon(self.icon);
            self.icon = null_mut();
        }
        if let Some(i) = item {
            if let Some(raw) = i.icon_path.as_deref().or(i.target.as_deref()) {
                if let Ok(path) = storage::resolve_path(&self.root, raw) {
                    if !path.to_string_lossy().starts_with("\\\\") && path.is_file() {
                        let mut icon: HICON = null_mut();
                        windows_sys::Win32::UI::Shell::ExtractIconExW(
                            wp(path.as_os_str()).as_ptr(),
                            i.icon_index,
                            null_mut(),
                            &mut icon,
                            1,
                        );
                        if !icon.is_null() {
                            self.icon = icon;
                            msg(c, STM_SETICON, icon as usize, 0);
                        }
                    }
                }
            }
        }
    }
    unsafe fn commit_form(&mut self) -> Result<(), String> {
        if self.mode != StartMode::Manager || !self.form_dirty {
            return Ok(());
        }
        let id = self.selected.clone().ok_or("Select an item")?;
        let mut draft = self.catalog.clone();
        let i = draft.get_mut(&id).ok_or("Unknown item")?;
        i.label = get(self.hwnd, LABEL);
        i.parent_id = self
            .parents
            .get(selection(self.hwnd, PARENT).ok_or("Choose a parent")?)
            .cloned()
            .ok_or("Unknown parent")?;
        i.icon_path = option_string(get(self.hwnd, ICON));
        i.icon_index = get(self.hwnd, INDEX)
            .trim()
            .parse()
            .map_err(|_| "Icon index must be an integer")?;
        if i.kind == ItemKind::App {
            i.target = option_string(get(self.hwnd, TARGET));
            i.args = option_string(get(self.hwnd, ARGS));
            i.working_dir = option_string(get(self.hwnd, WORKDIR));
            i.hotkey = option_string(get(self.hwnd, HOTKEY).trim().to_string());
            i.elevation = if msg(ctrl(self.hwnd, ADMIN), BM_GETCHECK, 0, 0) == BST_CHECKED as isize
            {
                Elevation::Admin
            } else {
                Elevation::Normal
            };
            i.show_cmd = match selection(self.hwnd, SHOW) {
                Some(0) => ShowCmd::Normal,
                Some(1) => ShowCmd::Minimized,
                Some(2) => ShowCmd::Hidden,
                _ => return Err("Choose window mode".into()),
            };
            let mut env = BTreeMap::new();
            for line in get(self.hwnd, ENV).lines() {
                if line.trim().is_empty() {
                    continue;
                }
                let (k, v) = line
                    .split_once('=')
                    .ok_or("Each environment line must be KEY=VALUE")?;
                if env.insert(k.trim().to_owned(), v.to_owned()).is_some() {
                    return Err("Duplicate environment key".into());
                }
            }
            i.env_overrides = env;
        }
        self.undo.apply(&mut self.catalog, draft)?;
        self.form_dirty = false;
        Ok(())
    }
    unsafe fn browse(&self) -> Option<String> {
        let mut buffer = vec![0u16; 32768];
        let filter: Vec<u16> = "Applications (*.exe;*.lnk)\0*.exe;*.lnk\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = self.hwnd;
        // Prefer the selected target's local directory, otherwise the portable
        // executable folder. A file picker must not depend on the process cwd.
        let initial = self
            .selected
            .as_deref()
            .and_then(|id| self.catalog.get(id))
            .and_then(|i| i.target.as_deref())
            .and_then(|raw| storage::resolve_path(&self.root, raw).ok())
            .and_then(|t| t.parent().map(Path::to_owned))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.root.clone());
        let initial = wp(initial.as_os_str());
        ofn.lpstrInitialDir = initial.as_ptr();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buffer.as_mut_ptr();
        ofn.nMaxFile = buffer.len() as u32;
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
        let len = buffer.iter().position(|&x| x == 0)?;
        Some(String::from_utf16_lossy(&buffer[..len]))
    }
    unsafe fn add_entry(&mut self, folder: bool) -> Result<(), String> {
        self.commit_form()?;
        let target = if folder {
            None
        } else {
            let Some(t) = self.browse() else {
                return Ok(());
            };
            Some(t)
        };
        let id = self.catalog.next_id();
        let mut i = if let Some(t) = target {
            let label = Path::new(&t)
                .file_stem()
                .unwrap_or(OsStr::new("App"))
                .to_string_lossy();
            CatalogItem::new_app(&id, &label, &t)
        } else {
            CatalogItem::new_folder(&id, "New folder")
        };
        i.parent_id = parent_for(&self.catalog, self.selected.as_deref());
        let mut draft = self.catalog.clone();
        draft.items.push(i);
        self.undo.apply(&mut self.catalog, draft)?;
        self.selected = Some(id);
        put(self.hwnd, SEARCH, "");
        self.refresh();
        SetFocus(ctrl(self.hwnd, LABEL));
        msg(ctrl(self.hwnd, LABEL), EM_SETSEL, 0, -1);
        Ok(())
    }
    unsafe fn save(&mut self) -> Result<(), String> {
        self.commit_form()?;
        self.file.save(&self.catalog)?;
        self.saved = self.catalog.clone();
        self.refresh();
        self.update_hotkeys();
        self.status("Catalog saved atomically");
        if let Some(l) = &self.logger {
            l.info("Catalog saved");
        }
        Ok(())
    }
    unsafe fn dismiss(&mut self) -> bool {
        if self.catalog != self.saved || self.form_dirty {
            let reply=MessageBoxW(self.hwnd,w("Save catalog changes before closing?\nYes: save · No: discard unsaved changes · Cancel: keep editing").as_ptr(),w("TRun").as_ptr(),MB_YESNOCANCEL|MB_ICONQUESTION);
            match reply {
                IDYES => {
                    if let Err(e) = self.save() {
                        notify(self.hwnd, &e);
                        return false;
                    }
                }
                IDNO => {}
                _ => return false,
            }
        }
        if self.mode == StartMode::Manager {
            self.manager_bounds = capture_bounds(self.hwnd)
        }
        if let Some(b) = self.manager_bounds {
            let v = V::Obj(BTreeMap::from([
                ("x".into(), V::Int(b.x as i64)),
                ("y".into(), V::Int(b.y as i64)),
                ("width".into(), V::Int(b.w as i64)),
                ("height".into(), V::Int(b.h as i64)),
                ("splitter_x".into(), V::Int(self.splitter as i64)),
                ("maximized".into(), V::Bool(b.maximized)),
            ]));
            let _ =
                storage::atomic_write(&self.data.join("ui.json"), json::stringify(&v).as_bytes());
        }
        true
    }
    unsafe fn switch_mode(&mut self, mode: StartMode) -> Result<(), String> {
        if self.mode == mode {
            return Ok(());
        }
        if self.mode == StartMode::Manager {
            self.commit_form()?;
            self.manager_bounds = capture_bounds(self.hwnd)
        }
        self.mode = mode;
        ShowWindow(self.hwnd, SW_RESTORE);
        fit(
            self.hwnd,
            if mode == StartMode::Manager {
                self.manager_bounds
            } else {
                None
            },
            mode,
        );
        self.build()?;
        if mode == StartMode::Manager && self.manager_bounds.is_some_and(|b| b.maximized) {
            ShowWindow(self.hwnd, SW_MAXIMIZE);
            self.layout();
        }
        Ok(())
    }
    unsafe fn launch(&mut self, modifier: LaunchModifier) -> Result<(), String> {
        if self.mode == StartMode::Popup {
            let index = msg(ctrl(self.hwnd, RESULTS), LB_GETCURSEL, 0, 0);
            self.selected = usize::try_from(index)
                .ok()
                .and_then(|idx| self.matches.get(idx).cloned());
        }
        self.commit_form()?;
        let i = self
            .selected
            .as_ref()
            .and_then(|id| self.catalog.get(id))
            .ok_or("Select an app first.")?;
        let s = LaunchSpec::from_item(&self.root, i)?;
        exec::launch_item(&s, modifier)?;
        if let Some(l) = &self.logger {
            l.info("Selected item launched");
        }
        self.status("Launch requested");
        Ok(())
    }
    unsafe fn update_hotkeys(&mut self) {
        for (id, _) in self.registered.drain(..) {
            UnregisterHotKey(self.hwnd, id);
        }
        let mut failed = 0;
        for (idx, i) in self.saved.items.iter().enumerate() {
            if let Some(code) = i.hotkey.as_deref().and_then(hotkey_code) {
                let n = 5000 + idx as i32;
                if RegisterHotKey(self.hwnd, n, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, code) != 0 {
                    self.registered.push((n, i.id.clone()));
                } else {
                    failed += 1;
                }
            }
        }
        if failed > 0 {
            self.status(&format!("{failed} configured hotkey(s) already in use."))
        }
    }
    unsafe fn command(&mut self, id: i32, code: u16) -> Result<(), String> {
        if id == SEARCH && code == EN_CHANGE as u16 {
            self.commit_form()?;
            self.refresh();
            return Ok(());
        }
        if self.mode == StartMode::Popup && id == RESULTS {
            let idx = msg(ctrl(self.hwnd, RESULTS), LB_GETCURSEL, 0, 0);
            self.selected = usize::try_from(idx)
                .ok()
                .and_then(|i| self.matches.get(i).cloned());
            if code == LBN_DBLCLK as u16 {
                return self.launch(modifier());
            }
            return Ok(());
        }
        if self.mode == StartMode::Manager && (FIELDS.contains(&id) || id == ENV) {
            self.form_dirty = true;
            return Ok(());
        }
        if code != BN_CLICKED as u16 {
            return Ok(());
        }
        match id {
            MODE => self.switch_mode(if self.mode == StartMode::Manager {
                StartMode::Popup
            } else {
                StartMode::Manager
            })?,
            ADD_APP => self.add_entry(false)?,
            ADD_FOLDER => self.add_entry(true)?,
            APPLY => {
                self.commit_form()?;
                self.refresh()
            }
            SAVE => self.save()?,
            UNDO => {
                self.commit_form()?;
                self.undo.undo(&mut self.catalog);
                self.refresh()
            }
            REDO => {
                self.commit_form()?;
                self.undo.redo(&mut self.catalog);
                self.refresh()
            }
            DELETE => {
                let id = self.selected.clone().ok_or("Select an item")?;
                if confirm(self.hwnd,"Remove this catalog entry and its descendants? No target files will be deleted."){let mut draft=self.catalog.clone();draft.remove_branch(&id);self.undo.apply(&mut self.catalog,draft)?;self.form_dirty=false;self.selected=None;self.refresh();}
            }
            BROWSE => {
                if let Some(t) = self.browse() {
                    put(self.hwnd, TARGET, &t);
                    self.form_dirty = true;
                }
            }
            ENV_ADD => {
                let mut s = get(self.hwnd, ENV);
                if !s.is_empty() {
                    s.push_str("\r\n");
                }
                s.push_str("VARIABLE=");
                put(self.hwnd, ENV, &s);
                self.form_dirty = true;
                SetFocus(ctrl(self.hwnd, ENV));
                let n = s.encode_utf16().count();
                msg(ctrl(self.hwnd, ENV), EM_SETSEL, n - 9, (n - 1) as isize);
            }
            ENV_DEL => {
                let edit = ctrl(self.hwnd, ENV);
                let line = msg(edit, EM_LINEFROMCHAR, usize::MAX, 0).max(0) as usize;
                let s = get(self.hwnd, ENV);
                let next = s
                    .lines()
                    .enumerate()
                    .filter(|(idx, _)| *idx != line)
                    .map(|(_, v)| v)
                    .collect::<Vec<_>>()
                    .join("\r\n");
                put(self.hwnd, ENV, &next);
                self.form_dirty = true;
            }
            LAUNCH => self.launch(modifier())?,
            _ => {}
        }
        Ok(())
    }
    unsafe fn handle_notify(&mut self, l: LPARAM) -> Result<(), String> {
        if self.mode != StartMode::Manager || l == 0 {
            return Ok(());
        }
        let hdr = &*(l as *const NMHDR);
        if hdr.idFrom != RESULTS as usize {
            return Ok(());
        }
        if hdr.code == TVN_SELCHANGEDW {
            let tv = &*(l as *const NMTREEVIEWW);
            let param = tv.itemNew.lParam;
            let Some(i) = usize::try_from(param - 1)
                .ok()
                .and_then(|idx| self.catalog.items.get(idx))
            else {
                return Ok(());
            };
            let id = i.id.clone();
            if let Err(e) = self.commit_form() {
                self.tree();
                return Err(e);
            }
            self.selected = Some(id);
            self.inspector();
        } else if hdr.code == NM_DBLCLK
            && self
                .selected
                .as_deref()
                .and_then(|id| self.catalog.get(id))
                .is_some_and(|i| i.kind == ItemKind::App)
        {
            self.launch(modifier())?
        }
        Ok(())
    }
}
unsafe fn modifier() -> LaunchModifier {
    if GetKeyState(VK_SHIFT as i32) < 0 {
        LaunchModifier::OpenFolder
    } else if GetKeyState(VK_CONTROL as i32) < 0 {
        LaunchModifier::Elevate
    } else {
        LaunchModifier::Default
    }
}
unsafe extern "system" fn wndproc(h: HWND, m: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *const RefCell<App>;
    if ptr.is_null() {
        return DefWindowProcW(h, m, wparam, lparam);
    }
    // Re-entrant notifications while moving/rebuilding child controls are ignored;
    // input messages are handled on the owning UI thread only.
    let Ok(mut app) = (*ptr).try_borrow_mut() else {
        return DefWindowProcW(h, m, wparam, lparam);
    };
    let result: Result<(), String> = match m {
        WM_COMMAND => app.command((wparam & 0xffff) as i32, (wparam >> 16) as u16),
        WM_NOTIFY => app.handle_notify(lparam),
        WM_SIZE => {
            app.layout();
            Ok(())
        }
        WM_DPICHANGED => {
            let r = &*(lparam as *const RECT);
            SetWindowPos(
                h,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let old = app.font;
            app.make_font();
            let mut ch = GetWindow(h, GW_CHILD);
            while !ch.is_null() {
                msg(ch, WM_SETFONT, app.font as usize, 1);
                ch = GetWindow(ch, GW_HWNDNEXT)
            }
            if !old.is_null() && old != app.font {
                DeleteObject(old);
            }
            app.layout();
            Ok(())
        }
        WM_CLOSE => {
            if app.dismiss() {
                app.clear_children();
                DestroyWindow(h);
                PostQuitMessage(0);
            }
            Ok(())
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            Ok(())
        }
        WM_HOTKEY => {
            if let Some((_, id)) = app.registered.iter().find(|(n, _)| *n == wparam as i32) {
                if let Some(i) = app.saved.get(id) {
                    match LaunchSpec::from_item(&app.root, i)
                        .and_then(|s| exec::launch_item(&s, LaunchModifier::Default))
                    {
                        Ok(()) => app.status("Hotkey launch requested"),
                        Err(e) => notify(h, &e),
                    }
                }
            }
            Ok(())
        }
        WM_GETMINMAXINFO => {
            let dpi = GetDpiForWindow(h).max(96) as i32;
            let min = &mut *(lparam as *mut MINMAXINFO);
            let area = work_area(h);
            let (mw, mh) = if app.mode == StartMode::Manager {
                (760, 490)
            } else {
                (300, 220)
            };
            min.ptMinTrackSize.x = (mw * dpi / 96).min(area.right - area.left);
            min.ptMinTrackSize.y = (mh * dpi / 96).min(area.bottom - area.top);
            Ok(())
        }
        WM_LBUTTONDOWN if app.mode == StartMode::Manager => {
            let x = lparam as i16 as i32;
            let scale = GetDpiForWindow(h).max(96) as i32;
            if (x - app.splitter * scale / 96).abs() <= 8 * scale / 96 {
                app.drag = true;
                SetCapture(h);
            }
            Ok(())
        }
        WM_MOUSEMOVE if app.drag => {
            app.splitter = (lparam as i16 as i32) * 96 / GetDpiForWindow(h).max(96) as i32;
            app.layout();
            Ok(())
        }
        WM_LBUTTONUP if app.drag => {
            app.drag = false;
            ReleaseCapture();
            Ok(())
        }
        WM_CAPTURECHANGED => {
            app.drag = false;
            Ok(())
        }
        WM_SETCURSOR if app.mode == StartMode::Manager => {
            let mut p: POINT = std::mem::zeroed();
            if GetCursorPos(&mut p) != 0
                && ScreenToClient(h, &mut p) != 0
                && (p.x - app.splitter * GetDpiForWindow(h).max(96) as i32 / 96).abs()
                    <= 8 * GetDpiForWindow(h).max(96) as i32 / 96
            {
                SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
                return 1;
            }
            return DefWindowProcW(h, m, wparam, lparam);
        }
        _ => return DefWindowProcW(h, m, wparam, lparam),
    };
    if let Err(e) = result {
        notify(h, &e);
        app.status(&e);
        if let Some(log) = &app.logger {
            log.warn("A UI operation was refused");
        }
    }
    0
}
fn make_logger(data: &Path, l: Option<crate::cli::LogLevel>) -> Option<RotatingLogger> {
    let level = match l {
        Some(crate::cli::LogLevel::Error) => LogLevel::Error,
        Some(crate::cli::LogLevel::Warn) => LogLevel::Warn,
        Some(crate::cli::LogLevel::Debug) => LogLevel::Debug,
        _ => LogLevel::Info,
    };
    RotatingLogger::new(data, 256 * 1024, 3, level).ok()
}
pub fn run(
    file: CatalogFile,
    catalog: Catalog,
    root: PathBuf,
    data: PathBuf,
    options: CliOptions,
) -> Result<(), String> {
    unsafe {
        let _ole = crate::accessibility::OleApartment::new();
        let accessibility = crate::accessibility::Names::new();
        let inst = GetModuleHandleW(null());
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES | ICC_STANDARD_CLASSES,
        };
        if InitCommonControlsEx(&controls) == 0 {
            return Err("Windows controls failed to initialize".into());
        }
        let cls = w("TRunCatalogWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(format!(
                "RegisterClass: {}",
                std::io::Error::last_os_error()
            ));
        }
        let h = CreateWindowExW(
            WS_EX_APPWINDOW,
            cls.as_ptr(),
            w("TRun").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            null_mut(),
            null_mut(),
            inst,
            null_mut(),
        );
        if h.is_null() {
            return Err(format!("CreateWindow: {}", std::io::Error::last_os_error()));
        }
        let settings_path = data.join("ui.json");
        let manager_bounds = if options.clean_state {
            None
        } else {
            load_bounds(&settings_path)
        };
        let splitter = if options.clean_state {
            280
        } else {
            std::fs::read_to_string(&settings_path)
                .ok()
                .and_then(|s| json::parse(&s).ok())
                .and_then(|v| v.obj().ok())
                .and_then(|a| a.get("splitter_x").cloned())
                .and_then(|v| v.int().ok())
                .and_then(|v| i32::try_from(v).ok())
                .unwrap_or(280)
                .clamp(120, 600)
        };
        let app = Box::new(RefCell::new(App {
            accessibility,
            hwnd: h,
            instance: inst,
            root,
            data: data.clone(),
            file,
            saved: catalog.clone(),
            catalog,
            undo: UndoStack::default(),
            mode: options.start_mode,
            selected: options.select.clone(),
            matches: vec![],
            parents: vec![],
            form_dirty: false,
            manager_bounds,
            splitter,
            drag: false,
            font: null_mut(),
            icon: null_mut(),
            registered: vec![],
            logger: make_logger(&data, options.log_level),
        }));
        SetWindowLongPtrW(h, GWLP_USERDATA, &*app as *const _ as isize);
        fit(
            h,
            if options.start_mode == StartMode::Manager {
                manager_bounds
            } else {
                None
            },
            options.start_mode,
        );
        if let Err(e) = app.borrow_mut().build() {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            DestroyWindow(h);
            report_startup_error(&e);
            return Err(e);
        }
        ShowWindow(
            h,
            if options.start_mode == StartMode::Manager
                && manager_bounds.is_some_and(|b| b.maximized)
            {
                SW_MAXIMIZE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(h);
        SetFocus(ctrl(h, SEARCH));
        let mut event: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut event, null_mut(), 0, 0);
            if result <= 0 {
                if result < 0 {
                    return Err("Win32 message loop failed".into());
                }
                break;
            }
            let mut consumed = false;
            if event.message == WM_KEYDOWN {
                let vk = event.wParam as u16;
                let mut a = app.borrow_mut();
                if a.mode == StartMode::Popup {
                    // Route Enter to the focused control rather than always launching.
                    let focused = GetDlgCtrlID(event.hwnd);
                    match vk {
                        VK_ESCAPE => {
                            if a.dismiss() {
                                a.clear_children();
                                DestroyWindow(h);
                                PostQuitMessage(0);
                            }
                            consumed = true
                        }
                        VK_UP | VK_DOWN if matches!(focused, SEARCH | RESULTS) => {
                            let list = ctrl(h, RESULTS);
                            let old = msg(list, LB_GETCURSEL, 0, 0).max(0);
                            let n = a.matches.len() as isize;
                            if n > 0 {
                                let i = if vk == VK_UP {
                                    old.saturating_sub(1).max(0)
                                } else {
                                    (old + 1).min(n - 1)
                                };
                                msg(list, LB_SETCURSEL, i as usize, 0);
                                a.selected = a.matches.get(i as usize).cloned();
                            }
                            consumed = true
                        }
                        VK_RETURN if matches!(focused, SEARCH | RESULTS | LAUNCH | MODE) => {
                            let result = if focused == MODE {
                                a.switch_mode(StartMode::Manager)
                            } else {
                                a.launch(modifier())
                            };
                            if let Err(e) = result {
                                notify(h, &e)
                            }
                            consumed = true;
                        }
                        VK_F2 => {
                            if let Err(e) = a.switch_mode(StartMode::Manager) {
                                notify(h, &e)
                            }
                            consumed = true
                        }
                        _ => {}
                    }
                } else if GetKeyState(VK_CONTROL as i32) < 0 && matches!(vk, 0x53 | 0x5A | 0x59) {
                    let id = match vk {
                        0x53 => SAVE,
                        0x5A => UNDO,
                        _ => REDO,
                    };
                    if let Err(e) = a.command(id, BN_CLICKED as u16) {
                        notify(h, &e)
                    }
                    consumed = true;
                }
            }
            if !consumed && IsDialogMessageW(h, &event) == 0 {
                TranslateMessage(&event);
                DispatchMessageW(&event);
            }
        }
        let mut a = app.borrow_mut();
        for (id, _) in a.registered.drain(..) {
            UnregisterHotKey(h, id);
        }
        if !a.font.is_null() {
            DeleteObject(a.font);
        }
        if !a.icon.is_null() {
            DestroyIcon(a.icon);
        }
        Ok(())
    }
}
