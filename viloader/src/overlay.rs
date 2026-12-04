//! The overlay: a click-through window kept over the game window and drawn with GDI, so it does not depend on
//! the game's graphics API (or on Darner, or on other overlays). It shows how many mods loaded, the list of
//! mods on the menu key, mods' notifications and what mods draw with `draw_*`.
//!
//! It runs on VILoader's UI thread, which also polls the input ([`crate::input`]) every 10 ms. The picture is
//! drawn again only when it changes.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BLENDFUNCTION,
    ClientToScreen, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_SEMIBOLD, FillRect, GdiFlush, GetStockObject,
    GetTextExtentPoint32W, HBITMAP, HDC, HFONT, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClientRect, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::mods::{self, Status};

/// One thing to draw; coordinates and sizes are fractions of the game window.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Rect { x: f32, y: f32, w: f32, h: f32, argb: u32 },
    Text { x: f32, y: f32, size: f32, argb: u32, text: String },
    /// `width` is a fraction of the window's height.
    Line { x0: f32, y0: f32, x1: f32, y1: f32, width: f32, argb: u32 },
    /// Lines in a box whose bottom right corner is at (x, y), each line in its colour.
    Panel { x: f32, y: f32, size: f32, bg: u32, lines: Vec<(String, u32)> },
}

struct Draw {
    owner: String,
    building: Vec<Cmd>,
    shown: Vec<Cmd>,
}

static DRAWS: Mutex<Vec<Draw>> = Mutex::new(Vec::new());
static NOTES: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
/// The game's window (HWND), 0 until found.
pub static GAME_WINDOW: AtomicUsize = AtomicUsize::new(0);

/// How long "VILoader <version> - N mods loaded" stays after the game window appears.
const BANNER: Duration = Duration::from_secs(6);
const TEXT_SIZE: f32 = 0.022;
const WHITE: u32 = 0xFFF0F0F0;
const GREEN: u32 = 0xFF7EE07E;
const GREY: u32 = 0xFFB4B4B4;
const RED: u32 = 0xFFFF7070;
const YELLOW: u32 = 0xFFFFE070;
const BACKGROUND: u32 = 0xB4101014;

fn draws() -> std::sync::MutexGuard<'static, Vec<Draw>> {
    DRAWS.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_draw(owner: &str, f: impl FnOnce(&mut Draw)) {
    let mut all = draws();
    let at = match all.iter().position(|d| d.owner == owner) {
        Some(at) => at,
        None => {
            all.push(Draw { owner: owner.into(), building: Vec::new(), shown: Vec::new() });
            all.len() - 1
        }
    };
    f(&mut all[at]);
}

pub fn begin(owner: &str) {
    with_draw(owner, |d| d.building.clear());
}

/// shortcut: at most 4096 commands per mod and frame, against a mod that never calls draw_end.
pub fn push(owner: &str, cmd: Cmd) {
    with_draw(owner, |d| {
        if d.building.len() < 4096 {
            d.building.push(cmd)
        }
    });
}

pub fn end(owner: &str) {
    with_draw(owner, |d| d.shown = std::mem::take(&mut d.building));
}

/// Drops a mod's drawing (it crashed).
pub fn forget(owner: &str) {
    draws().retain(|d| d.owner != owner);
}

pub fn notify(text: &str, seconds: f32) {
    let until = Instant::now() + Duration::from_secs_f32(seconds.clamp(0.5, 60.0));
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    notes.push((text.chars().take(200).collect(), until));
    let n = notes.len();
    notes.drain(..n.saturating_sub(6)); // the newest six
}

fn key_name(vk: u32) -> String {
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("key {vk:#04x}"),
    }
}

/// The overlay's own lines at the bottom right: notifications, and the start banner.
pub fn own_lines(banner: bool, now: Instant) -> Vec<(String, u32)> {
    let mut lines: Vec<(String, u32)> = {
        let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
        notes.retain(|(_, until)| *until > now);
        notes.iter().map(|(t, _)| (t.clone(), YELLOW)).collect()
    };
    if banner {
        lines.push((format!("VILoader {}  -  {}", env!("CARGO_PKG_VERSION"), mods::summary()), WHITE));
    }
    lines
}

/// What the menu shows: the mods, then the game APIs (the order the selection moves in).
fn menu_entries() -> Vec<mods::Mod> {
    let mut all = mods::list();
    all.sort_by_key(|m| m.game_api);
    all
}

