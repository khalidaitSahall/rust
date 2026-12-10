#![windows_subsystem = "windows"]
#![allow(non_snake_case)]
#![allow(static_mut_refs)]

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write, Seek, SeekFrom, BufReader, BufWriter};
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use winapi::shared::minwindef::*;
use winapi::shared::windef::*;
use winapi::um::commdlg::{GetOpenFileNameW, GetSaveFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OFN_OVERWRITEPROMPT};
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::wingdi::{CreateFontW, FW_NORMAL, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_MODERN, GetTextMetricsW, TEXTMETRICW, SetBkMode, TRANSPARENT, TextOutW, SelectObject, GetStockObject, WHITE_BRUSH};
use winapi::um::winuser::*;

const ID_OPEN: i32 = 1;
const ID_SAVE: i32 = 2;
const ID_NEW: i32 = 3;
const ID_FIND: i32 = 4;
const ID_MAIN: i32 = 10;
const ID_SEARCH: i32 = 12;
const ID_HEAD_LINE: i32 = 13;
const ID_HEAD_CODE: i32 = 14;
const ID_SELECT_ALL: i32 = 20;
const ID_UNDO: i32 = 21;
const ID_PREV: i32 = 22;
const ID_NEXT: i32 = 23;
const ID_PAGE: i32 = 24;
const ID_GOTO: i32 = 25;
const ID_GOTO_BOX: i32 = 26;

const LINE_W: i32 = 90;
const LEFT: i32 = 10;
const TOP: i32 = 75;
const MAX_TEXT: usize = 2147483646;
const PAGE_LINES: usize = 20000;

static mut H_MAIN: HWND = null_mut();
static mut H_SEARCH: HWND = null_mut();
static mut H_HEAD_LINE: HWND = null_mut();
static mut H_HEAD_CODE: HWND = null_mut();
static mut H_PAGE: HWND = null_mut();
static mut H_GOTO_BOX: HWND = null_mut();
static mut H_FONT: HFONT = null_mut();
static mut CURRENT_PATH: Option<PathBuf> = None;
static mut LAST_FIND: usize = 0;
static mut LAST_FIND_BYTE: u64 = 0;
static mut IS_LOADING: bool = false;
static mut PAGE_STARTS: Vec<u64> = Vec::new();
static mut PAGE_INDEX: usize = 0;
static mut TOTAL_LINES: usize = 0;
static mut FILE_SIZE: u64 = 0;
static mut IS_BIG: bool = false;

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

fn update_page_label() {
    unsafe {
        if H_PAGE.is_null() { return; }
        let total_pages = if PAGE_STARTS.is_empty() { 1 } else { PAGE_STARTS.len() };
        let mb = FILE_SIZE as f64 / 1024.0 / 1024.0;
        let t = if CURRENT_PATH.is_none() {
            "page 1 / 1 - new".to_string()
        } else {
            format!("page {} / {} - {} lines - {:.1} MB", PAGE_INDEX + 1, total_pages, TOTAL_LINES, mb)
        };
        set_text(H_PAGE, &t);
        if !H_GOTO_BOX.is_null() {
            set_text(H_GOTO_BOX, &format!("{}", PAGE_INDEX + 1));
        }
    }
}

fn goto_page(n: usize) {
    unsafe {
        if PAGE_STARTS.is_empty() { return; }
        let mut idx = if n == 0 { 0 } else { n - 1 };
        if idx >= PAGE_STARTS.len() { idx = PAGE_STARTS.len() - 1; }
        load_page(idx);
        SetFocus(H_MAIN);
    }
}

