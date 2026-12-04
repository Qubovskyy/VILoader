//! The VILoader mod API, for mods written in Rust. Same layout as
//! `include/viloader.h` (C/C++).
//!
//! A mod is a DLL in `mods\` that exports `vi_mod_init` (required) and
//! `vi_mod_ready` (optional, called once every mod is initialised: the time
//! to `lookup` what other mods `publish`ed). Each mod gets its own [`ViApi`],
//! valid for the whole run; pass it back as the first argument where asked.

use std::ffi::{c_char, c_int, c_void};

/// The API's version. Fields are only ever appended: a mod built for version N works with any loader whose
/// `version >= N` (and `size` covers the fields it uses).
pub const VI_API_VERSION: u32 = 4;

/// `int vi_mod_init(const ViApi* api)`: 0 on success.
pub type ViModInit = unsafe extern "C" fn(api: *const ViApi) -> c_int;
/// `void vi_mod_ready(const ViApi* api)`.
pub type ViModReady = unsafe extern "C" fn(api: *const ViApi);
/// Called on every presented frame, on the render thread.
pub type ViPresentCallback = unsafe extern "C" fn(swapchain: *mut c_void, user: *mut c_void);
/// A key or pad button went down (`down` 1) or up (0); `vk` is a Windows virtual-key code, pad buttons are
/// `VK_GAMEPAD_*` (0xC3 A ... 0xD2). Runs on VILoader's input thread, only while the game window is in front.
pub type ViKeyCallback = unsafe extern "C" fn(vk: u32, down: c_int, user: *mut c_void);

/// A pad's state, as XInput gives it (`XINPUT_GAMEPAD`).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ViPad {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

/// Error codes (negative); 0 is success.
pub const VI_OK: c_int = 0;
pub const VI_E_ARGS: c_int = -1;
pub const VI_E_FAILED: c_int = -2;
pub const VI_E_TAKEN: c_int = -3;
/// The call crashed (and its mod was turned off), or its mod is off already.
pub const VI_E_CRASHED: c_int = -4;

#[repr(C)]
pub struct ViApi {
    /// [`VI_API_VERSION`].
    pub version: u32,
    /// `size_of::<ViApi>()`; fields added later go at the end.
    pub size: u32,
    /// This mod's file name without extension (UTF-8).
    pub mod_name: *const c_char,
    /// NUL-terminated UTF-16 path of the mods folder (for the mod's own files).
    pub mods_dir: *const u16,
    /// The game module: the executable, or the module `viloader.ini` names.
    pub game_base: usize,
    pub game_size: usize,

    /// Writes "[mod] msg" to `mods\viloader.log`.
    pub log: unsafe extern "C" fn(api: *const ViApi, msg: *const c_char),
    /// Base and size of a loaded module (`name` NULL: the game). 0 on success.
    pub module_info: unsafe extern "C" fn(name: *const c_char, base: *mut usize, size: *mut usize) -> c_int,
    /// IDA-style pattern ("48 8B ?? 05") in [start, start+len) (`start` 0:
    /// the game). Unreadable pages are skipped. Address of the first match, or 0.
    pub find_pattern: unsafe extern "C" fn(start: usize, len: usize, pattern: *const c_char) -> usize,
    /// Copies memory without faulting: 0 on success, VI_E_FAILED if unreadable.
    pub read_memory: unsafe extern "C" fn(addr: usize, out: *mut c_void, len: usize) -> c_int,
    /// Writes at any protection and flushes the instruction cache. Overlaps
    /// with other mods' patches or hooks are logged as conflicts.
    pub write_memory: unsafe extern "C" fn(api: *const ViApi, addr: usize, data: *const c_void, len: usize) -> c_int,
    /// Hooks the function at `target`. `*original` is set, before the hook is
    /// live, to a pointer that calls the next hook down or the original.
    /// Any number of mods may hook the same function. Returns a hook id (> 0)
    /// for `unhook`, or an error code.
    pub hook: unsafe extern "C" fn(api: *const ViApi, target: usize, detour: *const c_void, original: *mut *const c_void) -> i64,
    /// Removes one hook; the other hooks on that function stay. 0 on success.
    pub unhook: unsafe extern "C" fn(id: i64) -> c_int,
    /// Shares a pointer (function table, data) under a name. VI_E_TAKEN if another mod has the name.
    pub publish: unsafe extern "C" fn(api: *const ViApi, name: *const c_char, ptr: *mut c_void) -> c_int,
    /// A pointer another mod published, or NULL.
    pub lookup: unsafe extern "C" fn(name: *const c_char) -> *mut c_void,
    /// Calls `cb` on every DXGI Present in the process. 0 on success.
    pub on_present: unsafe extern "C" fn(api: *const ViApi, cb: ViPresentCallback, user: *mut c_void) -> c_int,

