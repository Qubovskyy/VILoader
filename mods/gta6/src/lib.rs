//! GTA VI script natives for VILoader mods.
//!
//! At start this mod finds every native handler in the game's code by its shape (no addresses, no tables of the
//! game's), hooks the script manager's per-frame update and publishes a [`Gta6Api`] as `"gta6"`: other mods call
//! any native by its 64-bit hash (or by name, with a NativeDB next to the mods) from `on_tick`, on the game's own
//! thread, at the point the game runs its scripts.
//!
//! - A native handler takes one call context ([`Context`]). Its first instruction checks the argument count
//!   (`cmp dword [rcx+10h], 0`) and jumps on a negative one to a block that stores the native's own hash
//!   (`mov rax, [r]; mov r2, imm64; mov [rax], r2`). So each handler carries its hash: [`scan`] reads it.
//! - The script manager's update is registered with the game's update graph under the name hash 0x0B3A5867
//!   (`lea rcx, [update]; mov edx, 0B3A5867h; call`); its argument is the update kind, 8 being the frame's.
//! - Natives that make things (cameras, entities) give them to the running script, which the game keeps in a
//!   thread-local slot; outside the game's scripts it is empty and they fail. So the ticks borrow a live
//!   script's context: the game's getter of that slot is hooked to see one ([`SCRIPT_GETTER`]), it is checked
//!   against the game's table of scripts ([`SCRIPT_LOOKUP`]), and the ticks get a context of their own pointing at
//!   it, put in the slot for the ticks only. Only a script the game finds a handler for ([`SCRIPT_HANDLER`]) is
//!   lent: one without gives the things made to no one (a crash).
//!
//! The handler shape and the call context were found by kylepelham/El1xr; the update by ScriptHook VI
//! (modpapi/scripthook-vi). Hashes and names are those of ScriptHook VI's NativeDB (CC BY 4.0).

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use vi_modapi::{VI_E_ARGS, VI_E_CRASHED, VI_E_FAILED, VI_OK, ViApi};

pub const GTA6_API_VERSION: u32 = 3;
/// The most argument or result slots one call takes.
pub const MAX_SLOTS: usize = 32;

/// What this mod publishes as `"gta6"` (`include/gta6.h`).
#[repr(C)]
pub struct Gta6Api {
    pub version: u32,
    pub size: u32,
    /// How many natives were found.
    pub native_count: u32,
    /// The handler of a native, 0 if there is none with that hash.
    pub native: unsafe extern "C" fn(hash: u64) -> usize,
    /// Calls a native: `args` are 8-byte slots (an entity or a vector takes two), up to `nret` result slots are
    /// written to `ret`. Only inside an `on_tick` callback (VI_E_FAILED elsewhere); VI_E_ARGS for an unknown hash
    /// or too many slots.
    pub invoke: unsafe extern "C" fn(hash: u64, args: *const u64, nargs: u32, ret: *mut u64, nret: u32) -> c_int,
    /// `cb(user)` once per frame on the game's script thread, after the game's scripts.
    pub on_tick: unsafe extern "C" fn(cb: TickCallback, user: *mut c_void) -> c_int,
    /// A native's hash by its name ("PLAYER_PED_ID"), 0 if unknown. Needs `natives.json` (ScriptHook VI's
    /// NativeDB for this build) next to this DLL (in `VILoader`).
    pub hash_of: unsafe extern "C" fn(name: *const c_char) -> u64,
    /// Inside a tick: 0 takes the game script lent to the ticks away (natives then run as outside any script), 1
    /// gives it back. Some natives misbehave with one: GET_SHAPE_TEST_RESULT makes a script handle of what a ray
    /// hit and crashes on the map. VI_E_FAILED outside a tick or when no script is lent. (Version 2.)
    pub script: unsafe extern "C" fn(on: c_int) -> c_int,

    // ---- version 3 (world.rs)
    /// Every model key the game knows (64-bit: the low half of MurmurHash3 x64-128 of the lower-cased name);
    /// fills up to `max` into `out` (may be NULL) and gives the count.
    pub models: unsafe extern "C" fn(out: *mut u64, max: c_int) -> c_int,
    /// The mount prefixes ("common:/"...) into `out`, each ending with a 0, then another 0; their count.
    pub mounts: unsafe extern "C" fn(out: *mut c_char, size: c_int) -> c_int,
    /// `cb` for each file the game lists under a path, inside the .rpf archives too; the count.
    pub list_files: unsafe extern "C" fn(path: *const c_char, cb: world::FileCallback, user: *mut c_void) -> c_int,
    /// Reads a whole file through the game's file system; `*size` gets its size.
    pub read_file: unsafe extern "C" fn(path: *const c_char, buf: *mut c_void, max: u64, size: *mut u64) -> c_int,
    /// Spawns a vehicle of a model key in front of the player (the game's vehicle cheats' spawn); inside a tick.
    pub spawn_vehicle: unsafe extern "C" fn(key: u64) -> c_int,
    /// The model keys of the game's own vehicle cheats; their count.
    pub cheat_vehicles: unsafe extern "C" fn(out: *mut u64, max: c_int) -> c_int,
}

