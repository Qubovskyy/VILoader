//! VILoader: a universal mod loader for Windows x64 games.
//!
//! Put the DLL next to the game's executable under the name of a system DLL
//! the game loads (winmm.dll, version.dll, dinput8.dll, dsound.dll,
//! winhttp.dll, xinput1_3.dll, xinput1_4.dll); it passes that DLL through
//! (proxy.rs) and loads `mods\*.dll` and `mods\*.asi`. Or load it as an .asi
//! from another loader. Where and when it starts is set in `viloader.ini`
//! next to the executable (see README); without one it starts at the
//! executable's entry point, after all its static imports are loaded and
//! before any of its own code runs.

mod guard;
mod hooks;
mod input;
mod mods;
mod overlay;
mod present;
mod proxy;

use std::ffi::{CStr, CString, OsString, c_char, c_int, c_void};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use vi_modapi::{
    VI_API_VERSION, VI_E_ARGS, VI_E_CRASHED, VI_E_FAILED, VI_E_TAKEN, VI_OK, ViApi, ViKeyCallback, ViPad, ViPresentCallback,
};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HMODULE};
use windows_sys::Win32::System::Diagnostics::Debug::{FlushInstructionCache, ReadProcessMemory};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleA, GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD,
    PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleBaseNameW, GetModuleInformation, MODULEINFO};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetCurrentProcessId};

// ---------------------------------------------------------------- config

/// `viloader.ini` next to the executable: `key = value` lines, `;` comments.
#[derive(Debug, PartialEq)]
struct Config {
    /// Folder of mods, relative to the executable's folder.
    mods_dir: String,
    /// Folder of game APIs (mods other mods build on, like gta6), loaded before the mods.
    api_dir: String,
    /// Name prefix of the game module ("" = the executable itself).
    game_module: String,
    start: Start,
    /// The overlay (mod count, list of mods, mods' drawing and notifications).
    overlay: bool,
    /// The key that opens the list of mods.
    menu_key: u32,
}

#[derive(Debug, PartialEq)]
enum Start {
    /// At the executable's entry point (default).
    Entry,
    /// When a thread is given this name (SetThreadDescription).
    Thread(String),
    /// Right away, on a new thread.
    Now,
}

impl Config {
    fn parse(text: &str, exe_name: &str) -> Result<Config, String> {
        // Built-in profiles: Darner, Larp and Vodka (a Larp fork) map the game as <image>-*.dll and start
        // it on a thread named title-main.
        let layer = [("darner", "darner"), ("larp", "larp"), ("vodka", "larp")]
            .into_iter()
            .find(|(exe, _)| exe_name.eq_ignore_ascii_case(&format!("{exe}.exe")))
            .map(|(_, image)| image);
        let mut c = Config {
            mods_dir: "mods".into(),
            api_dir: "VILoader".into(),
            game_module: layer.map_or(String::new(), |n| format!("{n}-image-")),
            start: if layer.is_some() { Start::Thread("title-main".into()) } else { Start::Entry },
            overlay: true,
            menu_key: 0x76, // F7
        };
        for line in text.lines().map(|l| l.split([';', '#']).next().unwrap().trim()) {
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let (key, value) = line.split_once('=').ok_or_else(|| format!("viloader.ini: not key = value: {line}"))?;
            let value = value.trim().to_string();
            match key.trim().to_ascii_lowercase().as_str() {
                "mods_dir" => c.mods_dir = value,
                "api_dir" => c.api_dir = value,
                "game_module" => c.game_module = value,
                "start" => {
                    c.start = match value.split_once(':') {
                        _ if value.eq_ignore_ascii_case("entry") => Start::Entry,
                        _ if value.eq_ignore_ascii_case("now") => Start::Now,
                        Some((t, name)) if t.trim().eq_ignore_ascii_case("thread") => Start::Thread(name.trim().into()),
                        _ => return Err(format!("viloader.ini: start must be entry, now or thread:<name>, not {value}")),
                    }
                }
                "overlay" => {
                    c.overlay = match value.to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" => true,
                        "off" | "0" | "false" => false,
                        _ => return Err(format!("viloader.ini: overlay must be on or off, not {value}")),
                    }
                }
                "menu_key" => {
                    c.menu_key = input::parse_key(&value).ok_or_else(|| format!("viloader.ini: menu_key must be F1-F24 or 0x.., not {value}"))?
                }
                other => return Err(format!("viloader.ini: unknown key {other}")),
            }
        }
        Ok(c)
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

fn exe_path() -> PathBuf {
    module_path(std::ptr::null_mut())
}

fn module_path(module: HMODULE) -> PathBuf {
    let mut buf = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    PathBuf::from(OsString::from_wide(&buf[..len]))
}

fn mods_dir() -> PathBuf {
    let sub = CONFIG.get().map_or("mods", |c| c.mods_dir.as_str());
    exe_path().parent().unwrap_or(Path::new(".")).join(sub)
}

fn api_dir() -> PathBuf {
    let sub = CONFIG.get().map_or("VILoader", |c| c.api_dir.as_str());
    exe_path().parent().unwrap_or(Path::new(".")).join(sub)
}

// ---------------------------------------------------------------- start-up

#[cfg(not(feature = "embedded"))]
#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, reserved: *mut c_void) -> i32 {
    dll_main(module, reason, reserved)
}

