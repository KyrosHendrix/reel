use anyhow::{bail, Result};
use reel_verify::delay;
use std::path::Path;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetDlgCtrlID, GetParent, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SendMessageTimeoutW, IDOK,
    SMTO_ABORTIFHUNG, WM_COMMAND, WM_GETTEXT, WM_SETTEXT,
};

const TITLE: &str = "Export playlist";
const NAMES: [&str; 4] = ["queue", "playlist", "queue.m3u8", "playlist.m3u8"];

pub fn save_as(pid: u32, target: &Path) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(8);
    let mut found = false;
    while Instant::now() < end {
        if let Some(dialog) = find(pid) {
            found = true;
            if submit(dialog, target) {
                return Ok(());
            }
        }
        delay(100);
    }
    if found {
        bail!("Save dialog filename or Save button was not found");
    }
    bail!("Reel export dialog was not found")
}

fn read(window: HWND, get: unsafe extern "system" fn(HWND, *mut u16, i32) -> i32) -> String {
    let mut buffer = [0u16; 512];
    let length = unsafe { get(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn send(window: HWND, message: u32, wparam: usize, lparam: LPARAM) -> Option<usize> {
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            1000,
            &mut result,
        )
    };
    (sent != 0).then_some(result)
}

struct Search {
    pid: u32,
    dialog: HWND,
}

unsafe extern "system" fn top_level(window: HWND, data: LPARAM) -> BOOL {
    let search = &mut *(data as *mut Search);
    let mut owner = 0;
    GetWindowThreadProcessId(window, &mut owner);
    if owner == search.pid && IsWindowVisible(window) != 0 && read(window, GetWindowTextW) == TITLE
    {
        search.dialog = window;
        return 0;
    }
    1
}

fn find(pid: u32) -> Option<HWND> {
    let mut search = Search {
        pid,
        dialog: std::ptr::null_mut(),
    };
    unsafe { EnumWindows(Some(top_level), &mut search as *mut Search as LPARAM) };
    (!search.dialog.is_null()).then_some(search.dialog)
}

struct Controls {
    target: String,
    filled: bool,
    edit: HWND,
    save: HWND,
}

unsafe extern "system" fn child(window: HWND, data: LPARAM) -> BOOL {
    let controls = &mut *(data as *mut Controls);
    let class = read(window, GetClassNameW);
    if class == "Button" && GetDlgCtrlID(window) == IDOK {
        controls.save = window;
    } else if class == "Edit" {
        let mut buffer = [0u16; 512];
        let length = send(
            window,
            WM_GETTEXT,
            buffer.len(),
            buffer.as_mut_ptr() as LPARAM,
        )
        .unwrap_or(0);
        let value = String::from_utf16_lossy(&buffer[..length.min(buffer.len())]);
        if NAMES.contains(&value.as_str()) || value == controls.target {
            controls.filled = value == controls.target;
            controls.edit = window;
        }
    }
    BOOL::from(controls.edit.is_null() || controls.save.is_null())
}

fn submit(dialog: HWND, target: &Path) -> bool {
    let mut controls = Controls {
        target: target.to_string_lossy().into_owned(),
        filled: false,
        edit: std::ptr::null_mut(),
        save: std::ptr::null_mut(),
    };
    unsafe {
        EnumChildWindows(
            dialog,
            Some(child),
            &mut controls as *mut Controls as LPARAM,
        )
    };
    if controls.edit.is_null() || controls.save.is_null() {
        return false;
    }
    let name: Vec<u16> = controls.target.encode_utf16().chain([0]).collect();
    (controls.filled
        || send(controls.edit, WM_SETTEXT, 0, name.as_ptr() as LPARAM).is_some_and(|set| set != 0))
        && unsafe {
            PostMessageW(
                GetParent(controls.save),
                WM_COMMAND,
                IDOK as usize,
                controls.save as LPARAM,
            ) != 0
        }
}
