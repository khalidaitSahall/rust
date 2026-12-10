#![windows_subsystem = "windows"]
#![allow(non_snake_case)]
#![allow(static_mut_refs)]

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
use winapi::um::wingdi::{CreateFontW, FW_NORMAL, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_MODERN, GetTextMetricsW, TEXTMETRICW, SetBkMode, TRANSPARENT, TextOutW, SelectObject, GetStockObject, WHITE_BRUSH, DeleteObject};
use winapi::um::winuser::*;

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

const LINE_W: i32 = 90;
const LEFT: i32 = 10;
const TOP: i32 = 75;

static mut H_MAIN: HWND = null_mut();
static mut H_SEARCH: HWND = null_mut();
static mut H_REPLACE_BOX: HWND = null_mut();
static mut H_HEAD_CODE: HWND = null_mut();
static mut H_STATUS: HWND = null_mut();
static mut H_WRAP_BTN: HWND = null_mut();
static mut H_FONT: HFONT = null_mut();
static mut H_PARENT: HWND = null_mut();
static mut CURRENT_PATH: Option<PathBuf> = None;
static mut LAST_FIND: usize = 0;
static mut FONT_SIZE: i32 = 18;
static mut WRAP_ON: bool = true;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(once(0)).collect()
}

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
    unsafe {
        let w = to_wide(s);
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

fn update_head() {
    unsafe {
        let (path, name) = match &CURRENT_PATH {
            Some(p) => (p.to_string_lossy().to_string(), p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or("untitled".to_string())),
            None => ("untitled".to_string(), "untitled".to_string()),
        };
        set_text(H_HEAD_CODE, &format!("code  |  {}  |  {}", name, path));
    }
}

// Status Bar: Line, Col, Chars, Zoom
fn update_status() {
    unsafe {
        if H_STATUS.is_null() || H_MAIN.is_null() { return; }
        let text = get_text(H_MAIN);
        let mut start: i32 = 0;
        let mut end: i32 = 0;
        SendMessageW(H_MAIN, EM_GETSEL as u32, &mut start as *mut i32 as WPARAM, &mut end as *mut i32 as LPARAM);
        let pos = start as usize;
        let before = &text[..pos.min(text.len())];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        let zoom = (FONT_SIZE * 100 / 18).max(10);
        let wrap_txt = if WRAP_ON { "Wrap: ON" } else { "Wrap: OFF" };
        set_text(H_STATUS, &format!("  Line: {}  |  Col: {}  |  Chars: {}  |  Zoom: {}%  |  {}", line, col, text.chars().count(), zoom, wrap_txt));
    }
}

fn apply_font() {
    unsafe {
        if !H_FONT.is_null() { DeleteObject(H_FONT as HGDIOBJ); }
        let font_name = to_wide("Consolas");
        H_FONT = CreateFontW(FONT_SIZE, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_MODERN, font_name.as_ptr());
        for h in [H_MAIN, H_SEARCH, H_REPLACE_BOX, H_HEAD_CODE, H_STATUS] {
            if !h.is_null() { SendMessageW(h, WM_SETFONT, H_FONT as WPARAM, 1); }
        }
        if !H_PARENT.is_null() { InvalidateRect(H_PARENT, null_mut(), 1); }
        update_status();
    }
}

// Rebuild EDIT when Wrap changes - Wrap needs new window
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
        // Wrap ON = no ES_AUTOHSCROLL, Wrap OFF = ES_AUTOHSCROLL + WS_HSCROLL
        let style: DWORD = if WRAP_ON {
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL
        } else {
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_AUTOHSCROLL
        };
        H_MAIN = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), style, LEFT + LINE_W + 5, TOP, w.max(100), h.max(100), H_PARENT, ID_MAIN as HMENU, hinst, null_mut());
        SendMessageW(H_MAIN, WM_SETFONT, H_FONT as WPARAM, 1);
        set_text(H_MAIN, &text);
        SetFocus(H_MAIN);
        LAST_FIND = 0;
        InvalidateRect(H_PARENT, null_mut(), 1);
        update_status();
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
            SetFocus(H_MAIN);
            LAST_FIND = end;
            SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head(); update_status();
            return;
        }
        if let Some(pos) = text.find(&needle) {
            let end = pos + needle.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN);
            LAST_FIND = end;
            SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head(); update_status();
            return;
        }
        LAST_FIND = 0;
        set_text(H_HEAD_CODE, &format!("code  |  NOT FOUND: {}", needle));
    }
}