/// A mod built into the same DLL as VILoader (feature `embedded`): its `vi_mod_init` and `vi_mod_ready`.
pub struct Builtin {
    pub name: &'static str,
    pub game_api: bool,
    pub init: unsafe extern "C" fn(*const ViApi) -> c_int,
    pub ready: Option<unsafe extern "C" fn(*const ViApi)>,
}

static BUILTINS: OnceLock<&'static [Builtin]> = OnceLock::new();

/// With these, VILoader starts only them (game APIs first, as listed), not the DLLs of its folders. Call before
/// `dll_main`.
pub fn set_builtins(mods: &'static [Builtin]) {
    let _ = BUILTINS.set(mods);
}

/// VILoader's start-up, for a DLL that links it in (feature `embedded`) and has its own DllMain.
pub fn dll_main(module: HMODULE, reason: u32, reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        let stem = module_path(module).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let proxied = proxy::init(&stem);
        // Several copies (winmm.dll and version.dll both VILoader): only the first loads mods.
        let name: Vec<u16> = format!("Local\\VILoader.{}", unsafe { GetCurrentProcessId() }).encode_utf16().chain([0]).collect();
        let first = !unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) }.is_null()
            && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS;
        if first {
            schedule(proxied, !reserved.is_null());
        }
    }
    1
}