fn scan_pages(path: &Path) -> bool {
    unsafe {
        PAGE_STARTS = vec![0];
        TOTAL_LINES = 0;
        FILE_SIZE = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        IS_BIG = FILE_SIZE > 5 * 1024 * 1024;
        let f = match File::open(path) { Ok(x) => x, Err(_) => return false };
        let mut r = BufReader::with_capacity(65536, f);
        let mut buf = [0u8; 65536];
        let mut pos: u64 = 0;
        let mut lines_in_page = 0usize;
        loop {
            let n = match r.read(&mut buf) { Ok(x) => x, Err(_) => break };
            if n == 0 { break; }
            for i in 0..n {
                if buf[i] == b'\n' {
                    TOTAL_LINES += 1;
                    lines_in_page += 1;
                    if lines_in_page >= PAGE_LINES {
                        PAGE_STARTS.push(pos + i as u64 + 1);
                        lines_in_page = 0;
                    }
                }
            }
            pos += n as u64;
        }
        if TOTAL_LINES == 0 && FILE_SIZE > 0 { TOTAL_LINES = 1; }
        if FILE_SIZE > 0 { TOTAL_LINES += 1; }
        true
    }
}

fn load_page(idx: usize) {
    unsafe {
        let path = match CURRENT_PATH.clone() { Some(p) => p, None => return };
        if PAGE_STARTS.is_empty() { scan_pages(&path); }
        if idx >= PAGE_STARTS.len() { return; }
        PAGE_INDEX = idx;
        let start = PAGE_STARTS[idx];
        let end = if idx + 1 < PAGE_STARTS.len() { PAGE_STARTS[idx + 1] } else { FILE_SIZE };
        let len = (end - start) as usize;
        let mut f = match File::open(&path) { Ok(x) => x, Err(_) => return };
        let _ = f.seek(SeekFrom::Start(start));
        let mut bytes = vec![0u8; len];
        let _ = f.read_exact(&mut bytes);
        let text = String::from_utf8_lossy(&bytes).to_string();
        IS_LOADING = true;
        set_text(H_MAIN, &text);
        IS_LOADING = false;
        LAST_FIND = 0;
        LAST_FIND_BYTE = PAGE_STARTS[idx];
        update_head();
        update_page_label();
        InvalidateRect(GetParent(H_MAIN), null_mut(), 1);
    }
}

fn save_current_page() {
    unsafe {
        let path = match CURRENT_PATH.clone() { Some(p) => p, None => return };
        if PAGE_STARTS.is_empty() { return; }
        let idx = PAGE_INDEX;
        let start = PAGE_STARTS[idx];
        let end = if idx + 1 < PAGE_STARTS.len() { PAGE_STARTS[idx + 1] } else { FILE_SIZE };
        let new_text = get_text(H_MAIN);
        let new_bytes = new_text.as_bytes();
        let tmp = path.with_extension("tmp_cspad");
        let mut out = match File::create(&tmp) { Ok(x) => BufWriter::with_capacity(65536, x), Err(_) => return };
        {
            let mut f = File::open(&path).unwrap();
            let mut left = start;
            let mut buf = [0u8; 65536];
            while left > 0 {
                let want = left.min(65536) as usize;
                let n = f.read(&mut buf[..want]).unwrap_or(0);
                if n == 0 { break; }
                let _ = out.write_all(&buf[..n]);
                left -= n as u64;
            }
        }
        let _ = out.write_all(new_bytes);
        {
            let mut f = File::open(&path).unwrap();
            let _ = f.seek(SeekFrom::Start(end));
            let mut buf = [0u8; 65536];
            loop {
                let n = f.read(&mut buf).unwrap_or(0);
                if n == 0 { break; }
                let _ = out.write_all(&buf[..n]);
            }
        }
        let _ = out.flush();
        drop(out);
        let _ = fs::remove_file(&path);
        let _ = fs::rename(&tmp, &path);
        scan_pages(&path);
        let mut new_idx = idx;
        if new_idx >= PAGE_STARTS.len() && !PAGE_STARTS.is_empty() { new_idx = PAGE_STARTS.len() - 1; }
        PAGE_INDEX = new_idx;
        LAST_FIND = 0;
        LAST_FIND_BYTE = PAGE_STARTS[new_idx];
        update_page_label();
        update_head();
    }
}

fn find_subslice(hay: &Vec<u8>, needle: &Vec<u8>) -> Option<usize> {
    if needle.len() > hay.len() { return None; }
    hay.windows(needle.len()).position(|w| w == needle.as_slice())
}