    // ---- version 3
    /// Calls `f(a, b, c)` so that a crash in it does not end the game: the mod `f` belongs to is turned off
    /// (its callbacks stop, its hooks are removed) and VI_E_CRASHED returned. `ret` (may be NULL) gets the
    /// return value. Mods that run other mods' callbacks (like gta6's on_tick) call them through this.
    pub call_guarded: unsafe extern "C" fn(f: *const c_void, a: usize, b: usize, c: usize, ret: *mut usize) -> c_int,
    /// Calls `cb` for every key and pad button change while the game window is in front.
    pub on_key: unsafe extern "C" fn(api: *const ViApi, cb: ViKeyCallback, user: *mut c_void) -> c_int,
    /// 1 if the key (or `VK_GAMEPAD_*` button of pad 0) is down now, else 0.
    pub key_down: unsafe extern "C" fn(vk: u32) -> c_int,
    /// Pad `index` (0-3); VI_E_FAILED if it is not connected.
    pub pad_state: unsafe extern "C" fn(index: u32, out: *mut ViPad) -> c_int,
    /// Shows `text` in the corner of the screen for `seconds`.
    pub notify: unsafe extern "C" fn(api: *const ViApi, text: *const c_char, seconds: f32),
    /// The mod's own drawing over the game: `draw_begin`, rects and texts, `draw_end` shows them (until the next
    /// `draw_end`; an empty one clears). Coordinates are fractions of the game window (0..1, from its top left);
    /// `size` is the text's height as a fraction of the window's; colours are 0xAARRGGBB.
    pub draw_begin: unsafe extern "C" fn(api: *const ViApi),
    pub draw_rect: unsafe extern "C" fn(api: *const ViApi, x: f32, y: f32, w: f32, h: f32, argb: u32),
    pub draw_text: unsafe extern "C" fn(api: *const ViApi, x: f32, y: f32, size: f32, argb: u32, text: *const c_char),
    pub draw_end: unsafe extern "C" fn(api: *const ViApi),
    /// The game's main window (HWND), NULL before it exists.
    pub game_window: unsafe extern "C" fn() -> *mut c_void,

    // ---- version 4
    /// A setting from `mods\<mod name>.ini` (`key = value` lines): copies the value, NUL-terminated, into `out`
    /// and returns its length; VI_E_FAILED if the key is not set (or the file is missing), VI_E_ARGS if `out` is
    /// too small.
    pub config_get: unsafe extern "C" fn(api: *const ViApi, key: *const c_char, out: *mut c_char, len: usize) -> c_int,
    /// Every match of a pattern in [start, start+len) (start 0: the game), up to `max` into `out`; the number
    /// written.
    pub find_pattern_all: unsafe extern "C" fn(start: usize, len: usize, pattern: *const c_char, out: *mut usize, max: usize) -> usize,
    /// A line `width` (fraction of the window's height) thick, between `draw_begin` and `draw_end`.
    pub draw_line: unsafe extern "C" fn(api: *const ViApi, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, argb: u32),
    /// The mouse cursor over the game window, as fractions of it; VI_E_FAILED without a game window.
    pub cursor_pos: unsafe extern "C" fn(x: *mut f32, y: *mut f32) -> c_int,
}

// The table never changes after the loader makes it, and lives for the whole run.
unsafe impl Sync for ViApi {}
unsafe impl Send for ViApi {}

impl ViApi {
    /// True if this loader has everything a mod built against this crate uses.
    pub fn compatible(&self) -> bool {
        self.version >= VI_API_VERSION && self.size as usize >= size_of::<ViApi>()
    }

    /// Logs a Rust string (interior NULs cut it short).
    pub fn log_str(&self, msg: &str) {
        let mut bytes: Vec<u8> = msg.bytes().take_while(|&b| b != 0).collect();
        bytes.push(0);
        unsafe { (self.log)(self, bytes.as_ptr().cast()) }
    }

    /// Finds a pattern in the game.
    pub fn find(&self, pattern: &str) -> Option<usize> {
        let c = std::ffi::CString::new(pattern).ok()?;
        match unsafe { (self.find_pattern)(0, 0, c.as_ptr()) } {
            0 => None,
            at => Some(at),
        }
    }

    /// The target of a RIP-relative operand: `at` is the instruction, `offset`
    /// where its rel32 sits in it, `len` its length ("48 8B 05 <rel32>": 3, 7).
    pub fn rip_relative(&self, at: usize, offset: usize, len: usize) -> Option<usize> {
        let mut rel = [0u8; 4];
        (unsafe { (self.read_memory)(at + offset, rel.as_mut_ptr().cast(), 4) } == VI_OK)
            .then(|| (at + len).wrapping_add_signed(i32::from_le_bytes(rel) as isize))
    }
}