fn schedule(proxied: Result<Option<&'static str>, String>, static_load: bool) {
    let exe = exe_path();
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let ini = exe.with_file_name("viloader.ini");
    let config = match std::fs::read_to_string(&ini) {
        Ok(text) => Config::parse(&text, &exe_name),
        Err(_) => Config::parse("", &exe_name),
    };
    let config = match config {
        Ok(c) => CONFIG.get_or_init(|| c),
        Err(e) => {
            CONFIG.get_or_init(|| Config::parse("", &exe_name).unwrap());
            log(&format!("VILoader: {e}; no mods loaded"));
            return;
        }
    };
    match proxied {
        Ok(Some(dll)) => log(&format!("VILoader {} in {exe_name}, standing in for {dll}.dll", env!("CARGO_PKG_VERSION"))),
        Ok(None) => log(&format!("VILoader {} in {exe_name}", env!("CARGO_PKG_VERSION"))),
        Err(e) => log(&format!("VILoader: {e}")),
    }
    // Loaded late, the entry point has run; a layer's title thread starts after its own start-up (Larp loads
    // winmm.dll dynamically, before the title's image), so that one is still waited for.
    let start = if static_load || matches!(config.start, Start::Thread(_)) { &config.start } else { &Start::Now };
    let armed = match start {
        Start::Now => std::thread::Builder::new().name("viloader".into()).spawn(start_once).map(drop).map_err(|e| e.to_string()),
        Start::Entry => unsafe { hook_entry() },
        Start::Thread(name) => unsafe { hook_thread_name(name) },
    };
    if let Err(e) = armed {
        log(&format!("VILoader: cannot arm the start ({start:?}): {e}; no mods loaded"));
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);

fn start_once() {
    if !STARTED.swap(true, Ordering::SeqCst) {
        start();
    }
}

static ENTRY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

unsafe fn hook_entry() -> Result<(), String> {
    let exe = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let pe = exe + unsafe { *((exe + 0x3c) as *const u32) } as usize;
    let entry_rva = unsafe { *((pe + 24 + 16) as *const u32) } as usize;
    if entry_rva == 0 {
        return Err("the executable has no entry point".into());
    }
    unsafe { hooks::hook(exe + entry_rva, on_entry as *const () as usize, "viloader", ENTRY_ORIGINAL.as_ptr()) }.map(drop)
}

unsafe extern "system" fn on_entry(peb: *mut c_void) -> u32 {
    start_once();
    let original: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(ENTRY_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(peb) }
}

static THREAD_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static THREAD_NAME: OnceLock<Vec<u16>> = OnceLock::new();

unsafe fn hook_thread_name(name: &str) -> Result<(), String> {
    THREAD_NAME.get_or_init(|| name.encode_utf16().chain([0]).collect());
    let kernelbase = unsafe { GetModuleHandleW(wide("kernelbase.dll").as_ptr()) };
    let target = unsafe { GetProcAddress(kernelbase, c"SetThreadDescription".as_ptr().cast()) }
        .ok_or("kernelbase has no SetThreadDescription")?;
    unsafe { hooks::hook(target as usize, on_thread_named as *const () as usize, "viloader", THREAD_ORIGINAL.as_ptr()) }.map(drop)
}

/// Rust's std (Darner) and many engines name a thread from inside it, before
/// running its body: starting here runs before that thread's code.
unsafe extern "system" fn on_thread_named(thread: HANDLE, name: *const u16) -> i32 {
    let original: unsafe extern "system" fn(HANDLE, *const u16) -> i32 = unsafe { std::mem::transmute(THREAD_ORIGINAL.load(Ordering::Acquire)) };
    let result = unsafe { original(thread, name) };
    if !name.is_null() && unsafe { wide_eq(name, THREAD_NAME.get().unwrap()) } {
        start_once();
    }
    result
}

static GAME: OnceLock<(usize, usize)> = OnceLock::new();

fn start() {
    let prefix = CONFIG.get().map_or("", |c| c.game_module.as_str());
    let Some((base, size)) = game_module(prefix) else {
        return log(&format!("VILoader: no loaded module named {prefix}*; no mods loaded"));
    };
    GAME.get_or_init(|| (base, size));
    log(&format!("VILoader: game module at {base:#x} ({size:#x} bytes)"));
    match BUILTINS.get() {
        Some(builtins) => load_builtins(builtins),
        None => load_all(&api_dir(), &mods_dir()),
    }
    log(&format!("VILoader: {}", mods::summary()));
    let (key, show) = CONFIG.get().map_or((0x76, true), |c| (c.menu_key, c.overlay));
    overlay::start(key, show);
}

fn game_module(prefix: &str) -> Option<(usize, usize)> {
    let process = unsafe { GetCurrentProcess() };
    let module_size = |m: HMODULE| {
        let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
        (unsafe { GetModuleInformation(process, m, &mut info, size_of::<MODULEINFO>() as u32) } != 0)
            .then(|| (info.lpBaseOfDll as usize, info.SizeOfImage as usize))
    };
    if prefix.is_empty() {
        return module_size(unsafe { GetModuleHandleW(std::ptr::null()) });
    }
    let mut modules = vec![std::ptr::null_mut(); 2048];
    let mut needed = 0u32;
    let bytes = (modules.len() * size_of::<HMODULE>()) as u32;
    if unsafe { EnumProcessModules(process, modules.as_mut_ptr(), bytes, &mut needed) } == 0 {
        return None;
    }
    modules.truncate((needed as usize / size_of::<HMODULE>()).min(modules.len()));
    let prefix = prefix.to_ascii_lowercase();
    // The layer's title DLLs share the prefix: the game is the biggest.
    modules
        .into_iter()
        .filter_map(|m| {
            let mut name = [0u16; 260];
            let len = unsafe { GetModuleBaseNameW(process, m, name.as_mut_ptr(), name.len() as u32) } as usize;
            String::from_utf16_lossy(&name[..len]).to_ascii_lowercase().starts_with(&prefix).then(|| module_size(m)).flatten()
        })
        .max_by_key(|&(_, size)| size)
}

/// The game APIs, then the mods; each one's `vi_mod_ready` once all are initialised.
fn load_all(apis: &Path, mods: &Path) {
    let mut ready = Vec::new();
    load_dir(apis, true, &mut ready);
    load_dir(mods, false, &mut ready);
    for (api, r) in ready {
        let _ = unsafe { guard::call_mod(r, api as *const ViApi as usize, 0, 0) };
    }
}

fn load_builtins(builtins: &[Builtin]) {
    let mut ready = Vec::new();
    for b in builtins.iter().filter(|b| b.game_api).chain(builtins.iter().filter(|b| !b.game_api)) {
        let dir = if b.game_api { api_dir() } else { mods_dir() };
        mods::add(mods::Mod {
            name: b.name.into(),
            file: "(built in)".into(),
            base: 0,
            size: 0,
            api: true,
            game_api: b.game_api,
            status: mods::Status::Running,
        });
        let api: &'static ViApi = Box::leak(Box::new(make_api(b.name, &dir)));
        match unsafe { guard::call_mod(b.init as *const c_void, api as *const ViApi as usize, 0, 0) } {
            Ok(r) if r as c_int == 0 => {
                log(&format!("[{}] loaded (built in)", b.name));
                if let Some(r) = b.ready {
                    ready.push((api, r as *const c_void));
                }
            }
            Ok(r) => {
                log(&format!("[{}] vi_mod_init failed ({})", b.name, r as c_int));
                mods::set_status(b.name, mods::Status::InitFailed(r as c_int));
            }
            Err(()) => {}
        }
    }
    for (api, r) in ready {
        let _ = unsafe { guard::call_mod(r, api as *const ViApi as usize, 0, 0) };
    }
}

fn load_dir(dir: &Path, game_api: bool, ready: &mut Vec<(&'static ViApi, *const c_void)>) {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll") || x.eq_ignore_ascii_case("asi")))
            .collect(),
        Err(_) if game_api => return, // no game APIs: fine
        Err(e) => return log(&format!("VILoader: no mods folder at {}: {e}", dir.display())),
    };
    files.sort_by_key(|p| p.file_name().map(|n| n.to_ascii_lowercase())); // load order: file name
    for path in files {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let module = unsafe {
            LoadLibraryExW(wide_os(path.as_os_str()).as_ptr(), std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)
        };
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut m = mods::Mod { name: name.clone(), file, base: 0, size: 0, api: false, game_api, status: mods::Status::Running };
        if module.is_null() {
            let e = std::io::Error::last_os_error();
            log(&format!("[{name}] cannot load: {e}"));
            m.status = mods::Status::LoadFailed(e.to_string());
            mods::add(m);
            continue;
        }
        let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
        if unsafe { GetModuleInformation(GetCurrentProcess(), module, &mut info, size_of::<MODULEINFO>() as u32) } != 0 {
            (m.base, m.size) = (info.lpBaseOfDll as usize, info.SizeOfImage as usize);
        }
        let Some(init) = (unsafe { GetProcAddress(module, c"vi_mod_init".as_ptr().cast()) }) else {
            log(&format!("[{name}] loaded (plain DLL/ASI, no vi_mod_init)"));
            mods::add(m);
            continue;
        };
        m.api = true;
        mods::add(m);
        let api: &'static ViApi = Box::leak(Box::new(make_api(&name, dir)));
        match unsafe { guard::call_mod(init as *const c_void, api as *const ViApi as usize, 0, 0) } {
            Ok(r) if r as c_int == 0 => {
                log(&format!("[{name}] loaded"));
                if let Some(r) = unsafe { GetProcAddress(module, c"vi_mod_ready".as_ptr().cast()) } {
                    ready.push((api, r as *const c_void));
                }
            }
            Ok(r) => {
                log(&format!("[{name}] vi_mod_init failed ({})", r as c_int));
                mods::set_status(&name, mods::Status::InitFailed(r as c_int));
            }
            Err(()) => {} // the guard logged it and turned the mod off
        }
    }
}

// ---------------------------------------------------------------- the API

/// `dir`: where the mod's own files are (its ini; for a game API, its data).
fn make_api(mod_name: &str, dir: &Path) -> ViApi {
    let (game_base, game_size) = GAME.get().copied().unwrap_or_default();
    ViApi {
        version: VI_API_VERSION,
        size: size_of::<ViApi>() as u32,
        mod_name: CString::new(mod_name.replace('\0', "")).unwrap().into_raw(),
        mods_dir: wide_os(dir.as_os_str()).leak().as_ptr(),
        game_base,
        game_size,
        log: api_log,
        module_info: api_module_info,
        find_pattern: api_find_pattern,
        read_memory: api_read_memory,
        write_memory: api_write_memory,
        hook: api_hook,
        unhook: api_unhook,
        publish: api_publish,
        lookup: api_lookup,
        on_present: api_on_present,
        call_guarded: api_call_guarded,
        on_key: api_on_key,
        key_down: api_key_down,
        pad_state: api_pad_state,
        notify: api_notify,
        draw_begin: api_draw_begin,
        draw_rect: api_draw_rect,
        draw_text: api_draw_text,
        draw_end: api_draw_end,
        game_window: api_game_window,
        config_get: api_config_get,
        find_pattern_all: api_find_pattern_all,
        draw_line: api_draw_line,
        cursor_pos: api_cursor_pos,
    }
}

unsafe fn owner(api: *const ViApi) -> String {
    if api.is_null() {
        return "?".into();
    }
    unsafe { CStr::from_ptr((*api).mod_name) }.to_string_lossy().into_owned()
}

unsafe fn text<'a>(s: *const c_char) -> Option<std::borrow::Cow<'a, str>> {
    (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy())
}

unsafe extern "C" fn api_log(api: *const ViApi, msg: *const c_char) {
    if let Some(msg) = unsafe { text(msg) } {
        log(&format!("[{}] {msg}", unsafe { owner(api) }));
    }
}

unsafe extern "C" fn api_module_info(name: *const c_char, base: *mut usize, size: *mut usize) -> c_int {
    let found = if name.is_null() {
        GAME.get().copied()
    } else {
        let m = unsafe { GetModuleHandleA(name.cast()) };
        let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
        (!m.is_null() && unsafe { GetModuleInformation(GetCurrentProcess(), m, &mut info, size_of::<MODULEINFO>() as u32) } != 0)
            .then(|| (info.lpBaseOfDll as usize, info.SizeOfImage as usize))
    };
    let Some((b, s)) = found else { return VI_E_FAILED };
    unsafe {
        if !base.is_null() {
            *base = b;
        }
        if !size.is_null() {
            *size = s;
        }
    }
    VI_OK
}

unsafe extern "C" fn api_find_pattern(start: usize, len: usize, pattern: *const c_char) -> usize {
    let (start, len) = if start == 0 { GAME.get().copied().unwrap_or_default() } else { (start, len) };
    let Some(pattern) = (unsafe { text(pattern) }).and_then(|p| parse_pattern(&p)) else { return 0 };
    if start == 0 {
        return 0;
    }
    unsafe { find_in_readable(start, len, &pattern) }.unwrap_or(0)
}

unsafe extern "C" fn api_find_pattern_all(start: usize, len: usize, pattern: *const c_char, out: *mut usize, max: usize) -> usize {
    let (start, len) = if start == 0 { GAME.get().copied().unwrap_or_default() } else { (start, len) };
    let Some(pattern) = (unsafe { text(pattern) }).and_then(|p| parse_pattern(&p)) else { return 0 };
    if start == 0 || out.is_null() {
        return 0;
    }
    let (end, mut at, mut n) = (start + len, start, 0);
    while n < max && at < end {
        let Some(found) = (unsafe { find_in_readable(at, end - at, &pattern) }) else { break };
        unsafe { *out.add(n) = found };
        n += 1;
        at = found + 1;
    }
    n
}

unsafe extern "C" fn api_read_memory(addr: usize, out: *mut c_void, len: usize) -> c_int {
    if out.is_null() {
        return VI_E_ARGS;
    }
    let mut done = 0;
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), addr as *const c_void, out, len, &mut done) } != 0;
    if ok && done == len { VI_OK } else { VI_E_FAILED }
}