fn find_in_file_range(path: &Path, needle: &Vec<u8>, from: u64, to: u64) -> Option<u64> {
    if needle.is_empty() || to <= from { return None; }
    let mut f = File::open(path).ok()?;
    let _ = f.seek(SeekFrom::Start(from));
    let mut remaining = to - from;
    let mut buf = vec![0u8; 65536];
    let mut tail: Vec<u8> = Vec::new();
    let mut base: u64 = from;
    while remaining > 0 {
        let want = remaining.min(65536) as usize;
        let n = f.read(&mut buf[..want]).unwrap_or(0);
        if n == 0 { break; }
        let mut hay: Vec<u8> = Vec::with_capacity(tail.len() + n);
        hay.extend_from_slice(&tail);
        hay.extend_from_slice(&buf[..n]);
        if let Some(pos) = find_subslice(&hay, needle) {
            let found = base - tail.len() as u64 + pos as u64;
            if found + needle.len() as u64 <= to {
                return Some(found);
            }
        }
        let keep = if needle.len() > 1 { needle.len() - 1 } else { 0 };
        let keep = keep.min(hay.len());
        tail = hay[hay.len() - keep..].to_vec();
        base += n as u64;
        remaining -= n as u64;
    }
    None
}

fn do_global_find(needle_str: &str) {
    unsafe {
        let path = match CURRENT_PATH.clone() { Some(p) => p, None => {
            // fichier jdid, 9lb gher f chacha mn lwl
            let text = get_text(H_MAIN);
            if let Some(pos) = text.find(needle_str) {
                let end = pos + needle_str.len();
                SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
                SetFocus(H_MAIN);
                LAST_FIND = end;
                if LAST_FIND >= text.len() { LAST_FIND = 0; }
            } else {
                set_text(H_HEAD_CODE, &format!("code  |  NOT FOUND: {}", needle_str));
            }
            return;
        }};
        let needle: Vec<u8> = needle_str.as_bytes().to_vec();
        let mut found = find_in_file_range(&path, &needle, LAST_FIND_BYTE, FILE_SIZE);
        if found.is_none() && LAST_FIND_BYTE > 0 {
            found = find_in_file_range(&path, &needle, 0, LAST_FIND_BYTE);
        }
        let off = match found { Some(x) => x, None => {
            LAST_FIND_BYTE = 0; LAST_FIND = 0;
            set_text(H_HEAD_CODE, &format!("code  |  NOT FOUND: {}  |  {}", needle_str, path.to_string_lossy()));
            return;
        }};
        LAST_FIND_BYTE = off + needle.len() as u64;
        let mut page_idx = 0usize;
        for i in 0..PAGE_STARTS.len() {
            if PAGE_STARTS[i] <= off { page_idx = i; } else { break; }
        }
        if page_idx != PAGE_INDEX {
            load_page(page_idx);
            // load_page kayrjj3 LAST_FIND_BYTE l bdaya dyal page, n3awd n7to
            LAST_FIND_BYTE = off + needle.len() as u64;
        }
        let page_text = get_text(H_MAIN);
        let page_start = PAGE_STARTS[page_idx];
        let byte_in_page = (off - page_start) as usize;
        let char_pos = page_text[..byte_in_page.min(page_text.len())].chars().count();
        let search_from = char_pos.saturating_sub(2);
        if let Some(pos) = page_text[search_from..].find(needle_str).map(|i| i + search_from) {
            let end = pos + needle_str.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN);
            LAST_FIND = end;
            SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
        } else {
            SendMessageW(H_MAIN, EM_SETSEL as u32, char_pos as WPARAM, (char_pos + needle_str.len()) as LPARAM);
            SetFocus(H_MAIN);
            LAST_FIND = char_pos + needle_str.len();
        }
        update_head();
    }
}

