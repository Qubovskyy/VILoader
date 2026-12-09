//! The game's own stores, read for mods (API version 3): every model it knows, its file system (mounts and the
//! files in them, inside the .rpf archives too) and the vehicle spawn its cheats call.
//!
//! - Models: the archetype key store `lookup(key)` searches (MODEL_STORE): buckets of 0x58 bytes, each with a
//!   count at +4 and its 64-bit keys at +8, and a sorted `{key, value}` array at +0x48 with a u16 count at +0x50.
//! - Files: `get_device(path, read_only)` (GET_DEVICE) gives the device a path is mounted on; its vtable has
//!   FindFileBegin/Next/End at slots 36-38 (as the game's local device: FindFirstFileW, FindNextFileW, FindClose)
//!   and OpenBulk/ReadBulk/CloseBulk at +0x30/+0x60/+0x90 (as the game reads `_content.txt` with). A find record is
//!   0x118 bytes: the name (256), the size at +0x100, the time at +0x108, attributes at +0x110. The mounts are a
//!   table of 0x20-byte rows (MOUNTS): the prefix at +0, its length (u16) at +0xA.
//! - Vehicles: the cheat dispatcher's table; nine handlers are `sub rsp, 28h; mov rcx, <key>; call <spawn>`.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;

use vi_modapi::{VI_E_ARGS, VI_E_CRASHED, VI_E_FAILED, ViApi};

pub const MODEL_STORE: &str =
    "56 57 55 53 48 85 C9 74 ?? 44 8B 15 ?? ?? ?? ?? 4D 85 D2 74 ?? 49 89 D1 48 89 C8 31 D2 49 F7 F2 4C 8D 15 ?? ?? ?? ?? 48 6B D2 58";
pub const GET_DEVICE: &str =
    "56 57 53 48 83 EC 30 89 D3 48 89 CE E8 ?? ?? ?? ?? 8A 0E 48 83 F8 0F BA 0F 00 00 00 48 0F 42 D0 80 F9 3A";
/// From +0x10 of the mount lookup: `lea rcx, [lock]; ...; movsxd r15, [count]; ...; mov r14, [table]`.
pub const MOUNTS: &str =
    "48 89 CE 48 8D 0D ?? ?? ?? ?? 41 89 D4 E8 ?? ?? ?? ?? 4C 63 3D ?? ?? ?? ?? 4D 85 FF 0F 8E ?? ?? ?? ?? 4C 8B 35 ?? ?? ?? ??";
pub const CHEAT_DISPATCH: &str =
    "8B 01 48 8D 48 F0 48 83 F9 03 73 0C 48 8D 0D ?? ?? ?? ?? 80 34 08 01 C3 48 8D 0D ?? ?? ?? ?? 48 FF 24 C1";

#[derive(Default)]
pub struct World {
    /// Bucket count, first bucket.
    models: Option<(usize, usize)>,
    get_device: usize,
    /// Row count (i32), table pointer.
    mounts: Option<(usize, usize)>,
    spawn: usize,
    cheat_keys: Vec<u64>,
}

pub static WORLD: OnceLock<World> = OnceLock::new();

unsafe extern "C" {
    fn gta6_guarded_call(f: usize, a: *const u64, ret: *mut u64) -> u32;
    fn gta6_guarded_read(dst: *mut c_void, src: usize, len: usize) -> u32;
}

fn call(f: usize, a: [u64; 6]) -> Option<u64> {
    let mut r = 0;
    (f != 0 && unsafe { gta6_guarded_call(f, a.as_ptr(), &mut r) } == 0).then_some(r)
}

fn read<T: Copy + Default>(at: usize) -> Option<T> {
    let mut v = T::default();
    (at != 0 && unsafe { gta6_guarded_read(&mut v as *mut T as *mut c_void, at, size_of::<T>()) } == 0).then_some(v)
}

pub fn find(api: &ViApi) -> String {
    let mut w = World::default();
    let mut missing = Vec::new();
    match api.find(MODEL_STORE) {
        Some(at) => w.models = api.rip_relative(at + 9, 3, 7).zip(api.rip_relative(at + 0x20, 3, 7).map(|y| y + 8)),
        None => missing.push("models"),
    }
    match api.find(GET_DEVICE) {
        Some(at) => w.get_device = at,
        None => missing.push("files"),
    }
    match api.find(MOUNTS) {
        Some(at) => w.mounts = api.rip_relative(at + 0x12, 3, 7).zip(api.rip_relative(at + 0x22, 3, 7)),
        None => missing.push("mounts"),
    }
    match find_spawn(api) {
        Some((spawn, keys)) => (w.spawn, w.cheat_keys) = (spawn, keys),
        None => missing.push("vehicle spawn"),
    }
    let _ = WORLD.set(w);
    if missing.is_empty() { "models, files, mounts and vehicle spawn found".into() } else { format!("not found: {}", missing.join(", ")) }
}