// Replace one, then find next
fn do_replace() {
    unsafe {
        let needle = get_text(H_SEARCH);
        let repl = get_text(H_REPLACE_BOX);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let mut start: i32 = 0;
        let mut end: i32 = 0;
        SendMessageW(H_MAIN, EM_GETSEL as u32, &mut start as *mut i32 as WPARAM, &mut end as *mut i32 as LPARAM);
        let text = get_text(H_MAIN);
        let sel = if start >= 0 && end > start { text.get(start as usize..end as usize).unwrap_or("") } else { "" };
        if sel == needle {
            // Replace current selection
            SendMessageW(H_MAIN, EM_REPLACESEL as u32, 1, to_wide(&repl).as_ptr() as LPARAM);
            LAST_FIND = (start as usize) + repl.len();
        }
        do_find();
        update_status();
    }
}

fn do_replace_all() {
    unsafe {
        let needle = get_text(H_SEARCH);
        let repl = get_text(H_REPLACE_BOX);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let text = get_text(H_MAIN);
        if text.is_empty() { return; }
        let count = text.matches(&needle).count();
        let new_text = text.replace(&needle, &repl);
        set_text(H_MAIN, &new_text);
        LAST_FIND = 0;
        set_text(H_HEAD_CODE, &format!("code  |  Replaced {} times", count));
        update_status();
    }
}

fn paint_numbers(hwnd: HWND, hdc: HDC) {
    unsafe {
        if H_MAIN.is_null() { return; }
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        let old_font = SelectObject(hdc, H_FONT as HGDIOBJ);
        GetTextMetricsW(hdc, &mut tm);
        let line_h = if tm.tmHeight + tm.tmExternalLeading > 0 { tm.tmHeight + tm.tmExternalLeading } else { 20 };
        SetBkMode(hdc, TRANSPARENT as i32);
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let visible = ((rect.bottom - TOP) / line_h + 2).max(1) as usize;
        let first = SendMessageW(H_MAIN, EM_GETFIRSTVISIBLELINE as u32, 0, 0) as usize;
        let total_visual = SendMessageW(H_MAIN, EM_GETLINECOUNT as u32, 0, 0) as usize;
        let text = get_text(H_MAIN);
        let text16: Vec<u16> = text.encode_utf16().collect();
        let mut logical = 1usize;
        let mut prev_idx = 0usize;
        for v in 0..first.min(total_visual) {
            let idx = SendMessageW(H_MAIN, EM_LINEINDEX as u32, v as WPARAM, 0) as usize;
            let idx = if idx as isize == -1 { prev_idx } else { idx };
            for k in prev_idx..idx.min(text16.len()) { if text16[k] == b'\n' as u16 { logical += 1; } }
            prev_idx = idx;
        }
        for i in 0..visible {
            let v = first + i;
            if v >= total_visual { break; }
            let idx = SendMessageW(H_MAIN, EM_LINEINDEX as u32, v as WPARAM, 0) as usize;
            let idx = if idx as isize == -1 { prev_idx } else { idx };
            for k in prev_idx..idx.min(text16.len()) { if text16[k] == b'\n' as u16 { logical += 1; } }
            prev_idx = idx;
            let s = format!("{:05}", logical);
            let w = to_wide(&s);
            let char_w = tm.tmAveCharWidth.max(10);
            let text_w = char_w * s.len() as i32;
            let x = LEFT + LINE_W - 5 - text_w;
            let x = if x < LEFT + 2 { LEFT + 2 } else { x };
            TextOutW(hdc, x, TOP + (i as i32 * line_h), w.as_ptr(), s.len() as i32);
        }
        SelectObject(hdc, old_font);
    }
}

fn do_save(hwnd: HWND) {
    unsafe {
        if CURRENT_PATH.is_none() { do_save_as(hwnd); return; }
        let path = CURRENT_PATH.clone().unwrap();
        let text = get_text(H_MAIN);
        let _ = fs::copy(&path, format!("{}.bak", path.to_string_lossy()));
        let _ = fs::write(&path, text);
        update_head(); update_status();
    }
}