// FIX: find lwl f chacha, 3ad f fichier
fn do_find() {
    unsafe {
        let needle = get_text(H_SEARCH);
        if needle.trim().is_empty() { return; }
        let needle = needle.trim().to_string();
        let text = get_text(H_MAIN);
        if text.is_empty() {
            // chacha khawya, 9lb f fichier
            do_global_find(&needle);
            return;
        }
        // FIX: ila LAST_FIND kbr mn text, rj3o l 0, bax ma yfoutch text
        if LAST_FIND > text.len() { LAST_FIND = 0; }
        // 1) 9lb mn fin wslna f had page
        if let Some(pos) = text[LAST_FIND..].find(&needle).map(|i| i + LAST_FIND) {
            let end = pos + needle.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN);
            LAST_FIND = end;
            let byte_pos = text[..pos].as_bytes().len() as u64;
            if !PAGE_STARTS.is_empty() {
                LAST_FIND_BYTE = PAGE_STARTS[PAGE_INDEX] + byte_pos + needle.len() as u64;
            }
            SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head();
            return;
        }
        // 2) 9lb mn lwl dyal had page (wrap f nafs page)
        if let Some(pos) = text.find(&needle) {
            let end = pos + needle.len();
            SendMessageW(H_MAIN, EM_SETSEL as u32, pos as WPARAM, end as LPARAM);
            SetFocus(H_MAIN);
            LAST_FIND = end;
            let byte_pos = text[..pos].as_bytes().len() as u64;
            if !PAGE_STARTS.is_empty() {
                LAST_FIND_BYTE = PAGE_STARTS[PAGE_INDEX] + byte_pos + needle.len() as u64;
            }
            SendMessageW(H_MAIN, EM_SCROLLCARET as u32, 0, 0);
            update_head();
            return;
        }
        // 3) ma l9inach f had page, 9lb f ga3 fichier (pages akhrin)
        if CURRENT_PATH.is_some() {
            let page_end = if PAGE_INDEX + 1 < PAGE_STARTS.len() { PAGE_STARTS[PAGE_INDEX + 1] } else { FILE_SIZE };
            LAST_FIND_BYTE = page_end;
            do_global_find(&needle);
        } else {
            // fichier jdid, ma kaynch f pages akhrin
            LAST_FIND = 0;
            set_text(H_HEAD_CODE, &format!("code  |  NOT FOUND: {}", needle));
        }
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
        let base = PAGE_INDEX * PAGE_LINES;
        let text = get_text(H_MAIN);
        let text16: Vec<u16> = text.encode_utf16().collect();
        let mut logical = base + 1;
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

fn update_head() {
    unsafe {
        let (path, name) = match &CURRENT_PATH {
            Some(p) => (p.to_string_lossy().to_string(), p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or("untitled".to_string())),
            None => ("untitled".to_string(), "untitled".to_string()),
        };
        set_text(H_HEAD_CODE, &format!("code  |  {}  |  {}", name, path));
    }
}

fn do_save(hwnd: HWND) {
    unsafe {
        if CURRENT_PATH.is_none() {
            let text = get_text(H_MAIN);
            let mut file = vec![0u16; 1024];
            let filter = to_wide("All Files\0*.*\0");
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
            ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_OVERWRITEPROMPT;
            if GetSaveFileNameW(&mut ofn) != 0 {
                let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
                let _ = fs::write(&path_str, text);
                CURRENT_PATH = Some(PathBuf::from(&path_str));
                scan_pages(&PathBuf::from(&path_str));
                update_head(); update_page_label();
            }
            return;
        }
        save_current_page();
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let font_name = to_wide("Consolas");
            H_FONT = CreateFontW(18, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FF_MODERN, font_name.as_ptr());
            let hinst = GetModuleHandleW(null());
            let btn_class = to_wide("BUTTON");
            let btn = |id: i32, text: &str, x: i32, w: i32| {
                let t = to_wide(text);
                CreateWindowExW(0, btn_class.as_ptr(), t.as_ptr(), WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, x, 8, w, 28, hwnd, id as HMENU, hinst, null_mut())
            };
            btn(ID_OPEN, "open", 10, 70);
            btn(ID_SAVE, "save", 90, 70);
            btn(ID_NEW, "new", 170, 70);
            let edit_class = to_wide("EDIT");
            H_SEARCH = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 250, 8, 180, 28, hwnd, ID_SEARCH as HMENU, hinst, null_mut());
            btn(ID_FIND, "find", 440, 50);
            btn(ID_PREV, "< prev", 500, 70);
            btn(ID_NEXT, "next >", 580, 70);
            H_GOTO_BOX = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), to_wide("1").as_ptr(), WS_CHILD | WS_VISIBLE | ES_NUMBER | ES_AUTOHSCROLL, 660, 8, 60, 28, hwnd, ID_GOTO_BOX as HMENU, hinst, null_mut());
            btn(ID_GOTO, "go", 730, 40);
            let static_class = to_wide("STATIC");
            H_HEAD_LINE = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("line").as_ptr(), WS_CHILD | WS_VISIBLE | SS_CENTER, LEFT, 48, LINE_W, 20, hwnd, ID_HEAD_LINE as HMENU, hinst, null_mut());
            H_HEAD_CODE = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("code  |  untitled").as_ptr(), WS_CHILD | WS_VISIBLE, LEFT + LINE_W + 5, 48, 850, 20, hwnd, ID_HEAD_CODE as HMENU, hinst, null_mut());
            H_PAGE = CreateWindowExW(WS_EX_CLIENTEDGE, static_class.as_ptr(), to_wide("page 1 / 1 - new").as_ptr(), WS_CHILD | WS_VISIBLE | SS_CENTER, 780, 8, 160, 28, hwnd, ID_PAGE as HMENU, hinst, null_mut());
            H_MAIN = CreateWindowExW(WS_EX_CLIENTEDGE, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL, LEFT + LINE_W + 5, TOP, 850, 500, hwnd, ID_MAIN as HMENU, hinst, null_mut());
            SendMessageW(H_MAIN, EM_SETLIMITTEXT as u32, MAX_TEXT as WPARAM, 0);
            SendMessageW(H_SEARCH, EM_SETLIMITTEXT as u32, 100000 as WPARAM, 0);
            for h in [H_MAIN, H_SEARCH, H_HEAD_LINE, H_HEAD_CODE, H_PAGE, H_GOTO_BOX] { if !h.is_null() { SendMessageW(h, WM_SETFONT, H_FONT as WPARAM, 1); } }
            update_head(); update_page_label();
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            let mut bar = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: r.bottom };
            FillRect(hdc, &mut bar, GetStockObject(WHITE_BRUSH as i32) as HBRUSH);
            paint_numbers(hwnd, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_COMMAND => {
            let id = LOWORD(wparam as DWORD) as i32;
            let notif = HIWORD(wparam as DWORD) as u32;
            // FIX: mnin tktb f search, rj3 find l lwl
            if lparam as HWND == H_SEARCH && notif == EN_CHANGE as u32 {
                LAST_FIND = 0;
                LAST_FIND_BYTE = 0;
                return 0;
            }
            if lparam as HWND == H_MAIN && notif == EN_CHANGE as u32 {
                if !IS_LOADING {
                    // FIX: mnin tktb text jdid, find kayrja3 l lwl, bax ma yfoutch text
                    // walakin ma kanrjj3ohch f kol 7arf ila kan find deja khdam? kanrjj3oh gher ila text t9sr
                    // bsata: kanb9aw LAST_FIND kima hwa, w do_find kayclampih
                    let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 };
                    InvalidateRect(hwnd, &mut rr, 1);
                }
                return 0;
            }
            match id {
                ID_OPEN => {
                    let mut file = vec![0u16; 1024];
                    let filter = to_wide("All Files\0*.*\0Rust\0*.rs\0HTML\0*.html;*.htm\0Python\0*.py\0JS\0*.js\0C++\0*.cpp;*.c;*.h\0");
                    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as DWORD;
                    ofn.hwndOwner = hwnd; ofn.lpstrFile = file.as_mut_ptr(); ofn.nMaxFile = 1024; ofn.lpstrFilter = filter.as_ptr(); ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                    if GetOpenFileNameW(&mut ofn) != 0 {
                        let path_str = String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]);
                        let p = PathBuf::from(&path_str);
                        CURRENT_PATH = Some(p.clone());
                        scan_pages(&p);
                        PAGE_INDEX = 0;
                        LAST_FIND_BYTE = 0;
                        LAST_FIND = 0;
                        load_page(0);
                    }
                }
                ID_SAVE => { do_save(hwnd); }
                ID_NEW => { set_text(H_MAIN, ""); LAST_FIND = 0; LAST_FIND_BYTE = 0; CURRENT_PATH = None; PAGE_STARTS = vec![0]; PAGE_INDEX = 0; TOTAL_LINES = 0; FILE_SIZE = 0; InvalidateRect(hwnd, null_mut(), 1); update_head(); update_page_label(); }
                ID_PREV => { if PAGE_INDEX > 0 { load_page(PAGE_INDEX - 1); } }
                ID_NEXT => { if PAGE_INDEX + 1 < PAGE_STARTS.len() { load_page(PAGE_INDEX + 1); } }
                ID_GOTO => {
                    let txt = get_text(H_GOTO_BOX);
                    if let Ok(n) = txt.trim().parse::<usize>() {
                        if n >= 1 { goto_page(n); }
                    }
                }
                ID_FIND => { do_find(); }
                ID_SELECT_ALL => {
                    if GetFocus() == H_SEARCH { SendMessageW(H_SEARCH, EM_SETSEL as u32, 0, -1); }
                    else if GetFocus() == H_GOTO_BOX { SendMessageW(H_GOTO_BOX, EM_SETSEL as u32, 0, -1); }
                    else { SendMessageW(H_MAIN, EM_SETSEL as u32, 0, -1); SetFocus(H_MAIN); }
                }
                ID_UNDO => { SendMessageW(H_MAIN, EM_UNDO as u32, 0, 0); InvalidateRect(hwnd, null_mut(), 1); }
                _ => {}
            }
            0
        }
        WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYUP => {
            let mut rr = RECT { left: LEFT, top: TOP, right: LEFT + LINE_W, bottom: 10000 };
            InvalidateRect(hwnd, &mut rr, 1);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let w = LOWORD(lparam as DWORD) as i32;
            let h = HIWORD(lparam as DWORD) as i32;
            if !H_HEAD_LINE.is_null() { MoveWindow(H_HEAD_LINE, LEFT, 48, LINE_W, 20, 1); }
            if !H_HEAD_CODE.is_null() { MoveWindow(H_HEAD_CODE, LEFT + LINE_W + 5, 48, w - LINE_W - 25, 20, 1); }
            if !H_MAIN.is_null() { MoveWindow(H_MAIN, LEFT + LINE_W + 5, TOP, w - LINE_W - 25, h - 90, 1); }
            if !H_PAGE.is_null() { MoveWindow(H_PAGE, w - 200, 8, 180, 28, 1); }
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
        let class_name = to_wide("CsPad");
        let wc = WNDCLASSW { style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst, hIcon: LoadIconW(null_mut(), IDI_APPLICATION), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: (COLOR_WINDOW + 1) as HBRUSH, lpszMenuName: null(), lpszClassName: class_name.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), to_wide("CsPad - bismillah").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 250, 60, 980, 620, null_mut(), null_mut(), hinst, null_mut());
        let mut accels = [
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'A' as WORD, cmd: ID_SELECT_ALL as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'S' as WORD, cmd: ID_SAVE as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: 'Z' as WORD, cmd: ID_UNDO as WORD },
            ACCEL { fVirt: FVIRTKEY as BYTE, key: VK_NEXT as WORD, cmd: ID_NEXT as WORD },
            ACCEL { fVirt: FVIRTKEY as BYTE, key: VK_PRIOR as WORD, cmd: ID_PREV as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: VK_RIGHT as WORD, cmd: ID_NEXT as WORD },
            ACCEL { fVirt: (FCONTROL | FVIRTKEY) as BYTE, key: VK_LEFT as WORD, cmd: ID_PREV as WORD },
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
