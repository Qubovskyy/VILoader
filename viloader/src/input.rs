//! Keys and pads for mods: polled on VILoader's UI thread (GetAsyncKeyState, XInput), only while the game window
//! is in front; changes go to the mods' `on_key` callbacks. Pad buttons are `VK_GAMEPAD_*` codes, so one
//! callback and `key_down` cover both.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use vi_modapi::{ViKeyCallback, ViPad};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

static DOWN: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
static SUBS: Mutex<Vec<(ViKeyCallback, usize)>> = Mutex::new(Vec::new());
static PADS: Mutex<[Option<ViPad>; 4]> = Mutex::new([None; 4]);

/// XInput button bits -> VK_GAMEPAD_* codes.
const PAD_KEYS: [(u16, u32); 14] = [
    (0x1000, 0xC3), // A
    (0x2000, 0xC4), // B
    (0x4000, 0xC5), // X
    (0x8000, 0xC6), // Y
    (0x0200, 0xC7), // right shoulder
    (0x0100, 0xC8), // left shoulder
    (0x0001, 0xCB), // d-pad up
    (0x0002, 0xCC), // d-pad down
    (0x0004, 0xCD), // d-pad left
    (0x0008, 0xCE), // d-pad right
    (0x0010, 0xCF), // menu (start)
    (0x0020, 0xD0), // view (back)
    (0x0040, 0xD1), // left stick
    (0x0080, 0xD2), // right stick
];
const VK_GAMEPAD_LEFT_TRIGGER: u32 = 0xC9;
const VK_GAMEPAD_RIGHT_TRIGGER: u32 = 0xCA;
const TRIGGER_DOWN: u8 = 30;

pub fn subscribe(cb: ViKeyCallback, user: *mut c_void) {
    SUBS.lock().unwrap_or_else(|e| e.into_inner()).push((cb, user as usize));
}

pub fn key_down(vk: u32) -> bool {
    DOWN.get(vk as usize).is_some_and(|d| d.load(Ordering::Relaxed))
}

pub fn pad(index: u32) -> Option<ViPad> {
    *PADS.lock().unwrap_or_else(|e| e.into_inner()).get(index as usize)?
}

/// The keys a pad state holds down.
pub fn pad_keys(p: &ViPad) -> impl Iterator<Item = u32> + '_ {
    PAD_KEYS.iter().filter(|(bit, _)| p.buttons & bit != 0).map(|&(_, vk)| vk).chain(
        [(p.left_trigger, VK_GAMEPAD_LEFT_TRIGGER), (p.right_trigger, VK_GAMEPAD_RIGHT_TRIGGER)]
            .into_iter()
            .filter(|&(t, _)| t >= TRIGGER_DOWN)
            .map(|(_, vk)| vk),
    )
}

type XInputGetState = unsafe extern "system" fn(u32, *mut [u8; 16]) -> u32;

fn xinput() -> Option<XInputGetState> {
    static F: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let f = *F.get_or_init(|| {
        // The system's, by full path: this DLL may be standing in for xinput itself.
        let mut dir = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
        let path: Vec<u16> = dir[..len].iter().copied().chain("\\xinput1_4.dll\0".encode_utf16()).collect();
        let m = unsafe { LoadLibraryW(path.as_ptr()) };
        (!m.is_null()).then(|| unsafe { GetProcAddress(m, c"XInputGetState".as_ptr().cast()) }).flatten().map(|f| f as usize)
    });
    f.map(|f| unsafe { std::mem::transmute::<usize, XInputGetState>(f) })
}

/// Polls everything once (every 10 ms from the UI thread); `poll_absent` also asks the pads not connected
/// (slow in XInput, so once a second). Returns the changes, already sent to the callbacks.
pub fn poll(foreground: bool, poll_absent: bool) -> Vec<(u32, bool)> {
    let mut now = [false; 256];
    if foreground {
        for vk in 1..255u32 {
            now[vk as usize] = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
        }
    }
    if let Some(get) = xinput() {
        let mut pads = PADS.lock().unwrap_or_else(|e| e.into_inner());
        for (i, slot) in pads.iter_mut().enumerate() {
            if slot.is_none() && !poll_absent {
                continue;
            }
            let mut state = [0u8; 16]; // XINPUT_STATE: packet number, then XINPUT_GAMEPAD
            *slot = (unsafe { get(i as u32, &mut state) } == 0).then(|| unsafe { std::ptr::read_unaligned(state[4..].as_ptr().cast()) });
        }
        if let (true, Some(p)) = (foreground, pads[0]) {
            for vk in pad_keys(&p) {
                now[vk as usize] = true;
            }
        }
    }
    let changes: Vec<(u32, bool)> = (1..255u32)
        .filter(|&vk| DOWN[vk as usize].swap(now[vk as usize], Ordering::Relaxed) != now[vk as usize])
        .map(|vk| (vk, now[vk as usize]))
        .collect();
    if !changes.is_empty() {
        let subs = SUBS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for &(vk, down) in &changes {
            for &(cb, user) in &subs {
                let _ = unsafe { crate::guard::call_mod(cb as *const c_void, vk as usize, down as usize, user) };
            }
        }
    }
    changes
}

/// "F7", "f12", "0x77" -> a virtual-key code.
pub fn parse_key(text: &str) -> Option<u32> {
    let t = text.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u32::from_str_radix(hex, 16).ok().filter(|&vk| (1..255).contains(&vk));
    }
    let n: u32 = t.strip_prefix(['F', 'f'])?.parse().ok()?;
    (1..=24).contains(&n).then_some(0x6F + n)
}
