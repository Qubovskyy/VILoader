//! Crash protection: mods' functions are called under an SEH frame (guard.c). A crash turns that mod off
//! (callbacks skipped, hooks removed) instead of ending the game.

use std::ffi::c_void;

use crate::mods::{self, Status};

unsafe extern "C" {
    fn vi_guarded_call(f: *const c_void, a: usize, b: usize, c: usize, ret: *mut usize) -> u32;
}

/// `f(a, b, c)`; the exception code if it raised one.
pub unsafe fn call(f: *const c_void, a: usize, b: usize, c: usize) -> Result<usize, u32> {
    let mut ret = 0;
    match unsafe { vi_guarded_call(f, a, b, c, &mut ret) } {
        0 => Ok(ret),
        code => Err(code),
    }
}

/// Calls a function of a mod's: not at all if its mod is off; a crash turns its mod off. Err(()) then.
pub unsafe fn call_mod(f: *const c_void, a: usize, b: usize, c: usize) -> Result<usize, ()> {
    let owner = mods::owner_of(f as usize);
    if owner.as_deref().is_some_and(mods::is_off) {
        return Err(());
    }
    unsafe { call(f, a, b, c) }.map_err(|code| crashed(owner.as_deref().unwrap_or("?"), code, f as usize))
}

fn crashed(name: &str, code: u32, at: usize) {
    let what = match code {
        0xC000_0005 => "access violation".to_string(),
        0xC000_001D => "illegal instruction".into(),
        0xC000_0094 => "division by zero".into(),
        0xC000_00FD => "stack overflow".into(),
        0xE06D_7363 => "uncaught C++ exception".into(),
        c => format!("exception {c:#x}"),
    };
    crate::log(&format!("[{name}] CRASH: {what} in a call to {at:#x}; the mod is turned off"));
    mods::set_status(name, Status::Crashed(what));
    let removed = crate::hooks::unhook_owner(name);
    if removed > 0 {
        crate::log(&format!("[{name}] {removed} hook(s) removed"));
    }
    crate::overlay::forget(name);
    crate::overlay::notify(&format!("{name} crashed and was turned off"), 8.0);
}