fn find_spawn(api: &ViApi) -> Option<(usize, Vec<u64>)> {
    let table = api.rip_relative(api.find(CHEAT_DISPATCH)? + 24, 3, 7)?;
    let (lo, hi) = (api.game_base, api.game_base + api.game_size);
    let mut spawn = 0;
    let mut keys = Vec::new();
    for i in 0..16 {
        let Some(h) = read::<usize>(table + i * 8).filter(|h| (lo..hi).contains(h)) else { continue };
        let Some(code) = read::<[u8; 19]>(h) else { continue };
        if code[..6] != [0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9] || code[14] != 0xE8 {
            continue;
        }
        let to = (h + 19).wrapping_add_signed(i32::from_le_bytes(code[15..19].try_into().unwrap()) as isize);
        if spawn != 0 && spawn != to {
            return None;
        }
        spawn = to;
        let key = u64::from_le_bytes(code[6..14].try_into().unwrap());
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    (keys.len() >= 2 && (lo..hi).contains(&spawn)).then_some((spawn, keys))
}

fn world() -> Option<&'static World> {
    WORLD.get()
}

/// Every model key the game knows (archetypes: peds, vehicles, objects...), no repeats.
pub fn model_keys() -> Vec<u64> {
    world().and_then(|w| w.models).map_or(Vec::new(), |(count_at, first)| keys_in(count_at, first))
}

/// The keys of the store whose bucket count is at `count_at` and first bucket at `first`.
pub fn keys_in(count_at: usize, first: usize) -> Vec<u64> {
    let buckets = read::<u32>(count_at).unwrap_or(0).min(1 << 16) as usize;
    let mut out = Vec::new();
    for b in 0..buckets {
        let at = first + b * 0x58;
        let n = read::<u32>(at + 4).unwrap_or(0).min(1 << 20) as usize;
        if let Some(keys) = read::<usize>(at + 8) {
            let mut v = vec![0u64; n];
            if n > 0 && unsafe { gta6_guarded_read(v.as_mut_ptr().cast(), keys, n * 8) } == 0 {
                out.extend(v);
            }
        }
        let m = read::<u16>(at + 0x50).unwrap_or(0) as usize;
        if let Some(pairs) = read::<usize>(at + 0x48) {
            let mut v = vec![0u64; m * 2];
            if m > 0 && unsafe { gta6_guarded_read(v.as_mut_ptr().cast(), pairs, m * 16) } == 0 {
                out.extend(v.chunks(2).map(|p| p[0]));
            }
        }
    }
    out.retain(|&k| k != 0);
    out.sort_unstable();
    out.dedup();
    out
}

pub unsafe extern "C" fn api_models(out: *mut u64, max: c_int) -> c_int {
    let keys = model_keys();
    if !out.is_null() && max > 0 {
        let n = keys.len().min(max as usize);
        unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
    }
    keys.len() as c_int
}

/// The mount prefixes ("common:/", "platform:/"...).
pub fn mounts() -> Vec<String> {
    let Some((count_at, table_at)) = world().and_then(|w| w.mounts) else { return Vec::new() };
    let n = read::<i32>(count_at).unwrap_or(0).clamp(0, 512) as usize;
    let Some(table) = read::<usize>(table_at) else { return Vec::new() };
    let mut out = Vec::new();
    for i in 0..n {
        let row = table + i * 0x20;
        let (Some(name), Some(len)) = (read::<usize>(row), read::<u16>(row + 0xA)) else { continue };
        let mut buf = vec![0u8; len.min(255) as usize];
        if unsafe { gta6_guarded_read(buf.as_mut_ptr().cast(), name, buf.len()) } == 0 {
            let s = String::from_utf8_lossy(&buf).into_owned();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// Writes the mount prefixes into `out` (`size` bytes) one after another, each ending with a 0; their count.
pub unsafe extern "C" fn api_mounts(out: *mut c_char, size: c_int) -> c_int {
    let all = mounts();
    if !out.is_null() && size > 0 {
        let mut bytes = Vec::new();
        for m in &all {
            if bytes.len() + m.len() + 2 > size as usize {
                break;
            }
            bytes.extend(m.as_bytes());
            bytes.push(0);
        }
        bytes.push(0);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), bytes.len()) };
    }
    all.len() as c_int
}

