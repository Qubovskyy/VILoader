//! Function hooks that any number of mods can stack on one function, and
//! remove in any order.
//!
//! Each hooked function is detoured once, to an "entry" thunk `jmp [slot]`.
//! Each mod's hook is a layer: its detour, and an "original" thunk the mod
//! calls to go on down the chain. Adding or removing a layer only rewrites
//! slots, so pointers mods already hold stay valid:
//!
//! target -> entry -> detour N -> orig N -> detour N-1 -> ... -> orig 1 -> trampoline
//!
//! Removed layers' thunks are never freed: another thread may still be in them.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use retour::RawDetour;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
};

/// Bytes a detour overwrites at most at a function entry (for conflict reports).
pub const HOOK_SPAN: usize = 14;

/// `jmp qword ptr [rip+2]; int3; int3; <8-byte target>`: 16 bytes, slot 8-aligned.
#[derive(Clone, Copy)]
struct Thunk(usize);

impl Thunk {
    fn slot(self) -> *mut usize {
        (self.0 + 8) as *mut usize
    }
    fn get(self) -> usize {
        unsafe { std::ptr::read_volatile(self.slot()) }
    }
    /// Caller holds STATE (thunk pages are made writable one change at a time).
    fn set(self, to: usize) {
        let mut old = 0;
        unsafe {
            // RX -> RWX -> RX keeps the page executable for threads running other thunks on it.
            VirtualProtect(self.0 as *const _, 16, PAGE_EXECUTE_READWRITE, &mut old);
            (*(self.slot() as *const std::sync::atomic::AtomicUsize)).store(to, Ordering::SeqCst);
            VirtualProtect(self.0 as *const _, 16, old, &mut old);
        }
    }
}

struct Layer {
    id: i64,
    owner: String,
    detour: usize,
    original: Thunk,
}

struct Target {
    address: usize,
    entry: Thunk,
    layers: Vec<Layer>, // bottom first
    _detour: RawDetour,
}
// SAFETY: a RawDetour is addresses plus owned trampoline memory.
unsafe impl Send for Target {}

/// What a mod changed, for conflict reports.
pub struct Claim {
    pub start: usize,
    pub len: usize,
    pub owner: String,
    pub what: &'static str,
}

struct State {
    targets: Vec<Target>,
    claims: Vec<Claim>,
    page: usize,
    used: usize,
}

static STATE: Mutex<State> = Mutex::new(State { targets: Vec::new(), claims: Vec::new(), page: 0, used: 0 });
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    fn thunk(&mut self, to: usize) -> Result<Thunk, String> {
        const PAGE: usize = 0x10000;
        if self.page == 0 || self.used + 16 > PAGE {
            let page = unsafe { VirtualAlloc(std::ptr::null(), PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ) };
            if page.is_null() {
                return Err("out of memory for hook thunks".into());
            }
            (self.page, self.used) = (page as usize, 0);
        }
        let t = Thunk(self.page + self.used);
        self.used += 16;
        let mut old = 0;
        unsafe {
            VirtualProtect(t.0 as *const _, 16, PAGE_EXECUTE_READWRITE, &mut old);
            std::ptr::copy_nonoverlapping([0xFF, 0x25, 0x02, 0, 0, 0, 0xCC, 0xCC].as_ptr(), t.0 as *mut u8, 8);
            *t.slot() = to;
            VirtualProtect(t.0 as *const _, 16, old, &mut old);
        }
        Ok(t)
    }

    /// Other owners' claims overlapping [start, start+len).
    fn conflicts(&self, start: usize, len: usize, owner: &str) -> Vec<String> {
        self.claims
            .iter()
            .filter(|c| c.owner != owner && c.start < start + len && start < c.start + c.len)
            .map(|c| format!("{} {} at {:#x}", c.owner, c.what, c.start))
            .collect()
    }
}

/// Records a write by `owner`; returns the conflicts with other mods.
pub fn claim_write(start: usize, len: usize, owner: &str) -> Vec<String> {
    let mut s = state();
    let found = s.conflicts(start, len, owner);
    s.claims.push(Claim { start, len, owner: owner.into(), what: "patch" });
    found
}

/// Hooks `target`. Stores the pointer to call the original in `*original`
/// before the hook goes live, then returns (hook id, conflicts).
///
/// # Safety
/// `original` must be valid for a write; `detour` must be a function with the target's signature.
pub unsafe fn hook(target: usize, detour: usize, owner: &str, original: *mut usize) -> Result<(i64, Vec<String>), String> {
    let mut s = state();
    // Another mod's hook on the same function is fine (chained); a patch over it is not.
    let found = s
        .conflicts(target, HOOK_SPAN, owner)
        .into_iter()
        .filter(|c| !c.ends_with(&format!("hook at {target:#x}")))
        .collect();
    let i = match s.targets.iter().position(|t| t.address == target) {
        Some(i) => i,
        None => {
            let entry = s.thunk(0)?;
            let d = unsafe { RawDetour::new(target as *const (), entry.0 as *const ()) }.map_err(|e| e.to_string())?;
            let trampoline = d.trampoline() as *const () as usize;
            entry.set(trampoline);
            unsafe { d.enable() }.map_err(|e| e.to_string())?;
            s.targets.push(Target { address: target, entry, layers: Vec::new(), _detour: d });
            s.targets.len() - 1
        }
    };
    let below = s.targets[i].entry.get();
    let thunk = s.thunk(below)?;
    unsafe { std::ptr::write_volatile(original, thunk.0) };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let t = &mut s.targets[i];
    t.layers.push(Layer { id, owner: owner.into(), detour, original: thunk });
    t.entry.set(detour);
    s.claims.push(Claim { start: target, len: HOOK_SPAN, owner: owner.into(), what: "hook" });
    Ok((id, found))
}

pub fn unhook(id: i64) -> bool {
    let mut s = state();
    for t in &mut s.targets {
        if let Some(k) = t.layers.iter().position(|l| l.id == id) {
            let below = t.layers[k].original.get();
            match t.layers.get(k + 1) {
                Some(above) => above.original.set(below),
                None => t.entry.set(below),
            }
            let removed = t.layers.remove(k);
            let (addr, owner) = (t.address, removed.owner);
            debug_assert!(t.layers.is_empty() || t.entry.get() != removed.detour);
            if let Some(c) = s.claims.iter().position(|c| c.start == addr && c.what == "hook" && c.owner == owner) {
                s.claims.remove(c);
            }
            return true;
        }
    }
    false
}

/// How many hooks `owner` has in place.
pub fn count_owner(owner: &str) -> usize {
    state().targets.iter().flat_map(|t| &t.layers).filter(|l| l.owner == owner).count()
}

/// Removes every hook of `owner` (a mod that crashed); how many.
pub fn unhook_owner(owner: &str) -> usize {
    let ids: Vec<i64> = state().targets.iter().flat_map(|t| &t.layers).filter(|l| l.owner == owner).map(|l| l.id).collect();
    ids.into_iter().filter(|&id| unhook(id)).count()
}