unsafe extern "C" fn api_write_memory(api: *const ViApi, addr: usize, data: *const c_void, len: usize) -> c_int {
    if addr == 0 || data.is_null() {
        return VI_E_ARGS;
    }
    let who = unsafe { owner(api) };
    for c in hooks::claim_write(addr, len, &who) {
        log(&format!("[{who}] CONFLICT: writes {len} bytes at {addr:#x} over {c}"));
    }
    unsafe { write_memory(addr, data.cast(), len) }
}

unsafe fn write_memory(addr: usize, data: *const u8, len: usize) -> c_int {
    let mut old = 0;
    if unsafe { VirtualProtect(addr as *const c_void, len, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return VI_E_FAILED;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(data, addr as *mut u8, len);
        VirtualProtect(addr as *const c_void, len, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), addr as *const c_void, len);
    }
    VI_OK
}

unsafe extern "C" fn api_hook(api: *const ViApi, target: usize, detour: *const c_void, original: *mut *const c_void) -> i64 {
    if target == 0 || detour.is_null() || original.is_null() {
        return VI_E_ARGS as i64;
    }
    let who = unsafe { owner(api) };
    match unsafe { hooks::hook(target, detour as usize, &who, original.cast()) } {
        Ok((id, conflicts)) => {
            for c in conflicts {
                log(&format!("[{who}] CONFLICT: hook at {target:#x} over {c}"));
            }
            id
        }
        Err(e) => {
            log(&format!("[{who}] hook at {target:#x} failed: {e}"));
            VI_E_FAILED as i64
        }
    }
}

