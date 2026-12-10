#![windows_subsystem = "windows"]
#![allow(non_snake_case)]
#![allow(static_mut_refs)]
// CsPad v3.2 - Based on v2 EDIT control that WORKED, + fixes + new features
// No RichEdit, no CHARFORMAT - EDIT is reliable, dark mode via WM_CTLCOLOREDIT
use std::ffi::OsStr;
use std::fs;
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use winapi::shared::minwindef::*;
use winapi::shared::windef::*;
use winapi::um::commdlg::{GetOpenFileNameW, GetSaveFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OFN_OVERWRITEPROMPT};
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::wingdi::{CreateFontW, CreateSolidBrush, DeleteObject, FW_NORMAL, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_DONTCARE, GetTextMetricsW, TEXTMETRICW, SetBkMode, TRANSPARENT, TextOutW, SelectObject, SetTextColor, SetBkColor, RGB};
use winapi::um::winuser::*;
use winapi::um::shellapi::{DragAcceptFiles, DragQueryFileW, DragFinish, HDROP};
use winapi::um::dwmapi::DwmSetWindowAttribute;

const ID_OPEN: i32 = 1;
const ID_SAVE: i32 = 2;
const ID_SAVEAS: i32 = 3;
const ID_NEW: i32 = 4;
const ID_FIND: i32 = 5;
const ID_REPLACE: i32 = 6;
const ID_REPLACE_ALL: i32 = 7;
const ID_WRAP: i32 = 8;
const ID_ZOOM_IN: i32 = 9;
const ID_ZOOM_OUT: i32 = 10;
const ID_ZOOM_RESET: i32 = 11;
const ID_DARK: i32 = 12;
const ID_AUTOSAVE: i32 = 13;
const ID_MAIN: i32 = 20;
const ID_SEARCH: i32 = 21;
const ID_REPLACE_BOX: i32 = 22;
const ID_HEAD_LINE: i32 = 23;
const ID_HEAD_CODE: i32 = 24;
const ID_STATUS: i32 = 25;
const ID_SELECT_ALL: i32 = 30;
const ID_CUT: i32 = 31;
const ID_COPY: i32 = 32;
const ID_PASTE: i32 = 33;
const ID_UNDO: i32 = 34;
const ID_REDO: i32 = 35;
const ID_TAB0: i32 = 40;
const ID_TAB1: i32 = 41;
const ID_TAB2: i32 = 42;
const ID_TAB3: i32 = 43;
const LINE_W: i32 = 90;
const LEFT: i32 = 10;
const TOP: i32 = 105;
const TIMER_AUTOSAVE: usize = 1;

static mut H_MAIN: HWND = null_mut();
static mut H_SEARCH: HWND = null_mut();
static mut H_REPLACE_BOX: HWND = null_mut();
static mut H_HEAD_CODE: HWND = null_mut();
static mut H_STATUS: HWND = null_mut();
static mut H_WRAP_BTN: HWND = null_mut();
static mut H_DARK_BTN: HWND = null_mut();
static mut H_AUTOSAVE_BTN: HWND = null_mut();
static mut H_FONT: HFONT = null_mut();
static mut H_PARENT: HWND = null_mut();
static mut H_BRUSH_DARK: HBRUSH = null_mut();
static mut H_BRUSH_LIGHT: HBRUSH = null_mut();
static mut CURRENT_PATH: Option<PathBuf> = None;
static mut LAST_FIND: usize = 0;
static mut FONT_SIZE: i32 = 18;
static mut WRAP_ON: bool = true;
static mut DARK_ON: bool = false;
static mut AUTOSAVE_ON: bool = true;
static mut IGNORE_CHANGE: bool = false;
// FIX 1 - Real REDO: own stacks, because plain EDIT has no EM_REDO
static mut UNDO_STACK: Vec<String> = Vec::new();
static mut REDO_STACK: Vec<String> = Vec::new();
static mut LAST_SAVED_TEXT: String = String::new();
// TABS: 4 tabs like browser, each has own text + path
static mut CURRENT_TAB: usize = 0;
static mut TAB_TEXTS: [String; 4] = [String::new(), String::new(), String::new(), String::new()];
static mut TAB_PATHS: [Option<PathBuf>; 4] = [None, None, None, None];
static mut H_TABS: [HWND; 4] = [null_mut(), null_mut(), null_mut(), null_mut()];