fn short_status(m: &mods::Mod) -> (String, u32) {
    match &m.status {
        Status::Running if m.api => ("running".into(), GREEN),
        Status::Running => ("plain DLL".into(), GREY),
        Status::LoadFailed(_) => ("could not load".into(), RED),
        Status::InitFailed(code) => (format!("init failed ({code})"), RED),
        Status::Crashed(_) => ("crashed, turned off".into(), RED),
    }
}

fn details(m: &mods::Mod) -> Vec<(String, u32)> {
    let kind = match (m.game_api, m.api) {
        (true, _) => "game API (from the VILoader folder)",
        (false, true) => "VILoader mod",
        (false, false) => "plain DLL: runs on its own, without the VILoader API",
    };
    let (status, color) = match &m.status {
        Status::Running => ("running".to_string(), GREEN),
        Status::LoadFailed(e) => (format!("could not load: {e}"), RED),
        Status::InitFailed(code) => (format!("its vi_mod_init returned {code}"), RED),
        Status::Crashed(what) => (format!("crashed ({what}); its hooks were removed"), RED),
    };
    let mut lines = vec![(m.file.clone(), WHITE), (kind.into(), GREY), (status.chars().take(90).collect(), color)];
    if m.api {
        let hooks = crate::hooks::count_owner(&m.name);
        lines.push((format!("{hooks} hook{} in the game", if hooks == 1 { "" } else { "s" }), GREY));
        let shared = crate::published_by(&m.name);
        if !shared.is_empty() {
            lines.push((format!("shares: {}", shared.join(", ")), GREY));
        }
    }
    lines
}

const MENU_X: f32 = 0.03;
const MENU_W: f32 = 0.34;
const ROW: f32 = 0.034;
const ACCENT: u32 = 0xFFE8A33D;

/// The menu (the menu key): a panel at the left with every mod and game API, the selected one's details below.
pub fn menu(selected: usize, menu_key: u32) -> Vec<Cmd> {
    let entries = menu_entries();
    let mut body = Vec::new();
    let x = MENU_X;
    let mut y = 0.10;
    let top = y;
    let text = |x: f32, y: f32, size: f32, argb: u32, t: &str| Cmd::Text { x, y, size, argb, text: t.into() };
    body.push(text(x + 0.015, y + 0.014, 0.036, WHITE, "VILoader"));
    body.push(text(x + 0.115, y + 0.027, 0.02, GREY, env!("CARGO_PKG_VERSION")));
    y += 0.06;
    body.push(text(x + 0.015, y, 0.019, GREY, &mods::summary()));
    y += 0.04;
    let selected = selected.min(entries.len().saturating_sub(1));
    for (section, game_api) in [("MODS", false), ("GAME APIs", true)] {
        let count = entries.iter().filter(|m| m.game_api == game_api).count();
        if game_api && count == 0 {
            continue;
        }
        body.push(text(x + 0.015, y, 0.017, ACCENT, &format!("{section}  {count}")));
        y += 0.03;
        if count == 0 {
            body.push(text(x + 0.03, y + 0.004, 0.02, GREY, "nothing in the mods folder"));
            y += ROW;
        }
        for (i, m) in entries.iter().enumerate().filter(|(_, m)| m.game_api == game_api) {
            if i == selected {
                body.push(Cmd::Rect { x: x + 0.008, y, w: MENU_W - 0.016, h: ROW, argb: 0x30FFFFFF });
                body.push(Cmd::Rect { x: x + 0.008, y, w: 0.003, h: ROW, argb: ACCENT });
            }
            let (status, color) = short_status(m);
            body.push(Cmd::Rect { x: x + 0.02, y: y + ROW / 2.0 - 0.005, w: 0.0055, h: 0.01, argb: color });
            body.push(text(x + 0.034, y + 0.005, 0.021, WHITE, &m.name.chars().take(28).collect::<String>()));
            body.push(text(x + 0.2, y + 0.007, 0.018, color, &status));
            y += ROW;
        }
        y += 0.012;
    }
    if let Some(m) = entries.get(selected) {
        body.push(Cmd::Rect { x: x + 0.015, y, w: MENU_W - 0.03, h: 0.0015, argb: 0x40FFFFFF });
        y += 0.012;
        for (line, color) in details(m) {
            body.push(text(x + 0.015, y, 0.018, color, &line));
            y += 0.026;
        }
        y += 0.01;
    }
    body.push(text(x + 0.015, y, 0.016, GREY, &format!("Up / Down: select      {}: close", key_name(menu_key))));
    y += 0.035;
    let mut cmds = vec![
        Cmd::Rect { x, y: top, w: MENU_W, h: y - top, argb: 0xE0121216 },
        Cmd::Rect { x, y: top, w: MENU_W, h: 0.004, argb: ACCENT },
    ];
    cmds.extend(body);
    cmds
}