unsafe extern "C" fn api_unhook(id: i64) -> c_int {
    if hooks::unhook(id) { VI_OK } else { VI_E_ARGS }
}

static REGISTRY: Mutex<Vec<(String, String, usize)>> = Mutex::new(Vec::new()); // (name, owner, ptr)

unsafe extern "C" fn api_publish(api: *const ViApi, name: *const c_char, ptr: *mut c_void) -> c_int {
    let Some(name) = (unsafe { text(name) }) else { return VI_E_ARGS };
    let who = unsafe { owner(api) };
    let mut reg = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, other, _)) = reg.iter().find(|(n, _, _)| *n == name) {
        log(&format!("[{who}] CONFLICT: {name} is already published by {other}"));
        return VI_E_TAKEN;
    }
    reg.push((name.into_owned(), who, ptr as usize));
    VI_OK
}

unsafe extern "C" fn api_lookup(name: *const c_char) -> *mut c_void {
    let Some(name) = (unsafe { text(name) }) else { return std::ptr::null_mut() };
    let reg = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    reg.iter().find(|(n, _, _)| *n == name).map_or(std::ptr::null_mut(), |(_, _, p)| *p as *mut c_void)
}

unsafe extern "C" fn api_on_present(api: *const ViApi, cb: ViPresentCallback, user: *mut c_void) -> c_int {
    match present::subscribe(cb, user) {
        Ok(()) => VI_OK,
        Err(e) => {
            log(&format!("[{}] on_present unavailable: {e}", unsafe { owner(api) }));
            VI_E_FAILED
        }
    }
}