fn to_wide(s: &str) -> Vec<u16> { OsStr::new(s).encode_wide().chain(once(0)).collect() }
fn get_text(hwnd: HWND) -> String {
    if hwnd.is_null() { return String::new(); }
    unsafe {
        let len = GetWindowTextLengthW(hwnd) as usize;
        if len == 0 { return String::new(); }
        let mut buf = vec![0u16; len + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), (len + 1) as i32);
        String::from_utf16_lossy(&buf[..len])
    }
}
fn set_text(hwnd: HWND, s: &str) {
    if hwnd.is_null() { return; }
    unsafe { let w = to_wide(s); SetWindowTextW(hwnd, w.as_ptr()); }
}
// FIX 2 - safe prefix, never slice &text[..pos] directly
fn safe_prefix(text: &str, utf16_pos: usize) -> String {
    let v: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16_lossy(&v[..utf16_pos.min(v.len())])
}

fn set_titlebar_dark(hwnd: HWND, dark: bool) {
    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE = 20 on Windows 10/11
        let attr: u32 = 20;
        let mut val: i32 = if dark { 1 } else { 0 };
        DwmSetWindowAttribute(hwnd, attr, &mut val as *mut i32 as *mut winapi::ctypes::c_void, std::mem::size_of::<i32>() as u32);
    }
}