/// Everything to draw now: the mods' drawings, the menu, then the overlay's own lines at the bottom right.
fn scene(menu_at: Option<usize>, banner: bool, menu_key: u32) -> Vec<Cmd> {
    let mut cmds: Vec<Cmd> = draws().iter().flat_map(|d| d.shown.iter().cloned()).collect();
    if let Some(selected) = menu_at {
        cmds.extend(menu(selected, menu_key));
    }
    let lines = own_lines(banner && menu_at.is_none(), Instant::now());
    if !lines.is_empty() {
        cmds.push(Cmd::Panel { x: 0.985, y: 0.965, size: TEXT_SIZE, bg: BACKGROUND, lines });
    }
    cmds
}

// ---------------------------------------------------------------- drawing

/// `argb` over the premultiplied pixel `dst`, at `coverage` (0-255).
pub fn blend(dst: &mut u32, argb: u32, coverage: u32) {
    let a = (argb >> 24) * coverage / 255;
    if a == 0 {
        return;
    }
    let mut out = a << 24;
    for shift in [16, 8, 0] {
        let s = ((argb >> shift) & 0xFF) * a / 255;
        let d = (*dst >> shift) & 0xFF;
        out |= (s + d * (255 - a) / 255).min(255) << shift;
    }
    let da = *dst >> 24;
    out = (out & 0x00FF_FFFF) | ((a + da * (255 - a) / 255).min(255) << 24);
    *dst = out;
}

/// A premultiplied 32-bit picture, and a mask GDI draws text into (its coverage then blended with the colour).
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    mask_dc: HDC,
    mask_bitmap: HBITMAP,
    mask: *mut u32,
    fonts: Vec<(i32, HFONT)>,
}