unsafe extern "C" fn api_call_guarded(f: *const c_void, a: usize, b: usize, c: usize, ret: *mut usize) -> c_int {
    if f.is_null() {
        return VI_E_ARGS;
    }
    match unsafe { guard::call_mod(f, a, b, c) } {
        Ok(r) => {
            if !ret.is_null() {
                unsafe { *ret = r };
            }
            VI_OK
        }
        Err(()) => VI_E_CRASHED,
    }
}

unsafe extern "C" fn api_on_key(_api: *const ViApi, cb: ViKeyCallback, user: *mut c_void) -> c_int {
    input::subscribe(cb, user);
    VI_OK
}

unsafe extern "C" fn api_key_down(vk: u32) -> c_int {
    input::key_down(vk) as c_int
}

unsafe extern "C" fn api_pad_state(index: u32, out: *mut ViPad) -> c_int {
    match (input::pad(index), out.is_null()) {
        (_, true) => VI_E_ARGS,
        (Some(p), false) => {
            unsafe { *out = p };
            VI_OK
        }
        (None, false) => VI_E_FAILED,
    }
}

unsafe extern "C" fn api_notify(api: *const ViApi, msg: *const c_char, seconds: f32) {
    if let Some(msg) = unsafe { text(msg) } {
        overlay::notify(&format!("{}: {msg}", unsafe { owner(api) }), seconds);
    }
}

