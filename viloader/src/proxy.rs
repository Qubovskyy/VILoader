//! Standing in for a system DLL. Under any file name in [`DLLS`] (winmm.dll,
//! version.dll, dinput8.dll...) this DLL loads the real one from System32
//! and sends every export there. Under any other name (viloader.asi loaded by
//! another ASI loader, or a test) it proxies nothing and only loads mods.

use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

include!(concat!(env!("OUT_DIR"), "/proxy_exports.rs"));

/// What an export the real DLL lacks returns (0: FALSE/NULL/ERROR_SUCCESS-style no-op).
extern "C" fn missing() -> usize {
    0
}

/// Fills the slots from System32\<stem>.dll. Returns the DLL proxied, if any.
pub fn init(stem: &str) -> Result<Option<&'static str>, String> {
    let Some(&dll) = DLLS.iter().find(|d| d.eq_ignore_ascii_case(stem)) else {
        for slot in SLOTS.iter().chain(&ORD_SLOTS) {
            slot.store(missing as *const () as usize, Ordering::Relaxed);
        }
        return Ok(None);
    };
    let mut dir = vec![0u16; 260];
    let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    let path: Vec<u16> = String::from_utf16_lossy(&dir[..len])
        .chars()
        .chain(format!("\\{dll}.dll").chars())
        .collect::<String>()
        .encode_utf16()
        .chain([0])
        .collect();
    let real: HMODULE = unsafe { LoadLibraryW(path.as_ptr()) };
    if real.is_null() {
        return Err(format!("cannot load the real {dll}.dll: {}", std::io::Error::last_os_error()));
    }
    for (slot, name) in SLOTS.iter().zip(NAMES) {
        let c = std::ffi::CString::new(name).unwrap();
        let f = unsafe { GetProcAddress(real, c.as_ptr().cast()) }.map_or(missing as *const () as usize, |f| f as usize);
        slot.store(f, Ordering::Relaxed);
    }
    // Ordinal-only exports exist only in xinput; anywhere else ordinal 100 is some other function.
    let xinput = dll.starts_with("xinput");
    for (slot, &ord) in ORD_SLOTS.iter().zip(&ORDINALS) {
        let f = if xinput { unsafe { GetProcAddress(real, ord as usize as *const u8) } } else { None };
        slot.store(f.map_or(missing as *const () as usize, |f| f as usize), Ordering::Relaxed);
    }
    Ok(Some(dll))
}