pub type TickCallback = unsafe extern "C" fn(user: *mut c_void);

/// A native's call context as its handler reads it; room after it for fields some handlers use.
#[repr(C)]
pub struct Context {
    pub args: *mut u64,
    pub ret: *mut u64,
    pub count: i32,
    pub rest: [u32; 23],
}

/// Slots 16-byte aligned: a vector is four packed floats in two slots, moved with aligned loads.
#[repr(C, align(16))]
struct Slots([u64; MAX_SLOTS]);

/// `cmp dword [rcx+10h], 0`.
const COUNT_CHECK: [u8; 4] = [0x83, 0x79, 0x10, 0x00];
/// How far into its function a handler's count check may lie.
const MOST_BEFORE: u32 = 0x20;
/// The update's registration: `lea rcx, [rip+update]; mov edx, 0B3A5867h; call`.
const TICK_REGISTRATION: &str = "48 8D 0D ?? ?? ?? ?? BA 67 58 3A 0B E8";
/// The update kind of the frame's update.
const FRAME_UPDATE: i32 = 8;
/// The frame step that reads the cheat buttons: `sub rsp, 28h; call +7; mov al, 1; add rsp, 28h; ret`, then the
/// cheat input function itself (at +16). Runs once a frame on the game's thread, also where the script update does
/// not (under Darner). Found by mandy's game actions.
const CHEAT_STEP: &str = "48 83 EC 28 E8 07 00 00 00 B0 01 48 83 C4 28 C3 56 57 53 48 83 EC 30 8B 35";
const CHEAT_INPUT_AT: usize = 16;
/// The game's deferred call as a typed cheat makes it: `mov ecx, 4; ...; call defer` (the call's rel32 at +48).
const DEFER_CALL: &str = "B9 04 00 00 00 4C 8D 0D ?? ?? ?? ?? C6 05 ?? ?? ?? ?? 01 48 89 02 4C 89 42 08 4C 8D 05 ?? ?? ?? ??                           4C 89 4A 10 C7 00 00 00 00 00 4C 89 42 18 E8 ?? ?? ?? ??";
const DEFER_REL_AT: usize = 48;
/// The queue the game's own cheats are deferred to: run at once outside a parallel update, else at its next rest.
const CHEAT_QUEUE: u32 = 4;
/// The running script's id, after its first instruction (`mov rax, gs:[58h]`, which a host that maps the game
/// as a DLL may rewrite, as Darner does): `mov rax, [rax]; mov rdx, [rax+slot]; xor eax, eax; test rdx, rdx; jnz;
/// mov [rcx], eax; ret; mov rax, [rdx+8]; mov eax, [rax+id]; mov [rcx], eax; ret`. The getter starts 9 bytes before.
const SCRIPT_GETTER: &str = "48 8B 00 48 8B 90 ?? ?? ?? ?? 31 C0 48 85 D2 75 03 89 01 C3 48 8B 42 08 8B 80 ?? ?? ?? ?? 89 01 C3";
const GS_LOAD_LEN: usize = 9;
/// A script by its id (the game's table of scripts, under its lock): `push rsi; sub rsp, 20h; test ecx, ecx; ...`.
const SCRIPT_LOOKUP: &str = "56 48 83 EC 20 85 C9 75 08 31 C0 48 83 C4 20 5E C3 89 CE 48 8D 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 44 8B 05 ?? ?? ?? ?? 45 85 C0 0F 84";
/// The game's getter of the running script's handler, which natives that make things (cameras, entities) give
/// them to: `push rsi; sub rsp, 30h; ...; call id; mov ecx, [rsi]; call lookup; test rax, rax; jz; mov rax,
/// [rax+378h]`. Its id step goes through the hooked script getter and checks more than the script (its state,
/// the script it works for), so it is asked as it is. Some scripts have none (null): no use to the ticks.
const SCRIPT_HANDLER: &str = "56 48 83 EC 30 48 8D 74 24 2C 48 89 F1 E8 ?? ?? ?? ?? 8B 0E E8 ?? ?? ?? ?? 48 85 C0 74 0D 48 8B 80 ?? ?? ?? ?? 48 83 C4 30 5E C3";

