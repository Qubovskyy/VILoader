//! A small Rust mod: logs where the game is, and in `vi_mod_ready` uses a
//! function the C++ example mod shares, if it is loaded. Build, then copy
//! `target\release\hello_mod.dll` to `mods\`.

use std::ffi::c_int;

use vi_modapi::ViApi;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vi_mod_init(api: *const ViApi) -> c_int {
    let api = unsafe { &*api };
    if !api.compatible() {
        return 1;
    }
    api.log_str(&format!("game image at {:#x}, {} MiB", api.game_base, api.game_size >> 20));
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vi_mod_ready(api: *const ViApi) {
    let api = unsafe { &*api };
    let shared = unsafe { (api.lookup)(c"cpp_mod.frames".as_ptr()) } as *const extern "C" fn() -> u64;
    match unsafe { shared.as_ref() } {
        Some(frames) => api.log_str(&format!("cpp_mod is here, {} frames so far", frames())),
        None => api.log_str("cpp_mod is not loaded"),
    }
}
