//! The per-frame event: every `IDXGISwapChain::Present`/`Present1` in the
//! process (D3D10/11/12 games; Darner presents through DXGI too). The
//! functions are found in dxgi.dll's swap chain vtable, through a throwaway
//! D3D11 device and swap chain on a hidden window, and hooked through the
//! chained hooks, so other overlays hooking Present keep working.
//! With frame generation, generated frames are presented too: the event then
//! fires more than once per game frame.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW};

// The few D3D11/DXGI definitions needed (windows-sys has no COM APIs).
const DXGI_PRESENT_TEST: u32 = 1;
const D3D_DRIVER_TYPE_HARDWARE: i32 = 1;
const D3D11_SDK_VERSION: u32 = 7;
const DXGI_FORMAT_R8G8B8A8_UNORM: i32 = 28;
const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;

#[repr(C)]
struct DxgiSwapChainDesc {
    width: u32,
    height: u32,
    refresh: [u32; 2],
    format: i32,
    scanline_ordering: i32,
    scaling: i32,
    sample_count: u32,
    sample_quality: u32,
    usage: u32,
    buffer_count: u32,
    window: HWND,
    windowed: i32,
    swap_effect: i32, // 0 = DISCARD
    flags: u32,
}

#[link(name = "d3d11")]
unsafe extern "system" {
    fn D3D11CreateDeviceAndSwapChain(
        adapter: *mut c_void, driver: i32, software: *mut c_void, flags: u32, levels: *const i32, nlevels: u32,
        sdk: u32, desc: *const DxgiSwapChainDesc, swapchain: *mut *mut c_void, device: *mut *mut c_void,
        level: *mut i32, context: *mut *mut c_void,
    ) -> i32;
}

pub type Callback = unsafe extern "C" fn(swapchain: *mut c_void, user: *mut c_void);

struct Sub(Callback, usize);
static SUBS: Mutex<Vec<Sub>> = Mutex::new(Vec::new());
static HOOKED: OnceLock<Result<(), String>> = OnceLock::new();
static ORIG_PRESENT: AtomicUsize = AtomicUsize::new(0);
static ORIG_PRESENT1: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // Present1 may run Present internally (or the other way): fire once.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

pub fn subscribe(cb: Callback, user: *mut c_void) -> Result<(), String> {
    HOOKED.get_or_init(install).clone()?;
    SUBS.lock().unwrap_or_else(|e| e.into_inner()).push(Sub(cb, user as usize));
    Ok(())
}

fn fire(swapchain: *mut c_void, flags: u32) -> bool {
    if flags & DXGI_PRESENT_TEST != 0 || INSIDE.with(|i| i.replace(true)) {
        return false;
    }
    // Copied so a callback may subscribe without deadlocking.
    let subs: Vec<(Callback, usize)> = SUBS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|s| (s.0, s.1)).collect();
    for (cb, user) in subs {
        let _ = unsafe { crate::guard::call_mod(cb as *const c_void, swapchain as usize, user, 0) };
    }
    true
}

fn around<R>(this: *mut c_void, flags: u32, call: impl FnOnce() -> R) -> R {
    let fired = fire(this, flags);
    let r = call();
    if fired {
        INSIDE.with(|i| i.set(false));
    }
    r
}

type Present = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
type Present1 = unsafe extern "system" fn(*mut c_void, u32, u32, *const c_void) -> i32;

fn load<F: Copy>(slot: &AtomicUsize) -> F {
    let f = slot.load(Ordering::Acquire);
    unsafe { std::mem::transmute_copy(&f) }
}

// Inline hooks on dxgi's functions: go on to the next hook down.
unsafe extern "system" fn present(this: *mut c_void, sync: u32, flags: u32) -> i32 {
    around(this, flags, || unsafe { load::<Present>(&ORIG_PRESENT)(this, sync, flags) })
}
unsafe extern "system" fn present1(this: *mut c_void, sync: u32, flags: u32, params: *const c_void) -> i32 {
    around(this, flags, || unsafe { load::<Present1>(&ORIG_PRESENT1)(this, sync, flags, params) })
}

// Vtable entries: go on to whatever the vtable held, so other tools' inline
// hooks on the functions (overlays) still run.
static VT_PRESENT: AtomicUsize = AtomicUsize::new(0);
static VT_PRESENT1: AtomicUsize = AtomicUsize::new(0);
unsafe extern "system" fn vt_present(this: *mut c_void, sync: u32, flags: u32) -> i32 {
    around(this, flags, || unsafe { load::<Present>(&VT_PRESENT)(this, sync, flags) })
}
unsafe extern "system" fn vt_present1(this: *mut c_void, sync: u32, flags: u32, params: *const c_void) -> i32 {
    around(this, flags, || unsafe { load::<Present1>(&VT_PRESENT1)(this, sync, flags, params) })
}