pub type FileCallback = unsafe extern "C" fn(user: *mut c_void, name: *const c_char, size: u64, attributes: u32);

fn device(path: &CStr) -> Option<usize> {
    let get = world()?.get_device;
    call(get, [path.as_ptr() as u64, 1, 0, 0, 0, 0]).map(|d| d as usize).filter(|&d| d != 0)
}

fn slot(dev: usize, offset: usize) -> Option<usize> {
    read::<usize>(read::<usize>(dev)? + offset)
}

/// `cb` for every file the game's device lists under `path` ("common:/data"): inside an archive the names are
/// paths. The count, or VI_E_FAILED (no device), VI_E_CRASHED.
pub unsafe extern "C" fn api_list_files(path: *const c_char, cb: FileCallback, user: *mut c_void) -> c_int {
    if path.is_null() {
        return VI_E_ARGS;
    }
    let path = unsafe { CStr::from_ptr(path) };
    let Some(dev) = device(path) else { return VI_E_FAILED };
    let (Some(begin), Some(next), Some(end)) = (slot(dev, 36 * 8), slot(dev, 37 * 8), slot(dev, 38 * 8)) else {
        return VI_E_FAILED;
    };
    let mut data = [0u8; 0x200];
    let rec = data.as_mut_ptr() as u64;
    let Some(handle) = call(begin, [dev as u64, path.as_ptr() as u64, rec, 0, 0, 0]) else { return VI_E_CRASHED };
    if handle == u64::MAX {
        return 0;
    }
    let mut n = 0;
    loop {
        data[255] = 0;
        let size = u64::from_le_bytes(data[0x100..0x108].try_into().unwrap());
        let attributes = u32::from_le_bytes(data[0x110..0x114].try_into().unwrap());
        unsafe { cb(user, data.as_ptr().cast(), size, attributes) };
        n += 1;
        match call(next, [dev as u64, handle, rec, 0, 0, 0]) {
            Some(more) if more as u8 != 0 && n < 1 << 20 => {}
            Some(_) => break,
            None => return VI_E_CRASHED,
        }
    }
    let _ = call(end, [dev as u64, handle, 0, 0, 0, 0]);
    n
}

/// Reads a whole file through the game's device into `buf` if `max` is enough; `*size` gets its size (as the
/// device gives it: a resource may come compressed). 0, VI_E_FAILED (no such file), VI_E_ARGS (buffer too small,
/// `*size` set), VI_E_CRASHED.
pub unsafe extern "C" fn api_read_file(path: *const c_char, buf: *mut c_void, max: u64, size: *mut u64) -> c_int {
    if path.is_null() || size.is_null() {
        return VI_E_ARGS;
    }
    let path = unsafe { CStr::from_ptr(path) };
    let Some(dev) = device(path) else { return VI_E_FAILED };
    let (Some(open), Some(read_bulk), Some(close)) = (slot(dev, 0x30), slot(dev, 0x60), slot(dev, 0x90)) else {
        return VI_E_FAILED;
    };
    let (mut offset, mut len) = (0u64, 0u64);
    let Some(h) = call(open, [dev as u64, path.as_ptr() as u64, &mut offset as *mut u64 as u64, &mut len as *mut u64 as u64, 0, 0])
    else {
        return VI_E_CRASHED;
    };
    if h == u64::MAX {
        return VI_E_FAILED;
    }
    unsafe { *size = len };
    let rc = if buf.is_null() || max < len {
        VI_E_ARGS
    } else if call(read_bulk, [dev as u64, h, offset, buf as u64, len, 0]).is_none() {
        VI_E_CRASHED
    } else {
        0
    };
    let _ = call(close, [dev as u64, h, 0, 0, 0, 0]);
    rc
}

/// Spawns a vehicle of a model in front of the player, as the game's vehicle cheats do. Any thread the game's
/// cheats run on: inside a tick.
pub unsafe extern "C" fn api_spawn_vehicle(key: u64) -> c_int {
    let Some(w) = world().filter(|w| w.spawn != 0) else { return VI_E_FAILED };
    match call(w.spawn, [key, 0, 0, 0, 0, 0]) {
        Some(_) => 0,
        None => VI_E_CRASHED,
    }
}

/// The model keys the game's own vehicle cheats spawn; their count.
pub unsafe extern "C" fn api_cheat_vehicles(out: *mut u64, max: c_int) -> c_int {
    let keys = world().map_or(&[][..], |w| &w.cheat_keys[..]);
    if !out.is_null() && max > 0 {
        let n = keys.len().min(max as usize);
        unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
    }
    keys.len() as c_int
}