fn tab_name(i: usize) -> String {
    unsafe {
        if let Some(p) = &TAB_PATHS[i] {
            p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or("untitled".to_string())
        } else { "untitled".to_string() }
    }
}
fn update_tabs() {
    unsafe {
        for i in 0..4 {
            if H_TABS[i].is_null() { continue; }
            let mark = if i == CURRENT_TAB { "● " } else { "" };
            let label = format!("{}{}: {}", mark, i + 1, tab_name(i));
            set_text(H_TABS[i], &label);
        }
    }
}
fn switch_tab(new_tab: usize) {
    unsafe {
        if new_tab >= 4 || new_tab == CURRENT_TAB { return; }
        // Save current tab text + path
        TAB_TEXTS[CURRENT_TAB] = get_text(H_MAIN);
        TAB_PATHS[CURRENT_TAB] = CURRENT_PATH.clone();
        // Load new tab
        CURRENT_TAB = new_tab;
        CURRENT_PATH = TAB_PATHS[CURRENT_TAB].clone();
        LAST_FIND = 0;
        IGNORE_CHANGE = true;
        set_text(H_MAIN, &TAB_TEXTS[CURRENT_TAB].clone());
        IGNORE_CHANGE = false;
        LAST_SAVED_TEXT = TAB_TEXTS[CURRENT_TAB].clone();
        UNDO_STACK.clear(); REDO_STACK.clear();
        update_tabs(); update_head(); update_status();
        InvalidateRect(H_PARENT, null_mut(), 1);
    }
}
fn update_head() {
    unsafe {
        let (path, name) = match &CURRENT_PATH {
            Some(p) => (p.to_string_lossy().to_string(), p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or("untitled".to_string())),
            None => ("untitled".to_string(), "untitled".to_string()),
        };
        set_text(H_HEAD_CODE, &format!("code  |  {}  |  {}", name, path));
        update_tabs();
    }
}
fn update_status() {
    unsafe {
        if H_STATUS.is_null() || H_MAIN.is_null() { return; }
        let text = get_text(H_MAIN);
        let mut start: i32 = 0; let mut end: i32 = 0;
        SendMessageW(H_MAIN, EM_GETSEL as u32, &mut start as *mut i32 as WPARAM, &mut end as *mut i32 as LPARAM);
        let before = safe_prefix(&text, start.max(0) as usize);
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        let zoom = (FONT_SIZE * 100 / 18).max(10);
        let wrap_txt = if WRAP_ON { "Wrap: ON" } else { "Wrap: OFF" };
        let dark_txt = if DARK_ON { "Dark: ON" } else { "Dark: OFF" };
        let auto_txt = if AUTOSAVE_ON { "Auto: ON" } else { "Auto: OFF" };
        set_text(H_STATUS, &format!("  Line: {}  |  Col: {}  |  Chars: {}  |  Zoom: {}%  |  {}  |  {}  |  {}", line, col, text.chars().count(), zoom, wrap_txt, dark_txt, auto_txt));
    }
}
fn push_undo(text: &str) {
    unsafe {
        if text == LAST_SAVED_TEXT { return; }
        if UNDO_STACK.len() > 50 { UNDO_STACK.remove(0); }
        UNDO_STACK.push(LAST_SAVED_TEXT.clone());
        REDO_STACK.clear();
        LAST_SAVED_TEXT = text.to_string();
    }
}
fn apply_font() {
    unsafe {
        if !H_FONT.is_null() { DeleteObject(H_FONT as HGDIOBJ); }
        // Segoe UI supports Arabic + Latin
        let font_name = to_wide("Segoe UI");
        H_FONT = CreateFontW(FONT_SIZE, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_DONTCARE, font_name.as_ptr());
        for h in [H_MAIN, H_SEARCH, H_REPLACE_BOX, H_HEAD_CODE, H_STATUS] {
            if !h.is_null() { SendMessageW(h, WM_SETFONT, H_FONT as WPARAM, 1); }
        }
        if !H_PARENT.is_null() { InvalidateRect(H_PARENT, null_mut(), 1); }
        update_status();
    }
}
fn rebuild_editor() {
    unsafe {
        if H_MAIN.is_null() || H_PARENT.is_null() { return; }
        let text = get_text(H_MAIN);
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(H_PARENT, &mut rect);
        let w = rect.right - LINE_W - 25;
        let h = rect.bottom - 110;
        DestroyWindow(H_MAIN);
        let hinst = GetModuleHandleW(null());
        let edit_class = to_wide("EDIT");
        let style: DWORD = if WRAP_ON { WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL } else { WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_AUTOHSCROLL };
        H_MAIN = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), style, LEFT + LINE_W + 5, TOP, w.max(100), h.max(100), H_PARENT, ID_MAIN as HMENU, hinst, null_mut());
        SendMessageW(H_MAIN, WM_SETFONT, H_FONT as WPARAM, 1);
        // REAL EDITOR: remove 30000-char Windows limit, allow 100M chars (large files)
        SendMessageW(H_MAIN, 0x00C5, 100_000_000 as WPARAM, 0);
        IGNORE_CHANGE = true; set_text(H_MAIN, &text); IGNORE_CHANGE = false;
        SetFocus(H_MAIN); LAST_FIND = 0;
        InvalidateRect(H_PARENT, null_mut(), 1); update_status();
    }
}
fn do_find() {
    unsafe {
        let needle = get_text(H_SEARCH);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let text = get_text(H_MAIN);
        if text.is_empty() { return; }
        if LAST_FIND > text.len() { LAST_FIND = 0; }
        if let Some(pos) = text[LAST_FIND..].find(&needle).map(|i| i + LAST_FIND) {
            let end = pos + needle.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN); LAST_FIND = end; SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head(); update_status(); return;
        }
        if let Some(pos) = text.find(&needle) {
            let end = pos + needle.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN); LAST_FIND = end; SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head(); update_status(); return;
        }
        LAST_FIND = 0; set_text(H_HEAD_CODE, &format!("code  |  NOT FOUND: {}", needle));
    }
}
fn do_replace() {
    unsafe {
        let needle = get_text(H_SEARCH); let repl = get_text(H_REPLACE_BOX);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let mut start: i32 = 0; let mut end: i32 = 0;
        SendMessageW(H_MAIN, EM_GETSEL as u32, &mut start as *mut i32 as WPARAM, &mut end as *mut i32 as LPARAM);
        let text = get_text(H_MAIN);
        let text16: Vec<u16> = text.encode_utf16().collect();
        let s = (start.max(0) as usize).min(text16.len()); let e = (end.max(0) as usize).min(text16.len());
        let sel = if e > s { String::from_utf16_lossy(&text16[s..e]) } else { String::new() };
        if sel == needle {
            SendMessageW(H_MAIN, EM_REPLACESEL as u32, 1, to_wide(&repl).as_ptr() as LPARAM);
            LAST_FIND = (start as usize) + repl.len();
        }
        do_find(); update_status();
    }
}
fn do_replace_all() {
    unsafe {
        let needle = get_text(H_SEARCH); let repl = get_text(H_REPLACE_BOX);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let text = get_text(H_MAIN); if text.is_empty() { return; }
        let count = text.matches(&needle).count();
        let new_text = text.replace(&needle, &repl);
        IGNORE_CHANGE = true; set_text(H_MAIN, &new_text); IGNORE_CHANGE = false;
        LAST_FIND = 0; set_text(H_HEAD_CODE, &format!("code  |  Replaced {} times", count)); update_status();
    }
}
fn autosave_path() -> PathBuf {
    unsafe {
        if let Some(p) = &CURRENT_PATH { let mut s = p.as_os_str().to_string_lossy().to_string(); s.push_str(".~temp"); PathBuf::from(s) }
        else { let mut tmp = std::env::temp_dir(); tmp.push("CsPad2_untitled.~temp"); tmp }
    }
}
fn do_autosave() {
    unsafe { if !AUTOSAVE_ON { return; } let text = get_text(H_MAIN); if text.trim().is_empty() { return; } let _ = fs::write(autosave_path(), text); }
}
fn paint_numbers(hwnd: HWND, hdc: HDC) {
    unsafe {
        if H_MAIN.is_null() { return; }
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        let old_font = SelectObject(hdc, H_FONT as HGDIOBJ);
        GetTextMetricsW(hdc, &mut tm);
        let line_h = if tm.tmHeight + tm.tmExternalLeading > 0 { tm.tmHeight + tm.tmExternalLeading } else { 20 };
        SetBkMode(hdc, TRANSPARENT as i32);
        if DARK_ON { SetTextColor(hdc, RGB(0xCC,0xCC,0xCC)); } else { SetTextColor(hdc, RGB(0x55,0x55,0x55)); }
        let mut rect: RECT = std::mem::zeroed(); GetClientRect(hwnd, &mut rect);
        let visible = ((rect.bottom - TOP) / line_h + 2).max(1) as usize;
        let first = SendMessageW(H_MAIN, EM_GETFIRSTVISIBLELINE as u32, 0, 0) as usize;
        let total_visual = SendMessageW(H_MAIN, EM_GETLINECOUNT as u32, 0, 0) as usize;
        let text = get_text(H_MAIN); let text16: Vec<u16> = text.encode_utf16().collect();
        let mut logical = 1usize; let mut prev_idx = 0usize;
        for v in 0..first.min(total_visual) {
            let idx = SendMessageW(H_MAIN, EM_LINEINDEX as u32, v as WPARAM, 0) as usize;
            let idx = if idx as isize == -1 { prev_idx } else { idx };
            for k in prev_idx..idx.min(text16.len()) { if text16[k] == b'\n' as u16 { logical += 1; } }
            prev_idx = idx;
        }
        for i in 0..visible {
            let v = first + i; if v >= total_visual { break; }
            let idx = SendMessageW(H_MAIN, EM_LINEINDEX as u32, v as WPARAM, 0) as usize;
            let idx = if idx as isize == -1 { prev_idx } else { idx };
            for k in prev_idx..idx.min(text16.len()) { if text16[k] == b'\n' as u16 { logical += 1; } }
            prev_idx = idx;
            let s = format!("{:05}", logical); let w = to_wide(&s);
            let char_w = tm.tmAveCharWidth.max(10); let text_w = char_w * s.len() as i32;
            let x = LEFT + LINE_W - 5 - text_w; let x = if x < LEFT + 2 { LEFT + 2 } else { x };
            TextOutW(hdc, x, TOP + (i as i32 * line_h), w.as_ptr(), s.len() as i32);
        }
        SelectObject(hdc, old_font);
    }
}
fn do_save(hwnd: HWND) {
    unsafe {
        if CURRENT_PATH.is_none() { do_save_as(hwnd); return; }
        let path = CURRENT_PATH.clone().unwrap(); let text = get_text(H_MAIN);
        let _ = fs::copy(&path, format!("{}.bak", path.to_string_lossy()));
        let _ = fs::write(&path, text); let _ = fs::remove_file(autosave_path());
        update_head(); update_status();
    }
}
fn do_save_as(hwnd: HWND) {
    unsafe {
        let text = get_text(H_MAIN); let mut file = vec![0u16; 1024];
        if let Some(p) = CURRENT_PATH.clone() { let cur = to_wide(&p.to_string_lossy()); for (i, c) in cur.iter().enumerate() { if i < 1024 { file[i] = *c; } } }
        let filter = to_wide("Text Files\0*.txt\0All Files\0*.*\0Rust\0*.rs\0");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
        ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut ofn) != 0 {
            let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
            let _ = fs::write(&path_str, text); CURRENT_PATH = Some(PathBuf::from(&path_str)); TAB_PATHS[CURRENT_TAB] = CURRENT_PATH.clone();
            let _ = fs::remove_file(autosave_path()); update_head(); update_status();
        }
    }
}
fn open_file_path(hwnd: HWND, path_str: &str) {
    unsafe {
        // read_to_string fails on non-UTF8 -> use lossy bytes so content ALWAYS shows
        let bytes = fs::read(path_str).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes).to_string();
        CURRENT_PATH = Some(PathBuf::from(path_str)); TAB_PATHS[CURRENT_TAB] = CURRENT_PATH.clone(); LAST_FIND = 0;
        IGNORE_CHANGE = true; set_text(H_MAIN, &text); IGNORE_CHANGE = false;
        LAST_SAVED_TEXT = text.clone(); TAB_TEXTS[CURRENT_TAB] = text;
        UNDO_STACK.clear(); REDO_STACK.clear();
        update_head(); update_status(); InvalidateRect(hwnd, null_mut(), 1);
    }
}
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            H_PARENT = hwnd;
            H_BRUSH_DARK = CreateSolidBrush(RGB(0x1E,0x1E,0x1E));
            H_BRUSH_LIGHT = CreateSolidBrush(RGB(0xFF,0xFF,0xFF));
            let font_name = to_wide("Segoe UI");
            H_FONT = CreateFontW(FONT_SIZE, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_DONTCARE, font_name.as_ptr());
            let hinst = GetModuleHandleW(null());
            let btn_class = to_wide("BUTTON");
            let btn = |id: i32, text: &str, x: i32, w: i32| { let t = to_wide(text); CreateWindowExW(0, btn_class.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, x, 8, w, 28, hwnd, id as HMENU, hinst, null_mut()) };
            btn(ID_OPEN, "open", 10, 55);
            btn(ID_SAVE, "save", 70, 55);
            btn(ID_SAVEAS, "save as", 130, 60);
            btn(ID_NEW, "new", 195, 40);
            let edit_class = to_wide("EDIT");
            H_SEARCH = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 245, 8, 105, 28, hwnd, ID_SEARCH as HMENU, hinst, null_mut());
            btn(ID_FIND, "find", 355, 45);
            H_REPLACE_BOX = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 405, 8, 105, 28, hwnd, ID_REPLACE_BOX as HMENU, hinst, null_mut());
            btn(ID_REPLACE, "replace", 515, 60);
            btn(ID_REPLACE_ALL, "replace all", 580, 75);
            btn(ID_WRAP, "wrap: ON", 660, 70); H_WRAP_BTN = GetDlgItem(hwnd, ID_WRAP);
            btn(ID_DARK, "dark: OFF", 735, 70); H_DARK_BTN = GetDlgItem(hwnd, ID_DARK);
            btn(ID_AUTOSAVE, "auto: ON", 810, 70); H_AUTOSAVE_BTN = GetDlgItem(hwnd, ID_AUTOSAVE);
            btn(ID_ZOOM_OUT, "-", 885, 25);
            btn(ID_ZOOM_RESET, "100%", 915, 45);
            btn(ID_ZOOM_IN, "+", 965, 25);
            let static_class = to_wide("STATIC");
            // Tab bar at y=48 - 4 tabs like browser
            for i in 0..4 { let tt = to_wide(&format!("{}: untitled", i + 1)); H_TABS[i] = CreateWindowExW(0, btn_class.as_ptr(), tt.as_ptr(), WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, 10 + (i as i32 * 165), 48, 155, 24, hwnd, (ID_TAB0 + i as i32) as HMENU, hinst, null_mut()); }
            CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("line").as_ptr(), WS_CHILD | WS_VISIBLE | SS_CENTER, LEFT, 78, LINE_W, 20, hwnd, ID_HEAD_LINE as HMENU, hinst, null_mut());
            H_HEAD_CODE = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("code  |  untitled").as_ptr(), WS_CHILD | WS_VISIBLE, LEFT + LINE_W + 5, 78, 850, 20, hwnd, ID_HEAD_CODE as HMENU, hinst, null_mut());
            H_MAIN = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL, LEFT + LINE_W + 5, TOP, 850, 480, hwnd, ID_MAIN as HMENU, hinst, null_mut());
            SendMessageW(H_MAIN, 0x00C5, 100_000_000 as WPARAM, 0); // EM_SETLIMITTEXT: 100M chars, no 490-line limit
            H_STATUS = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("  Line: 1  |  Col: 1").as_ptr(), WS_CHILD | WS_VISIBLE, LEFT, 575, 950, 22, hwnd, ID_STATUS as HMENU, hinst, null_mut());
            for h in [H_MAIN, H_SEARCH, H_REPLACE_BOX, H_HEAD_CODE, H_STATUS] { if !h.is_null() { SendMessageW(h, WM_SETFONT, H_FONT as WPARAM, 1); } }
            DragAcceptFiles(hwnd, 1);
            SetTimer(hwnd, TIMER_AUTOSAVE, 30000, None);
            set_titlebar_dark(hwnd, DARK_ON);
            update_head(); update_status(); update_tabs(); 0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC; let ctl = lparam as HWND;
            if ctl == H_MAIN {
                if DARK_ON { SetTextColor(hdc, RGB(0xE8,0xE8,0xE8)); SetBkColor(hdc, RGB(0x1E,0x1E,0x1E)); return H_BRUSH_DARK as LRESULT; }
                else { SetTextColor(hdc, RGB(0x00,0x00,0x00)); SetBkColor(hdc, RGB(0xFF,0xFF,0xFF)); return H_BRUSH_LIGHT as LRESULT; }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => {
            // Paint whole window background dark/light so no white sides remain
            let hdc = wparam as HDC;
            let mut r: RECT = std::mem::zeroed(); GetClientRect(hwnd, &mut r);
            if DARK_ON { let b = CreateSolidBrush(RGB(0x12,0x12,0x12)); FillRect(hdc, &mut r, b); DeleteObject(b as HGDIOBJ); }
            else { FillRect(hdc, &mut r, H_BRUSH_LIGHT); }
            1
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            if DARK_ON { SetTextColor(hdc, RGB(0xE8,0xE8,0xE8)); SetBkColor(hdc, RGB(0x1E,0x1E,0x1E)); return H_BRUSH_DARK as LRESULT; }
            else { SetTextColor(hdc, RGB(0x00,0x00,0x00)); SetBkColor(hdc, RGB(0xFF,0xFF,0xFF)); return H_BRUSH_LIGHT as LRESULT; }
        }
        WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            if DARK_ON { SetTextColor(hdc, RGB(0xE8,0xE8,0xE8)); SetBkColor(hdc, RGB(0x2A,0x2A,0x2A)); let b = CreateSolidBrush(RGB(0x2A,0x2A,0x2A)); return b as LRESULT; }
            else { SetTextColor(hdc, RGB(0x00,0x00,0x00)); SetBkColor(hdc, RGB(0xFF,0xFF,0xFF)); return H_BRUSH_LIGHT as LRESULT; }
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed(); let hdc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed(); GetClientRect(hwnd, &mut r);
            // Fill whole background first - no white sides
            if DARK_ON { let b = CreateSolidBrush(RGB(0x12,0x12,0x12)); FillRect(hdc, &mut r, b); DeleteObject(b as HGDIOBJ); }
            else { FillRect(hdc, &mut r, H_BRUSH_LIGHT); }
            // Line numbers bar: darker than editor in dark mode, light grey in light mode
            let mut bar = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: r.bottom - 30 };
            if DARK_ON { let b = CreateSolidBrush(RGB(0x2A,0x2A,0x2A)); FillRect(hdc, &mut bar, b); DeleteObject(b as HGDIOBJ); }
            else { let b = CreateSolidBrush(RGB(0xF0,0xF0,0xF0)); FillRect(hdc, &mut bar, b); DeleteObject(b as HGDIOBJ); }
            paint_numbers(hwnd, hdc); EndPaint(hwnd, &ps); 0
        }
        WM_TIMER => { if wparam == TIMER_AUTOSAVE { do_autosave(); } 0 }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP; let count = DragQueryFileW(hdrop, 0xFFFFFFFF, null_mut(), 0);
            if count > 0 { let len = DragQueryFileW(hdrop, 0, null_mut(), 0) as usize; let mut buf = vec![0u16; len + 1]; DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), (len + 1) as u32); let path = String::from_utf16_lossy(&buf[..len]); open_file_path(hwnd, &path); }
            DragFinish(hdrop); 0
        }
        WM_COMMAND => {
            let id = LOWORD(wparam as DWORD) as i32; let notif = HIWORD(wparam as DWORD) as u32;
            if lparam as HWND == H_SEARCH && notif == EN_CHANGE as u32 { LAST_FIND = 0; return 0; }
            if lparam as HWND == H_MAIN && (notif == EN_CHANGE as u32 || notif == EN_UPDATE as u32) {
                if !IGNORE_CHANGE { let t = get_text(H_MAIN); push_undo(&t); }
                let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 };
                InvalidateRect(hwnd, &mut rr, 1); update_status(); return 0;
            }
            match id {
                ID_OPEN => { let mut file = vec![0u16; 1024]; let filter = to_wide("All Files\0*.*\0Text\0*.txt\0Rust\0*.rs\0"); let mut ofn: OPENFILENAMEW = std::mem::zeroed(); ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD; ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST; if GetOpenFileNameW(&mut ofn) != 0 { let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]); open_file_path(hwnd, &path_str); } }
                ID_SAVE => { do_save(hwnd); }
                ID_SAVEAS => { do_save_as(hwnd); }
                ID_TAB0 => { switch_tab(0); }
                ID_TAB1 => { switch_tab(1); }
                ID_TAB2 => { switch_tab(2); }
                ID_TAB3 => { switch_tab(3); }
                ID_NEW => { IGNORE_CHANGE = true; set_text(H_MAIN, ""); IGNORE_CHANGE = false; LAST_FIND = 0; CURRENT_PATH = None; TAB_PATHS[CURRENT_TAB] = None; TAB_TEXTS[CURRENT_TAB] = String::new(); LAST_SAVED_TEXT.clear(); UNDO_STACK.clear(); REDO_STACK.clear(); InvalidateRect(hwnd, null_mut(), 1); update_head(); update_status(); }
                ID_FIND => { do_find(); }
                ID_REPLACE => { do_replace(); }
                ID_REPLACE_ALL => { do_replace_all(); }
                ID_WRAP => { WRAP_ON = !WRAP_ON; set_text(H_WRAP_BTN, if WRAP_ON { "wrap: ON" } else { "wrap: OFF" }); rebuild_editor(); update_status(); }
                ID_DARK => { DARK_ON = !DARK_ON; set_text(H_DARK_BTN, if DARK_ON { "dark: ON" } else { "dark: OFF" }); set_titlebar_dark(hwnd, DARK_ON);
                    // Redraw window + ALL children so buttons/header/status also go dark
                    RedrawWindow(hwnd, null_mut(), null_mut(), 0x0001 | 0x0080 | 0x0004 | 0x0100);
                    InvalidateRect(H_MAIN, null_mut(), 1); update_status(); }
                ID_AUTOSAVE => { AUTOSAVE_ON = !AUTOSAVE_ON; set_text(H_AUTOSAVE_BTN, if AUTOSAVE_ON { "auto: ON" } else { "auto: OFF" }); update_status(); }
                ID_ZOOM_IN => { FONT_SIZE = (FONT_SIZE + 2).min(48); apply_font(); }
                ID_ZOOM_OUT => { FONT_SIZE = (FONT_SIZE - 2).max(10); apply_font(); }
                ID_ZOOM_RESET => { FONT_SIZE = 18; apply_font(); }
                ID_CUT => { SendMessageW(H_MAIN, WM_CUT as u32, 0, 0); update_status(); }
                ID_COPY => { SendMessageW(H_MAIN, WM_COPY as u32, 0, 0); }
                ID_PASTE => { SendMessageW(H_MAIN, WM_PASTE as u32, 0, 0); update_status(); }
                ID_SELECT_ALL => { if GetFocus() == H_SEARCH { SendMessageW(H_SEARCH, EM_SETSEL as u32, 0, -1); } else if GetFocus() == H_REPLACE_BOX { SendMessageW(H_REPLACE_BOX, EM_SETSEL as u32, 0, -1); } else { SendMessageW(H_MAIN, EM_SETSEL as u32, 0, -1); SetFocus(H_MAIN); } }
                ID_UNDO => { let cur = get_text(H_MAIN); if let Some(prev) = UNDO_STACK.pop() { REDO_STACK.push(cur); IGNORE_CHANGE = true; set_text(H_MAIN, &prev); IGNORE_CHANGE = false; LAST_SAVED_TEXT = prev; } InvalidateRect(hwnd, null_mut(), 1); update_status(); }
                ID_REDO => { let cur = get_text(H_MAIN); if let Some(next) = REDO_STACK.pop() { UNDO_STACK.push(cur); IGNORE_CHANGE = true; set_text(H_MAIN, &next); IGNORE_CHANGE = false; LAST_SAVED_TEXT = next; } InvalidateRect(hwnd, null_mut(), 1); update_status(); }
                _ => {}
            } 0
        }
        WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYUP | WM_LBUTTONUP => { let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 }; InvalidateRect(hwnd, &mut rr, 1); update_status(); DefWindowProcW(hwnd, msg, wparam, lparam) }
        WM_SIZE => { let w = LOWORD(lparam as DWORD) as i32; let h = HIWORD(lparam as DWORD) as i32; if !H_HEAD_CODE.is_null() { MoveWindow(H_HEAD_CODE, LEFT + LINE_W + 5, 78, w - LINE_W - 25, 20, 1); } if !H_MAIN.is_null() { MoveWindow(H_MAIN, LEFT + LINE_W + 5, TOP, w - LINE_W - 25, h - 110, 1); } if !H_STATUS.is_null() { MoveWindow(H_STATUS, LEFT, h - 30, w - 20, 22, 1); } InvalidateRect(hwnd, null_mut(), 1); 0 }
        WM_DESTROY => { KillTimer(hwnd, TIMER_AUTOSAVE); PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
fn main() {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class_name = to_wide("CsPad32");
        let wc = WNDCLASSW { style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst, hIcon: LoadIconW(hinst, 1 as *const u16), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: (COLOR_WINDOW + 1) as HBRUSH, lpszMenuName: null(), lpszClassName: class_name.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), to_wide("CsPad 4.1 - Real Editor").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 40, 1080, 640, null_mut(), null_mut(), hinst, null_mut());
        let mut accels = [
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'A' as WORD, cmd: ID_SELECT_ALL as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'S' as WORD, cmd: ID_SAVE as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'Z' as WORD, cmd: ID_UNDO as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'Y' as WORD, cmd: ID_REDO as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'X' as WORD, cmd: ID_CUT as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'C' as WORD, cmd: ID_COPY as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'V' as WORD, cmd: ID_PASTE as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: VK_ADD as WORD, cmd: ID_ZOOM_IN as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: VK_SUBTRACT as WORD, cmd: ID_ZOOM_OUT as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: '0' as WORD, cmd: ID_ZOOM_RESET as WORD },
        ];
        let haccel = CreateAcceleratorTableW(accels.as_mut_ptr(), accels.len() as i32);
        set_titlebar_dark(hwnd, DARK_ON);
        ShowWindow(hwnd, SW_SHOW); UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 { if TranslateAcceleratorW(hwnd, haccel, &mut msg) == 0 { TranslateMessage(&mut msg); DispatchMessageW(&mut msg); } }
        DestroyAcceleratorTable(haccel);
    }
}
