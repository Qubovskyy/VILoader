//! The mods VILoader loaded, what kind each is and how it is doing: for the log, the overlay's list and the
//! crash guard (which mod a crashing function belongs to).

use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Running: a VILoader mod whose `vi_mod_init` succeeded, or a plain DLL/ASI that loaded.
    Running,
    LoadFailed(String),
    InitFailed(i32),
    /// Crashed and turned off: its callbacks no longer run, its hooks are removed.
    Crashed(String),
}

#[derive(Clone, Debug)]
pub struct Mod {
    pub name: String,
    /// The file name, extension included.
    pub file: String,
    pub base: usize,
    pub size: usize,
    /// Exports `vi_mod_init` (false: a plain DLL or ASI that does its own thing from `DllMain`).
    pub api: bool,
    /// From the game API folder (a mod other mods build on, like gta6), not the mods folder.
    pub game_api: bool,
    pub status: Status,
}

pub static MODS: Mutex<Vec<Mod>> = Mutex::new(Vec::new());

fn mods() -> std::sync::MutexGuard<'static, Vec<Mod>> {
    MODS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn add(m: Mod) {
    mods().push(m);
}

pub fn set_status(name: &str, status: Status) {
    if let Some(m) = mods().iter_mut().find(|m| m.name == name) {
        m.status = status;
    }
}

pub fn list() -> Vec<Mod> {
    mods().clone()
}

/// The mod whose image holds `addr`.
pub fn owner_of(addr: usize) -> Option<String> {
    mods().iter().find(|m| addr.wrapping_sub(m.base) < m.size).map(|m| m.name.clone())
}

pub fn is_off(name: &str) -> bool {
    mods().iter().any(|m| m.name == name && matches!(m.status, Status::Crashed(_)))
}

/// "3 mods loaded, 1 failed" (the mods folder only, not the game APIs).
pub fn summary() -> String {
    let all = mods();
    let all: Vec<_> = all.iter().filter(|m| !m.game_api).collect();
    let ok = all.iter().filter(|m| m.status == Status::Running).count();
    let bad = all.len() - ok;
    let s = if ok == 1 { "" } else { "s" };
    if bad == 0 { format!("{ok} mod{s} loaded") } else { format!("{ok} mod{s} loaded, {bad} failed") }
}