fn dib(w: i32, h: i32) -> Option<(HDC, HBITMAP, *mut u32)> {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h, // top-down
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
    if dc.is_null() || bitmap.is_null() || bits.is_null() {
        unsafe { DeleteDC(dc) };
        return None;
    }
    unsafe { SelectObject(dc, bitmap) };
    Some((dc, bitmap, bits.cast()))
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        let (w, h) = (w.max(1), h.max(1));
        let (dc, bitmap, bits) = dib(w, h)?;
        let (mask_dc, mask_bitmap, mask) = dib(w, h)?;
        unsafe {
            SetBkMode(mask_dc, TRANSPARENT as i32);
            SetTextColor(mask_dc, 0x00FF_FFFF);
        }
        Some(Canvas { w, h, dc, bitmap, bits, mask_dc, mask_bitmap, mask, fonts: Vec::new() })
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    fn font(&mut self, px: i32) -> HFONT {
        if let Some(&(_, f)) = self.fonts.iter().find(|(p, _)| *p == px) {
            return f;
        }
        let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
        let f = unsafe {
            CreateFontW(-px, 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32, DEFAULT_PITCH as u32, face.as_ptr())
        };
        self.fonts.push((px, f));
        f
    }

    fn measure(&mut self, text: &[u16], px: i32) -> (i32, i32) {
        let font = self.font(px);
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            SelectObject(self.mask_dc, font);
            GetTextExtentPoint32W(self.mask_dc, text.as_ptr(), text.len() as i32, &mut size);
        }
        (size.cx, size.cy.max(px))
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, argb: u32) {
        let (x0, y0) = (x.clamp(0, self.w), y.clamp(0, self.h));
        let (x1, y1) = ((x + w).clamp(0, self.w), (y + h).clamp(0, self.h));
        let stride = self.w as usize;
        let px = self.pixels();
        for row in y0..y1 {
            for p in &mut px[row as usize * stride + x0 as usize..row as usize * stride + x1 as usize] {
                blend(p, argb, 255);
            }
        }
    }

    pub fn text(&mut self, x: i32, y: i32, px: i32, argb: u32, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let (tw, th) = self.measure(&wide, px);
        let (x0, y0) = (x.clamp(0, self.w), y.clamp(0, self.h));
        let (x1, y1) = ((x + tw).clamp(0, self.w), (y + th).clamp(0, self.h));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let area = RECT { left: x0, top: y0, right: x1, bottom: y1 };
        unsafe {
            FillRect(self.mask_dc, &area, GetStockObject(BLACK_BRUSH));
            TextOutW(self.mask_dc, x, y, wide.as_ptr(), wide.len() as i32);
            GdiFlush();
        }
        let stride = self.w as usize;
        let mask = unsafe { std::slice::from_raw_parts(self.mask, (self.w * self.h) as usize) };
        let out = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) };
        for row in y0 as usize..y1 as usize {
            for col in x0 as usize..x1 as usize {
                let i = row * stride + col;
                let coverage = mask[i] & 0xFF;
                if coverage != 0 {
                    blend(&mut out[i], argb, coverage);
                }
            }
        }
    }

    pub fn draw(&mut self, cmds: &[Cmd]) {
        self.pixels().fill(0);
        let (fw, fh) = (self.w as f32, self.h as f32);
        for cmd in cmds {
            match cmd {
                Cmd::Rect { x, y, w, h, argb } => {
                    self.rect((x * fw) as i32, (y * fh) as i32, (w * fw).round() as i32, (h * fh).round() as i32, *argb)
                }
                Cmd::Text { x, y, size, argb, text } => {
                    self.text((x * fw) as i32, (y * fh) as i32, ((size * fh) as i32).max(6), *argb, text)
                }
                Cmd::Line { x0, y0, x1, y1, width, argb } => {
                    let (ax, ay, bx, by) = (x0 * fw, y0 * fh, x1 * fw, y1 * fh);
                    let w = ((width * fh).round() as i32).max(1);
                    // Squares stamped along the line; each pixel blended once, so translucent lines stay even.
                    let steps = (bx - ax).abs().max((by - ay).abs()).ceil().max(1.0) as i32;
                    let mut hit = std::collections::BTreeSet::new();
                    for i in 0..=steps {
                        let t = i as f32 / steps as f32;
                        let (px, py) = ((ax + (bx - ax) * t) as i32 - w / 2, (ay + (by - ay) * t) as i32 - w / 2);
                        for y in py.max(0)..(py + w).min(self.h) {
                            for x in px.max(0)..(px + w).min(self.w) {
                                hit.insert((y * self.w + x) as usize);
                            }
                        }
                    }
                    let out = self.pixels();
                    for i in hit {
                        blend(&mut out[i], *argb, 255);
                    }
                }
                Cmd::Panel { x, y, size, bg, lines } => {
                    let px = ((size * fh) as i32).max(10);
                    let pad = px / 2;
                    let sizes: Vec<_> = lines.iter().map(|(t, _)| self.measure(&t.encode_utf16().collect::<Vec<_>>(), px)).collect();
                    let width = sizes.iter().map(|s| s.0).max().unwrap_or(0) + 2 * pad;
                    let height = sizes.iter().map(|s| s.1).sum::<i32>() + 2 * pad;
                    let (left, top) = ((x * fw) as i32 - width, (y * fh) as i32 - height);
                    self.rect(left, top, width, height, *bg);
                    let mut at = top + pad;
                    for ((text, color), (_, lh)) in lines.iter().zip(sizes) {
                        self.text(left + pad, at, px, *color, text);
                        at += lh;
                    }
                }
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            for (_, f) in &self.fonts {
                DeleteObject(*f);
            }
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
            DeleteDC(self.mask_dc);
            DeleteObject(self.mask_bitmap);
        }
    }
}

// ---------------------------------------------------------------- the window and the UI thread

/// The largest visible top-level window of this process, other than `except`.
fn find_game_window(except: HWND) -> HWND {
    struct Search {
        pid: u32,
        except: HWND,
        best: HWND,
        area: i64,
    }
    unsafe extern "system" fn each(w: HWND, l: LPARAM) -> i32 {
        let s = unsafe { &mut *(l as *mut Search) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        if pid == s.pid && w != s.except && unsafe { IsWindowVisible(w) } != 0 {
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(w, &mut r) };
            let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            if area > s.area {
                (s.best, s.area) = (w, area);
            }
        }
        1
    }
    let mut s = Search { pid: unsafe { GetCurrentProcessId() }, except, best: std::ptr::null_mut(), area: 0 };
    unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
    s.best
}