unsafe extern "C" fn api_draw_begin(api: *const ViApi) {
    overlay::begin(&unsafe { owner(api) });
}

unsafe extern "C" fn api_draw_rect(api: *const ViApi, x: f32, y: f32, w: f32, h: f32, argb: u32) {
    overlay::push(&unsafe { owner(api) }, overlay::Cmd::Rect { x, y, w, h, argb });
}

unsafe extern "C" fn api_draw_text(api: *const ViApi, x: f32, y: f32, size: f32, argb: u32, msg: *const c_char) {
    if let Some(msg) = unsafe { text(msg) } {
        overlay::push(&unsafe { owner(api) }, overlay::Cmd::Text { x, y, size, argb, text: msg.into_owned() });
    }
}

unsafe extern "C" fn api_draw_end(api: *const ViApi) {
    overlay::end(&unsafe { owner(api) });
}

/// `key = value` from a mod's ini text (`;`/`#` comments, sections ignored).
fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(|l| l.split([';', '#']).next().unwrap_or("").trim())
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
}

unsafe extern "C" fn api_config_get(api: *const ViApi, key: *const c_char, out: *mut c_char, len: usize) -> c_int {
    let (Some(key), false) = (unsafe { text(key) }, out.is_null()) else { return VI_E_ARGS };
    let dir = unsafe { wide_str((*api).mods_dir) };
    let file = Path::new(&dir).join(format!("{}.ini", unsafe { owner(api) }));
    let Some(value) = std::fs::read_to_string(file).ok().and_then(|t| ini_value(&t, &key)) else { return VI_E_FAILED };
    if value.len() + 1 > len {
        return VI_E_ARGS;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), out.cast(), value.len());
        *out.add(value.len()) = 0;
    }
    value.len() as c_int
}