fn do_save_as(hwnd: HWND) {
    unsafe {
        let text = get_text(H_MAIN);
        let mut file = vec![0u16; 1024];
        // If file exists, fill current name
        if let Some(p) = CURRENT_PATH.clone() {
            let cur = to_wide(&p.to_string_lossy());
            for (i, c) in cur.iter().enumerate() { if i < 1024 { file[i] = *c; } }
        }
        let filter = to_wide("Text Files\0*.txt\0All Files\0*.*\0Rust\0*.rs\0");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
        ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut ofn) != 0 {
            let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
            let _ = fs::write(&path_str, text);
            CURRENT_PATH = Some(PathBuf::from(&path_str));
            update_head(); update_status();
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            H_PARENT = hwnd;
            let font_name = to_wide("Consolas");
            H_FONT = CreateFontW(FONT_SIZE, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_MODERN, font_name.as_ptr());
            let hinst = GetModuleHandleW(null());
            let btn_class = to_wide("BUTTON");
            let btn = |id: i32, text: &str, x: i32, w: i32| {
                let t = to_wide(text);
                CreateWindowExW(0, btn_class.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, x, 8, w, 28, hwnd, id as HMENU, hinst, null_mut())
            };
            btn(ID_OPEN, "open", 10, 70);
            btn(ID_SAVE, "save", 90, 70);
            btn(ID_SAVEAS, "save as", 170, 70);
            btn(ID_NEW, "new", 250, 50);
            let edit_class = to_wide("EDIT");
            H_SEARCH = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 310, 8, 130, 28, hwnd, ID_SEARCH as HMENU, hinst, null_mut());
            btn(ID_FIND, "find", 450, 50);
            H_REPLACE_BOX = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 510, 8, 130, 28, hwnd, ID_REPLACE_BOX as HMENU, hinst, null_mut());
            btn(ID_REPLACE, "replace", 650, 65);
            btn(ID_REPLACE_ALL, "replace all", 725, 80);
            btn(ID_WRAP, "wrap: ON", 815, 75);
            H_WRAP_BTN = GetDlgItem(hwnd, ID_WRAP);
            btn(ID_ZOOM_OUT, "-", 900, 25);
            btn(ID_ZOOM_RESET, "100%", 930, 50);
            btn(ID_ZOOM_IN, "+", 985, 25);
            let static_class = to_wide("STATIC");
            CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("line").as_ptr(), WS_CHILD | WS_VISIBLE | SS_CENTER, LEFT, 48, LINE_W, 20, hwnd, ID_HEAD_LINE as HMENU, hinst, null_mut());
            H_HEAD_CODE = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("code  |  untitled").as_ptr(), WS_CHILD | WS_VISIBLE, LEFT + LINE_W + 5, 48, 850, 20, hwnd, ID_HEAD_CODE as HMENU, hinst, null_mut());
            H_MAIN = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL, LEFT + LINE_W + 5, TOP, 850, 480, hwnd, ID_MAIN as HMENU, hinst, null_mut());
            H_STATUS = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("  Line: 1  |  Col: 1").as_ptr(), WS_CHILD | WS_VISIBLE, LEFT, 575, 950, 22, hwnd, ID_STATUS as HMENU, hinst, null_mut());
            for h in [H_MAIN, H_SEARCH, H_REPLACE_BOX, H_HEAD_CODE, H_STATUS] { if !h.is_null() { SendMessageW(h, WM_SETFONT, H_FONT as WPARAM, 1); } }
            update_head(); update_status();
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            let mut bar = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: r.bottom - 30 };
            FillRect(hdc, &mut bar, GetStockObject(WHITE_BRUSH as i32) as HBRUSH);
            paint_numbers(hwnd, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_COMMAND => {
            let id = LOWORD(wparam as DWORD) as i32;
            let notif = HIWORD(wparam as DWORD) as u32;
            if lparam as HWND == H_SEARCH && notif == EN_CHANGE as u32 { LAST_FIND = 0; return 0; }
            if lparam as HWND == H_MAIN && (notif == EN_CHANGE as u32 || notif == EN_UPDATE as u32) {
                let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 };
                InvalidateRect(hwnd, &mut rr, 1);
                update_status();
                return 0;
            }
            match id {
                ID_OPEN => {
                    let mut file = vec![0u16; 1024];
                    let filter = to_wide("All Files\0*.*\0Text\0*.txt\0Rust\0*.rs\0");
                    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
                    ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                    if GetOpenFileNameW(&mut ofn) != 0 {
                        let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
                        let text = fs::read_to_string(&path_str).unwrap_or_default();
                        CURRENT_PATH = Some(PathBuf::from(&path_str));
                        LAST_FIND = 0;
                        set_text(H_MAIN, &text);
                        update_head(); update_status();
                        InvalidateRect(hwnd, null_mut(), 1);
                    }
                }
                ID_SAVE => { do_save(hwnd); }
                ID_SAVEAS => { do_save_as(hwnd); }
                ID_NEW => { set_text(H_MAIN, ""); LAST_FIND = 0; CURRENT_PATH = None; InvalidateRect(hwnd, null_mut(), 1); update_head(); update_status(); }
                ID_FIND => { do_find(); }
                ID_REPLACE => { do_replace(); }
                ID_REPLACE_ALL => { do_replace_all(); }
                ID_WRAP => {
                    WRAP_ON = !WRAP_ON;
                    set_text(H_WRAP_BTN, if WRAP_ON { "wrap: ON" } else { "wrap: OFF" });
                    rebuild_editor();
                    update_status();
                }
                ID_ZOOM_IN => { FONT_SIZE = (FONT_SIZE + 2).min(48); apply_font(); }
                ID_ZOOM_OUT => { FONT_SIZE = (FONT_SIZE - 2).max(10); apply_font(); }
                ID_ZOOM_RESET => { FONT_SIZE = 18; apply_font(); }
                ID_CUT => { SendMessageW(H_MAIN, WM_CUT as u32, 0, 0); update_status(); }
                ID_COPY => { SendMessageW(H_MAIN, WM_COPY as u32, 0, 0); }
                ID_PASTE => { SendMessageW(H_MAIN, WM_PASTE as u32, 0, 0); update_status(); }
                ID_SELECT_ALL => {
                    if GetFocus() == H_SEARCH { SendMessageW(H_SEARCH, EM_SETSEL as u32, 0, -1); }
                    else if GetFocus() == H_REPLACE_BOX { SendMessageW(H_REPLACE_BOX, EM_SETSEL as u32, 0, -1); }
                    else { SendMessageW(H_MAIN, EM_SETSEL as u32, 0, -1); SetFocus(H_MAIN); }
                }
                ID_UNDO => { SendMessageW(H_MAIN, EM_UNDO as u32, 0, 0); InvalidateRect(hwnd, null_mut(), 1); update_status(); }
                ID_REDO => { SendMessageW(H_MAIN, EM_UNDO as u32, 0, 0); InvalidateRect(hwnd, null_mut(), 1); update_status(); }
                _ => {}
            }
            0
        }
        WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYUP | WM_LBUTTONUP => {
            let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 };
            InvalidateRect(hwnd, &mut rr, 1);
            update_status();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let w = LOWORD(lparam as DWORD) as i32;
            let h = HIWORD(lparam as DWORD) as i32;
            if !H_HEAD_CODE.is_null() { MoveWindow(H_HEAD_CODE, LEFT + LINE_W + 5, 48, w - LINE_W - 25, 20, 1); }
            if !H_MAIN.is_null() { MoveWindow(H_MAIN, LEFT + LINE_W + 5, TOP, w - LINE_W - 25, h - 110, 1); }
            if !H_STATUS.is_null() { MoveWindow(H_STATUS, LEFT, h - 30, w - 20, 22, 1); }
            InvalidateRect(hwnd, null_mut(), 1);
            0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class_name = to_wide("CsPad2");
        let wc = WNDCLASSW { style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst, hIcon: LoadIconW(null_mut(), IDI_APPLICATION), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: (COLOR_WINDOW + 1) as HBRUSH, lpszMenuName: null(), lpszClassName: class_name.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), to_wide("CsPad 2 - Notepad dyali").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 40, 1080, 640, null_mut(), null_mut(), hinst, null_mut());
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
        ShowWindow(hwnd, SW_SHOW); UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if TranslateAcceleratorW(hwnd, haccel, &mut msg) == 0 { TranslateMessage(&mut msg); DispatchMessageW(&mut msg); }
        }
        DestroyAcceleratorTable(haccel);
    }
}