/// The game window's client area on the screen, if it is in front and not minimised.
fn client_on_screen(game: HWND) -> Option<RECT> {
    if game.is_null() || unsafe { IsWindow(game) } == 0 || unsafe { IsIconic(game) } != 0 || unsafe { GetForegroundWindow() } != game {
        return None;
    }
    let mut r: RECT = unsafe { std::mem::zeroed() };
    let mut origin = POINT { x: 0, y: 0 };
    unsafe {
        GetClientRect(game, &mut r);
        ClientToScreen(game, &mut origin);
    }
    (r.right > 0 && r.bottom > 0).then(|| RECT { left: origin.x, top: origin.y, right: origin.x + r.right, bottom: origin.y + r.bottom })
}

fn create_window() -> HWND {
    let class: Vec<u16> = "VILoaderOverlay\0".encode_utf16().collect();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: instance, lpszClassName: class.as_ptr(), ..unsafe { std::mem::zeroed() } };
    unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 1, 1,
            std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
        )
    }
}

/// Starts the UI thread: input polling always, the overlay if `show`.
pub fn start(menu_key: u32, show: bool) {
    let spawned = std::thread::Builder::new().name("viloader-ui".into()).spawn(move || ui(menu_key, show));
    if let Err(e) = spawned {
        crate::log(&format!("VILoader: no UI thread: {e}"));
    }
}

fn ui(menu_key: u32, show: bool) {
    let mut window: HWND = std::ptr::null_mut();
    let mut canvas: Option<Canvas> = None;
    let mut visible = false;
    let mut last: Option<(Vec<Cmd>, (i32, i32, i32, i32))> = None;
    let mut game: HWND = std::ptr::null_mut();
    let mut first_seen: Option<Instant> = None;
    let mut list_open = false;
    let mut selected = 0usize;
    for tick in 0u64.. {
        let each_second = tick % 100 == 0;
        if each_second && (game.is_null() || unsafe { IsWindow(game) } == 0) {
            game = find_game_window(window);
            GAME_WINDOW.store(game as usize, Ordering::Relaxed);
            if !game.is_null() && first_seen.is_none() {
                first_seen = Some(Instant::now());
            }
        }
        let area = client_on_screen(game);
        for (vk, down) in crate::input::poll(area.is_some(), each_second) {
            if !show || !down {
                continue;
            }
            match vk {
                _ if vk == menu_key => list_open = !list_open,
                0x26 | 0xCB if list_open => selected = selected.saturating_sub(1), // up, d-pad up
                0x28 | 0xCC if list_open => selected = (selected + 1).min(mods::list().len().saturating_sub(1)),
                _ => {}
            }
        }
        if show && tick % 3 == 0 {
            if window.is_null() {
                window = create_window();
            }
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&msg) };
            }
            let banner = first_seen.is_some_and(|t| t.elapsed() < BANNER);
            let now = match area {
                Some(r) => Some((scene(list_open.then_some(selected), banner, menu_key), (r.left, r.top, r.right - r.left, r.bottom - r.top))),
                None => None,
            };
            let now = now.filter(|(cmds, _)| !cmds.is_empty());
            if now != last {
                match &now {
                    Some((cmds, (x, y, w, h))) if !window.is_null() => {
                        if canvas.as_ref().is_none_or(|c| (c.w, c.h) != (*w, *h)) {
                            canvas = Canvas::new(*w, *h);
                        }
                        if let Some(c) = canvas.as_mut() {
                            c.draw(cmds);
                            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                            let (pos, size, src) = (POINT { x: *x, y: *y }, SIZE { cx: *w, cy: *h }, POINT { x: 0, y: 0 });
                            unsafe { UpdateLayeredWindow(window, std::ptr::null_mut(), &pos, &size, c.dc, &src, 0, &blend, ULW_ALPHA) };
                            if !visible {
                                unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
                                visible = true;
                            }
                        }
                    }
                    _ => {
                        if visible {
                            unsafe { ShowWindow(window, SW_HIDE) };
                            visible = false;
                        }
                    }
                }
                last = now;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