unsafe extern "C" fn api_draw_line(api: *const ViApi, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, argb: u32) {
    overlay::push(&unsafe { owner(api) }, overlay::Cmd::Line { x0, y0, x1, y1, width, argb });
}

unsafe extern "C" fn api_cursor_pos(x: *mut f32, y: *mut f32) -> c_int {
    let game = overlay::GAME_WINDOW.load(Ordering::Relaxed) as windows_sys::Win32::Foundation::HWND;
    if game.is_null() || x.is_null() || y.is_null() {
        return VI_E_FAILED;
    }
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
    let mut p = POINT { x: 0, y: 0 };
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetCursorPos(&mut p) } == 0 || unsafe { ScreenToClient(game, &mut p) } == 0 || unsafe { GetClientRect(game, &mut r) } == 0 || r.right <= 0 || r.bottom <= 0 {
        return VI_E_FAILED;
    }
    unsafe {
        *x = p.x as f32 / r.right as f32;
        *y = p.y as f32 / r.bottom as f32;
    }
    VI_OK
}

unsafe extern "C" fn api_game_window() -> *mut c_void {
    overlay::GAME_WINDOW.load(Ordering::Relaxed) as *mut c_void
}

// ---------------------------------------------------------------- helpers

/// `"48 8B ?? 05"` -> bytes with `None` as wildcards. `?` and `??` both work.
pub fn parse_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    let bytes: Option<Vec<_>> = text
        .split_whitespace()
        .map(|t| match t {
            "?" | "??" => Some(None),
            _ if t.len() == 2 => u8::from_str_radix(t, 16).ok().map(Some),
            _ => None,
        })
        .collect();
    bytes.filter(|b| b.iter().any(Option::is_some))
}

pub fn find(haystack: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if pattern.len() > haystack.len() {
        return None;
    }
    haystack.windows(pattern.len()).position(|w| w.iter().zip(pattern).all(|(b, p)| p.is_none_or(|p| p == *b)))
}

/// Scans the readable regions of [start, start+len): images can have
/// sections with no read access that would fault.
/// shortcut: a match spanning two regions is missed; fine for code patterns inside one section.
unsafe fn find_in_readable(start: usize, len: usize, pattern: &[Option<u8>]) -> Option<usize> {
    const READABLE: u32 =
        PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    let end = start.saturating_add(len);
    let mut at = start;
    while at < end {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(at as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            return None;
        }
        let region_end = (info.BaseAddress as usize + info.RegionSize).min(end);
        if info.State == MEM_COMMIT && info.Protect & READABLE != 0 && info.Protect & PAGE_GUARD == 0 {
            let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, region_end - at) };
            if let Some(i) = find(bytes, pattern) {
                return Some(at + i);
            }
        }
        at = region_end;
    }
    None
}

static LOG: Mutex<Option<File>> = Mutex::new(None);

fn log(line: &str) {
    let mut file = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if file.is_none() {
        let dir = mods_dir();
        let _ = std::fs::create_dir_all(&dir);
        *file = OpenOptions::new().create(true).write(true).truncate(true).open(dir.join("viloader.log")).ok();
    }
    if let Some(f) = file.as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

/// A NUL-terminated UTF-16 string.
unsafe fn wide_str(p: *const u16) -> OsString {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    OsString::from_wide(unsafe { std::slice::from_raw_parts(p, n) })
}

/// What another mod published, by name (for the menu).
pub(crate) fn published_by(owner: &str) -> Vec<String> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(_, o, _)| o == owner).map(|(n, _, _)| n.clone()).collect()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn wide_os(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// `p` (NUL-terminated) equals `s` (NUL-terminated).
unsafe fn wide_eq(p: *const u16, s: &[u16]) -> bool {
    s.iter().enumerate().all(|(i, c)| unsafe { *p.add(i) } == *c)
}

#[cfg(test)]
mod tests;