/// Where the getter keeps the running script (`code` from the [`SCRIPT_GETTER`] match): the slot's offset in the
/// thread-local block, the id's in the script.
pub fn getter_offsets(code: &[u8]) -> Option<(usize, usize)> {
    let u = |at: usize| Some(u32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?) as usize);
    (code.get(..6)? == [0x48, 0x8B, 0x00, 0x48, 0x8B, 0x90]).then_some(())?;
    Some((u(6)?, u(26)?))
}

/// What the game's `mov rax, gs:[58h]` gives, as an offset added to the TLS array: 0 when the load is there as
/// the compiler wrote it; with Darner it is `call thunk; nop4`, and the thunk is `mov rax, gs:[58h];
/// lea rax, [rax+index*8]; ret`, whose `index*8` is returned. `read(at, n)` reads the game.
pub fn tls_array_offset(load: &[u8; 9], at: usize, read: impl Fn(usize, usize) -> Option<Vec<u8>>) -> Option<usize> {
    const GS_LOAD: [u8; 9] = [0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0];
    if *load == GS_LOAD {
        return Some(0);
    }
    if load[0] != 0xE8 || load[5..] != [0x0F, 0x1F, 0x40, 0x00] {
        return None;
    }
    let thunk = (at + 5).wrapping_add_signed(i32::from_le_bytes(load[1..5].try_into().ok()?) as isize);
    let code = read(thunk, 17)?;
    (code[..9] == GS_LOAD && code[9..12] == [0x48, 0x8D, 0x80] && code[16] == 0xC3).then_some(())?;
    Some(u32::from_le_bytes(code[12..16].try_into().ok()?) as usize)
}

/// Functions of an unwind table (`.pdata`, 12 bytes each) as sorted (begin, end) RVAs.
pub fn functions_of(pdata: &[u8]) -> Vec<(u32, u32)> {
    let mut f: Vec<_> = pdata
        .chunks_exact(12)
        .map(|e| (u32::from_le_bytes(e[0..4].try_into().unwrap()), u32::from_le_bytes(e[4..8].try_into().unwrap())))
        .filter(|&(b, e)| b != 0 && e > b)
        .collect();
    f.sort_unstable();
    f
}

/// The hash the error block at `block` stores, if it is one.
fn error_hash(block: &[u8]) -> Option<u64> {
    let [p1, 0x8B, modrm, p2, mov, ..] = *block else { return None };
    let ok = matches!(p1, 0x48 | 0x49) && modrm >> 6 == 0 && !matches!(modrm & 7, 4 | 5) && matches!(p2, 0x48 | 0x49);
    if !ok || !(0xB8..=0xBF).contains(&mov) || block.len() < 13 {
        return None;
    }
    Some(u64::from_le_bytes(block[5..13].try_into().unwrap()))
}

/// Where the `js` within 12 bytes after a count check ending at `at` jumps (an index into `code`).
fn js_target(code: &[u8], at: usize) -> Option<usize> {
    for d in at..(at + 12).min(code.len().saturating_sub(6)) {
        match code[d] {
            0x78 => return d.checked_add_signed(2 + code[d + 1] as i8 as isize),
            0x0F if code[d + 1] == 0x88 => {
                return d.checked_add_signed(6 + i32::from_le_bytes(code[d + 2..d + 6].try_into().unwrap()) as isize);
            }
            _ => {}
        }
    }
    None
}

/// Native handlers in `code` (the executable section at `code_rva`): hash -> handler RVA. A hash found at two
/// handlers names neither.
pub fn scan(code: &[u8], code_rva: u32, functions: &[(u32, u32)]) -> HashMap<u64, u32> {
    let mut found = HashMap::new();
    let mut twice = Vec::new();
    let mut i = 0;
    while let Some(k) = code[i..].windows(4).position(|w| w == COUNT_CHECK) {
        let at = i + k;
        i = at + 1;
        let rva = code_rva + at as u32;
        let f = functions.partition_point(|&(b, _)| b <= rva);
        let Some(&(begin, end)) = f.checked_sub(1).map(|f| &functions[f]) else { continue };
        if rva >= end || rva - begin > MOST_BEFORE {
            continue;
        }
        let Some(hash) = js_target(code, at + 4).and_then(|t| code.get(t..)).and_then(error_hash) else { continue };
        if found.insert(hash, begin).is_some() {
            twice.push(hash);
        }
    }
    for h in twice {
        found.remove(&h);
    }
    found
}