/// Points vtable entry `entry` at `to`, keeping the old value in `old`.
unsafe fn patch_vtable(entry: *mut usize, to: usize, old: &AtomicUsize) -> Result<(), String> {
    old.store(unsafe { entry.read_volatile() }, Ordering::Release);
    let mut prot = 0;
    if unsafe { VirtualProtect(entry.cast(), 8, PAGE_READWRITE, &mut prot) } == 0 {
        return Err(format!("VirtualProtect on the swap chain vtable: {}", std::io::Error::last_os_error()));
    }
    unsafe {
        (*(entry as *const AtomicUsize)).store(to, Ordering::SeqCst);
        VirtualProtect(entry.cast(), 8, prot, &mut prot);
    }
    Ok(())
}

/// Runs `f` with a throwaway 64x64 swap chain.
fn with_swapchain<R>(f: impl FnOnce(*mut c_void) -> R) -> Result<R, String> {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_OVERLAPPEDWINDOW, 0, 0, 64, 64,
            std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
    };
    if hwnd.is_null() {
        return Err(format!("CreateWindowEx: {}", std::io::Error::last_os_error()));
    }
    let desc = DxgiSwapChainDesc {
        width: 64,
        height: 64,
        refresh: [0, 0],
        format: DXGI_FORMAT_R8G8B8A8_UNORM,
        scanline_ordering: 0,
        scaling: 0,
        sample_count: 1,
        sample_quality: 0,
        usage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        buffer_count: 1,
        window: hwnd,
        windowed: 1,
        swap_effect: 0,
        flags: 0,
    };
    let (mut swapchain, mut device, mut context) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    let hr = unsafe {
        D3D11CreateDeviceAndSwapChain(std::ptr::null_mut(), D3D_DRIVER_TYPE_HARDWARE, std::ptr::null_mut(), 0,
            std::ptr::null(), 0, D3D11_SDK_VERSION, &desc, &mut swapchain, &mut device, std::ptr::null_mut(), &mut context)
    };
    let result = if hr < 0 {
        Err(format!("D3D11CreateDeviceAndSwapChain: {hr:#x}"))
    } else {
        Ok(f(swapchain))
    };
    for com in [swapchain, context, device] {
        if !com.is_null() {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(vtable(com, 2)) };
            unsafe { release(com) };
        }
    }
    unsafe { DestroyWindow(hwnd) };
    result
}

fn vtable(com: *mut c_void, i: usize) -> usize {
    unsafe { *(*(com as *const *const usize)).add(i) }
}

/// Hooks both ways: overlays such as RivaTuner rewrite inline hooks on
/// Present (they would silently drop ours), and a swap chain of another class
/// would not use this vtable. The INSIDE guard makes a frame fire once.
fn install() -> Result<(), String> {
    // IDXGISwapChain vtable: 8 = Present; IDXGISwapChain1: 22 = Present1 (DXGI 1.2, Windows 8+).
    let (vt, p, p1) = with_swapchain(|sc| (unsafe { *(sc as *const *mut usize) }, vtable(sc, 8), vtable(sc, 22)))?;
    unsafe {
        crate::hooks::hook(p, present as *const () as usize, "viloader", ORIG_PRESENT.as_ptr())?;
        crate::hooks::hook(p1, present1 as *const () as usize, "viloader", ORIG_PRESENT1.as_ptr())?;
        patch_vtable(vt.add(8), vt_present as *const () as usize, &VT_PRESENT)?;
        patch_vtable(vt.add(22), vt_present1 as *const () as usize, &VT_PRESENT1)?;
    }
    Ok(())
}

/// For tests: presents a new swap chain twice, and once with DXGI_PRESENT_TEST.
#[cfg(test)]
pub fn tests_swapchain_present_twice() -> (i32, ()) {
    with_swapchain(|sc| {
        let present: unsafe extern "system" fn(*mut c_void, u32, u32) -> i32 = unsafe { std::mem::transmute(vtable(sc, 8)) };
        let a = unsafe { present(sc, 0, 0) };
        let b = unsafe { present(sc, 0, DXGI_PRESENT_TEST) };
        let c = unsafe { present(sc, 0, 0) };
        (a.min(b).min(c), ())
    })
    .unwrap()
}