/// (name, RVA, size) of an image's sections, from its headers.
fn sections(headers: &[u8]) -> Option<Vec<([u8; 8], u32, u32)>> {
    let pe = u32::from_le_bytes(headers.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if headers.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let n = u16::from_le_bytes(headers.get(pe + 6..pe + 8)?.try_into().ok()?) as usize;
    let opt = u16::from_le_bytes(headers.get(pe + 20..pe + 22)?.try_into().ok()?) as usize;
    (0..n)
        .map(|i| {
            let s = headers.get(pe + 24 + opt + 40 * i..pe + 24 + opt + 40 * (i + 1))?;
            let name = s[..8].try_into().ok()?;
            Some((name, u32::from_le_bytes(s[12..16].try_into().ok()?), u32::from_le_bytes(s[8..12].try_into().ok()?)))
        })
        .collect()
}

struct State {
    natives: HashMap<u64, usize>,
    names: HashMap<String, u64>,
    /// The lock every handler holds while it runs, and the game's function that leaves it (0, 0: not found).
    lock: (usize, usize),
}

/// Natives that crashed: never called again.
static BROKEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());

unsafe extern "C" {
    fn gta6_guarded_native(handler: unsafe extern "C" fn(*mut Context), context: *mut Context) -> u32;
}

/// The lock a handler takes and the function that leaves it. The handler loads the lock's address into a
/// register (`lea r, [rip+lock]`), then `mov rcx, r; call enter` (or `lea rcx` and the call), and at its end `mov
/// rcx, r` once more and calls or tail-jumps to leave. `code` is the handler's code at address `at`.
pub fn handler_lock(code: &[u8], at: usize) -> Option<(usize, usize)> {
    let rel = |i: usize| Some(i32::from_le_bytes(code.get(i..i + 4)?.try_into().ok()?) as isize);
    let call_after = |from: usize, ops: &[u8]| (from..(from + 16).min(code.len())).find(|&k| ops.contains(&code[k]));
    // lea r64, [rip+disp32]: REX.W (R), 8D, mod 00 rm 101.
    let i = (0..code.len().saturating_sub(7))
        .find(|&i| matches!(code[i], 0x48 | 0x4C) && code[i + 1] == 0x8D && code[i + 2] & 0xC7 == 0x05)?;
    let reg = (code[i + 2] >> 3 & 7) | if code[i] == 0x4C { 8 } else { 0 };
    let lock = (at + i + 7).wrapping_add_signed(rel(i + 3)?);
    let enter = call_after(i + 7, &[0xE8])?;
    let enter_to = (at + enter + 5).wrapping_add_signed(rel(enter + 1)?);
    // mov rcx, r: REX.W (B), 89, mod 11 reg r rm rcx; or lea rcx, [lock] again. Then the first call or jump to
    // another function than enter is leave (the next handler, past this one's end, would enter again).
    let mov_rcx = [0x48 | (reg >> 3), 0x89, 0xC1 | (reg & 7) << 3];
    (enter + 5..code.len().saturating_sub(7)).find_map(|k| {
        let reload = if code[k..k + 3] == mov_rcx {
            k + 3
        } else if code[k..k + 3] == [0x48, 0x8D, 0x0D] && rel(k + 3).map(|r| (at + k + 7).wrapping_add_signed(r)) == Some(lock) {
            k + 7
        } else {
            return None;
        };
        let call = call_after(reload, &[0xE8, 0xE9])?;
        let to = (at + call + 5).wrapping_add_signed(rel(call + 1)?);
        (to != enter_to).then_some((lock, to))
    })
}

/// How deep the current thread holds the natives' lock: the owner's thread id is the high half of its first
/// word, the depth the word at +16.
fn lock_depth(lock: usize) -> u32 {
    let tid = unsafe { windows_sys_thread_id() };
    let word = unsafe { *(lock as *const u64) };
    if (word >> 32) as u32 == tid { unsafe { *((lock + 16) as *const u32) } } else { 0 }
}

unsafe extern "system" {
    #[link_name = "GetCurrentThreadId"]
    fn windows_sys_thread_id() -> u32;
}

static STATE: OnceLock<State> = OnceLock::new();
static TICKS: Mutex<Vec<(TickCallback, usize)>> = Mutex::new(Vec::new());
static UPDATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CHEAT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static DEFER: AtomicUsize = AtomicUsize::new(0);
/// What drives the ticks: the first of the two hooks the game calls (1 the script update, 2 the cheat step), so
/// they run once a frame and never from both.
static SOURCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
const BY_SCRIPT_UPDATE: u8 = 1;
const BY_CHEAT_STEP: u8 = 2;

/// Whether `source` drives the ticks (it does when it is the first to ask).
fn drives(source: u8) -> bool {
    match SOURCE.compare_exchange(0, source, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => {
            if let Some(api) = API.get() {
                let by = if source == BY_SCRIPT_UPDATE { "the script update" } else { "the cheat step" };
                api.log_str(&format!("ticks run from {by}"));
            }
            true
        }
        Err(now) => now == source,
    }
}

/// A closure for the game's deferred call: four words, the argument copied into the game's queue.
#[repr(C)]
struct Closure {
    data: *mut u32,
    call: unsafe extern "C" fn(*mut u32),
    copy: unsafe extern "C" fn(*mut u32, *const u32),
    drop: unsafe extern "C" fn(*mut u32),
}
static TICKET: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "C" fn deferred_ticks(_ticket: *mut u32) {
    run_ticks();
}
unsafe extern "C" fn copy_ticket(to: *mut u32, from: *const u32) {
    if !to.is_null() && !from.is_null() {
        unsafe { to.write_unaligned(from.read_unaligned()) };
    }
}
unsafe extern "C" fn drop_ticket(_ticket: *mut u32) {}

/// The cheat step: the game's cheat input, then the ticks, given to the game's queue as its own cheats are.
unsafe extern "C" fn cheat_input() {
    let original: unsafe extern "C" fn() = unsafe { std::mem::transmute(CHEAT_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original() };
    if !drives(BY_CHEAT_STEP) {
        return;
    }
    let defer: unsafe extern "C" fn(u32, *const Closure) = unsafe { std::mem::transmute(DEFER.load(Ordering::Acquire)) };
    let closure = Closure { data: TICKET.as_ptr(), call: deferred_ticks, copy: copy_ticket, drop: drop_ticket };
    // The queue copies the closure before it returns.
    unsafe { defer(CHEAT_QUEUE, &closure) };
}
/// The loader's API, for `call_guarded`.
static API: OnceLock<&'static ViApi> = OnceLock::new();

struct Script {
    /// Added to the TLS array to reach the game's thread-local block pointer ([`tls_array_offset`]).
    tls: usize,
    /// Offset of the running script in the thread-local block, of its id in the script's data.
    slot: usize,
    id: usize,
    lookup: unsafe extern "C" fn(u32) -> usize,
    /// The game's handler getter ([`SCRIPT_HANDLER`]); None: not found, any script is lent.
    handler: Option<unsafe extern "C" fn() -> usize>,
}

/// Whether the game finds a handler for script `context` (put in this thread's slot while it asks). `context` is
/// the game's own, live; this runs on the game's thread.
fn has_handler(s: &Script, context: usize) -> bool {
    let Some(handler) = s.handler else { return true };
    let slot = script_slot(s);
    let (old, found) = unsafe {
        let old = *slot;
        *slot = context;
        (old, handler())
    };
    unsafe { *slot = old };
    found != 0
}
static SCRIPT: OnceLock<Script> = OnceLock::new();
static GETTER_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Ids of the scripts the game was seen running (0: free), recorded by the getter hook alone.
static SEEN_IDS: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];
/// The context lent to the ticks: the game reads only its +8 (the script's data), so the ticks get one of their
/// own that lives as long as the script does (a running script's own context lasts only while it runs).
static LENT_CONTEXT: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static LENT_ID: AtomicU32 = AtomicU32::new(0);
static FIRST_TICK: std::sync::Once = std::sync::Once::new();
/// Update kinds seen so far (a bit each), for the log.
static KINDS_SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// This thread's slot of the running script, as the game reads it.
fn script_slot(s: &Script) -> *mut usize {
    let array: usize;
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    (unsafe { *((array + s.tls) as *const usize) } + s.slot) as *mut usize
}

unsafe extern "C" fn script_getter(out: *mut u32) {
    if let Some(s) = SCRIPT.get() {
        // Only noted here: asking the game anything from inside its own getter is not safe.
        let running = unsafe { *script_slot(s) };
        let data = if running != 0 { unsafe { *((running + 8) as *const usize) } } else { 0 };
        let id = if data != 0 { unsafe { *((data + s.id) as *const u32) } } else { 0 };
        if id != 0 && !SEEN_IDS.iter().any(|x| x.load(Ordering::Relaxed) == id) {
            if let Some(free) = SEEN_IDS.iter().find(|x| x.load(Ordering::Relaxed) == 0) {
                let _ = free.compare_exchange(0, id, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
    }
    let original: unsafe extern "C" fn(*mut u32) = unsafe { std::mem::transmute(GETTER_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(out) }
}

/// The ticks' own context, pointing at script `id` if the game has a handler for it.
fn lend_script(s: &Script, id: u32) -> bool {
    let data = unsafe { (s.lookup)(id) };
    if data == 0 {
        return false;
    }
    LENT_CONTEXT[1].store(data, Ordering::Relaxed);
    has_handler(s, LENT_CONTEXT.as_ptr() as usize)
}

/// A context for the ticks: the one lent before while its script has a handler, else one of a script seen running
/// that has one; 0 if none has.
fn context_to_lend(api: &ViApi, s: &Script) -> usize {
    let lent = LENT_ID.load(Ordering::Relaxed);
    if lent != 0 && lend_script(s, lent) {
        return LENT_CONTEXT.as_ptr() as usize;
    }
    for seen in &SEEN_IDS {
        let id = seen.load(Ordering::Relaxed);
        if id != 0 && id != lent && lend_script(s, id) {
            api.log_str(&format!("ticks run as game script {id}"));
            LENT_ID.store(id, Ordering::Relaxed);
            return LENT_CONTEXT.as_ptr() as usize;
        }
    }
    if lent != 0 {
        api.log_str("the game script the ticks ran as has no handler any more; waiting for another");
        LENT_ID.store(0, Ordering::Relaxed);
    }
    LENT_CONTEXT[1].store(0, Ordering::Relaxed);
    0
}

thread_local! {
    static IN_TICK: Cell<bool> = const { Cell::new(false) };
    /// During the ticks: the slot of the running script and the context lent in it (0, 0: none lent).
    static LENDING: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

unsafe extern "C" fn script(on: c_int) -> c_int {
    let (slot, context) = LENDING.get();
    if !IN_TICK.get() || slot == 0 {
        return VI_E_FAILED;
    }
    unsafe { *(slot as *mut usize) = if on != 0 { context } else { 0 } };
    VI_OK
}

unsafe extern "C" fn native(hash: u64) -> usize {
    STATE.get().and_then(|s| s.natives.get(&hash).copied()).unwrap_or(0)
}

unsafe extern "C" fn invoke(hash: u64, args: *const u64, nargs: u32, ret: *mut u64, nret: u32) -> c_int {
    if !IN_TICK.get() {
        return VI_E_FAILED;
    }
    let handler = unsafe { native(hash) };
    if handler == 0 || nargs as usize > MAX_SLOTS || nret as usize > MAX_SLOTS || (nargs > 0 && args.is_null()) || (nret > 0 && ret.is_null()) {
        return VI_E_ARGS;
    }
    let mut a = Slots([0; MAX_SLOTS]);
    let mut r = Slots([0; MAX_SLOTS]);
    if nargs > 0 {
        a.0[..nargs as usize].copy_from_slice(unsafe { std::slice::from_raw_parts(args, nargs as usize) });
    }
    let mut ctx = Context { args: a.0.as_mut_ptr(), ret: r.0.as_mut_ptr(), count: nargs as i32, rest: [0; 23] };
    if BROKEN.lock().is_ok_and(|b| b.contains(&hash)) {
        return VI_E_CRASHED;
    }
    let f: unsafe extern "C" fn(*mut Context) = unsafe { std::mem::transmute(handler) };
    // A crash inside leaves the natives' lock held and the game stalls later: give it back as it was, and never
    // call that native again.
    let (lock, leave) = STATE.get().map_or((0, 0), |s| s.lock);
    let depth = if lock != 0 { lock_depth(lock) } else { 0 };
    let code = unsafe { gta6_guarded_native(f, &mut ctx) };
    if code != 0 {
        if lock != 0 {
            let leave: unsafe extern "C" fn(usize) = unsafe { std::mem::transmute(leave) };
            while lock_depth(lock) > depth {
                unsafe { leave(lock) };
            }
        }
        if let Ok(mut b) = BROKEN.lock() {
            b.push(hash);
        }
        if let Some(api) = API.get() {
            api.log_str(&format!("native {hash:#018X} crashed (exception {code:#010X}): not called again"));
        }
        return VI_E_CRASHED;
    }
    if nret > 0 {
        unsafe { std::slice::from_raw_parts_mut(ret, nret as usize) }.copy_from_slice(&r.0[..nret as usize]);
    }
    VI_OK
}

unsafe extern "C" fn on_tick(cb: TickCallback, user: *mut c_void) -> c_int {
    TICKS.lock().unwrap().push((cb, user as usize));
    VI_OK
}

unsafe extern "C" fn hash_of(name: *const c_char) -> u64 {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    STATE.get().and_then(|s| s.names.get(name.as_ref()).copied()).unwrap_or(0)
}

/// The script manager's update: the game's, then the mods' ticks on the frame's update.
unsafe extern "C" fn update(kind: i32) {
    let original: unsafe extern "C" fn(i32) = unsafe { std::mem::transmute(UPDATE_ORIGINAL.load(Ordering::Acquire)) };
    unsafe { original(kind) };
    let bit = 1u64 << (kind as u32 & 63);
    if KINDS_SEEN.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        if let Some(api) = API.get() {
            api.log_str(&format!("script update, kind {kind}: first call"));
        }
    }
    if kind != FRAME_UPDATE || !drives(BY_SCRIPT_UPDATE) {
        return;
    }
    run_ticks();
}

/// The mods' ticks, on the game's thread, with a running game script lent when there is one.
fn run_ticks() {
    // A copy: a callback may register another.
    let ticks = TICKS.lock().unwrap().clone();
    FIRST_TICK.call_once(|| {
        if let Some(api) = API.get() {
            api.log_str(&format!("first frame tick ({} callbacks)", ticks.len()));
        }
    });
    // Lend the ticks a running script, so natives that make things have an owner for them.
    let slot = match (API.get(), SCRIPT.get()) {
        (Some(api), Some(s)) => {
            let slot = script_slot(s);
            let context = context_to_lend(api, s);
            (context != 0 && unsafe { *slot } == 0).then(|| {
                unsafe { *slot = context };
                LENDING.set((slot as usize, context));
                slot
            })
        }
        _ => None,
    };
    IN_TICK.set(true);
    for (cb, user) in ticks {
        // A tick that crashes turns its own mod off, not the game; the loader skips it from then on.
        match API.get() {
            Some(api) => {
                let _ = unsafe { (api.call_guarded)(cb as *const c_void, user, 0, 0, std::ptr::null_mut()) };
            }
            None => unsafe { cb(user as *mut c_void) },
        }
    }
    IN_TICK.set(false);
    LENDING.set((0, 0));
    if let Some(slot) = slot {
        unsafe { *slot = 0 };
    }
}

/// Names from ScriptHook VI's NativeDB (`{namespace: {"0xHASH": {"name": ...}}}`).
fn load_names(path: &std::path::Path) -> Result<HashMap<String, u64>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let db: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut names = HashMap::new();
    for natives in db.as_object().into_iter().flat_map(|o| o.values()) {
        for (hash, entry) in natives.as_object().into_iter().flatten() {
            let (Some(name), Ok(hash)) =
                (entry["name"].as_str(), u64::from_str_radix(hash.trim_start_matches("0x"), 16))
            else {
                continue;
            };
            names.insert(name.to_owned(), hash);
        }
    }
    Ok(names)
}

fn init(api: &'static ViApi) -> Result<String, String> {
    let _ = API.set(api);
    let base = api.game_base;
    let headers = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
    let secs = sections(headers).ok_or("the game image has no PE headers")?;
    let find = |n: &[u8]| secs.iter().find(|s| s.0.starts_with(n) && s.0.get(n.len()).is_none_or(|&c| c == 0));
    let &(_, pva, psize) = find(b".pdata").ok_or("no .pdata")?;
    let &(_, tva, tsize) = find(b".text").ok_or("no .text")?;
    let functions = functions_of(unsafe { std::slice::from_raw_parts((base + pva as usize) as *const u8, psize as usize) });
    let code = unsafe { std::slice::from_raw_parts((base + tva as usize) as *const u8, tsize as usize) };
    let natives: HashMap<u64, usize> = scan(code, tva, &functions).into_iter().map(|(h, rva)| (h, base + rva as usize)).collect();
    if natives.is_empty() {
        return Err("no native handlers found (another game, or another build)".into());
    }

    let mods_dir = unsafe {
        let mut n = 0;
        while *api.mods_dir.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(api.mods_dir, n))
    };
    let db = std::path::Path::new(&mods_dir).join("natives.json");
    let names = if db.exists() { load_names(&db).map_err(|e| format!("{}: {e}", db.display()))? } else { HashMap::new() };
    let found = format!("{} natives, {} names", natives.len(), names.len());
    // The lock most handlers show (a few take others of their own first).
    let mut votes: HashMap<(usize, usize), u32> = HashMap::new();
    for &h in natives.values().take(400) {
        if let Some(l) = handler_lock(unsafe { std::slice::from_raw_parts(h as *const u8, 0x80) }, h) {
            *votes.entry(l).or_default() += 1;
        }
    }
    let lock = votes.into_iter().max_by_key(|&(_, n)| n).map_or((0, 0), |(l, _)| l);
    if lock.0 == 0 {
        api.log_str("the natives' lock was not found: a native that crashes may stall the game");
    }
    STATE.set(State { natives, names, lock }).map_err(|_| "initialised twice")?;
    api.log_str(&world::find(api));

    // Two places the ticks can run from; whichever the game calls first drives them.
    let mut sources = Vec::new();
    if let Some(target) = api.find(TICK_REGISTRATION).and_then(|reg| api.rip_relative(reg, 3, 7)) {
        let id = unsafe { (api.hook)(api, target, update as *const c_void, UPDATE_ORIGINAL.as_ptr().cast()) };
        if id > 0 {
            sources.push(format!("script update at game+{:#x}", target - api.game_base));
        }
    }
    if let (Some(step), Some(defer)) =
        (api.find(CHEAT_STEP), api.find(DEFER_CALL).and_then(|at| api.rip_relative(at, DEFER_REL_AT, DEFER_REL_AT + 4)))
    {
        DEFER.store(defer, Ordering::Release);
        let target = step + CHEAT_INPUT_AT;
        let id = unsafe { (api.hook)(api, target, cheat_input as *const c_void, CHEAT_ORIGINAL.as_ptr().cast()) };
        if id > 0 {
            sources.push(format!("cheat step at game+{:#x}", target - api.game_base));
        }
    }
    if sources.is_empty() {
        return Err("neither the script update nor the cheat step was found; natives can be looked up, not called".into());
    }
    api.log_str(&format!("ticks can run from: {}", sources.join(", ")));
    Ok(match script_context(api) {
        Ok(()) => found,
        Err(e) => format!("{found}; {e}: natives that make things (cameras, peds, vehicles) will fail"),
    })
}

fn script_context(api: &ViApi) -> Result<(), String> {
    let read = |at: usize, n: usize| {
        let mut out = vec![0u8; n];
        (unsafe { (api.read_memory)(at, out.as_mut_ptr().cast(), n) } == VI_OK).then_some(out)
    };
    let getter = api.find(SCRIPT_GETTER).ok_or("the running script's getter was not found")? - GS_LOAD_LEN;
    let lookup = api.find(SCRIPT_LOOKUP).ok_or("the table of scripts was not found")?;
    let code = read(getter, GS_LOAD_LEN + 40).ok_or("cannot read the running script's getter")?;
    let (slot, id) = getter_offsets(&code[GS_LOAD_LEN..]).ok_or("the running script's getter has another shape")?;
    let tls = tls_array_offset(code[..GS_LOAD_LEN].try_into().unwrap(), getter, read)
        .ok_or("the running script's getter reads thread-local data in an unknown way")?;
    let lookup = unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(u32) -> usize>(lookup) };
    let handler = api
        .find(SCRIPT_HANDLER)
        .map(|at| unsafe { std::mem::transmute::<usize, unsafe extern "C" fn() -> usize>(at) });
    if handler.is_none() {
        api.log_str("the scripts' handler was not found: natives that make things may fail");
    }
    let _ = SCRIPT.set(Script { tls, slot, id, lookup, handler });
    // The loader sets the original before the hook goes live: straight into the static.
    let id = unsafe { (api.hook)(api, getter, script_getter as *const c_void, GETTER_ORIGINAL.as_ptr().cast()) };
    if id <= 0 {
        return Err(format!("cannot hook the running script's getter ({id})"));
    }
    Ok(())
}

static API_OUT: OnceLock<Gta6Api> = OnceLock::new();

#[cfg_attr(not(feature = "embedded"), unsafe(no_mangle))]
pub unsafe extern "C" fn vi_mod_init(api: *const ViApi) -> c_int {
    let api: &'static ViApi = unsafe { &*api };
    if !api.compatible() {
        return 1;
    }
    match init(api) {
        Ok(found) => api.log_str(&found),
        Err(e) => {
            api.log_str(&format!("not available: {e}"));
            if STATE.get().is_none() {
                return 2;
            }
        }
    }
    let out = API_OUT.get_or_init(|| Gta6Api {
        version: GTA6_API_VERSION,
        size: size_of::<Gta6Api>() as u32,
        native_count: STATE.get().map_or(0, |s| s.natives.len() as u32),
        native,
        invoke,
        on_tick,
        hash_of,
        script,
        models: world::api_models,
        mounts: world::api_mounts,
        list_files: world::api_list_files,
        read_file: world::api_read_file,
        spawn_vehicle: world::api_spawn_vehicle,
        cheat_vehicles: world::api_cheat_vehicles,
    });
    unsafe { (api.publish)(api, c"gta6".as_ptr(), out as *const Gta6Api as *mut c_void) }
}

pub mod world;

#[cfg(test)]
mod tests;
