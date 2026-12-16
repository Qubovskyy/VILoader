use super::*;
use std::sync::atomic::AtomicU32;
use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};

fn api(name: &str) -> &'static ViApi {
    Box::leak(Box::new(make_api(name, &mods_dir())))
}

#[test]
fn config_defaults_profiles_and_errors() {
    let c = Config::parse("", "game.exe").unwrap();
    assert_eq!((c.mods_dir.as_str(), c.game_module.as_str(), &c.start), ("mods", "", &Start::Entry));
    let d = Config::parse("", "Darner.exe").unwrap();
    assert_eq!((d.game_module.as_str(), &d.start), ("darner-image-", &Start::Thread("title-main".into())));
    let l = Config::parse("", "larp.exe").unwrap();
    assert_eq!((l.game_module.as_str(), &l.start), ("larp-image-", &Start::Thread("title-main".into())));
    let v = Config::parse("", "vodka.exe").unwrap();
    assert_eq!((v.game_module.as_str(), &v.start), ("larp-image-", &Start::Thread("title-main".into())));
    let e = Config::parse("[loader]\n; comment\nmods_dir = plugins\nstart = thread: Main Thread ; why\ngame_module=\n", "darner.exe").unwrap();
    assert_eq!((e.mods_dir.as_str(), e.game_module.as_str(), &e.start), ("plugins", "", &Start::Thread("Main Thread".into())));
    assert_eq!(Config::parse("start=NOW", "x.exe").unwrap().start, Start::Now);
    assert!(Config::parse("start=later", "x.exe").is_err());
    assert!(Config::parse("bogus=1", "x.exe").is_err());
    assert!(Config::parse("no equals", "x.exe").is_err());
    assert_eq!((c.overlay, c.menu_key), (true, 0x76));
    assert_eq!((c.api_dir.as_str(), Config::parse("api_dir = apis", "x.exe").unwrap().api_dir.as_str()), ("VILoader", "apis"));
    let o = Config::parse("overlay = off
menu_key = F12", "x.exe").unwrap();
    assert_eq!((o.overlay, o.menu_key), (false, 0x7B));
    assert_eq!(Config::parse("menu_key = 0x2D", "x.exe").unwrap().menu_key, 0x2D);
    assert!(Config::parse("menu_key = F25", "x.exe").is_err());
    assert!(Config::parse("overlay = maybe", "x.exe").is_err());
}

#[test]
fn patterns_parse_and_match() {
    assert_eq!(parse_pattern("48 8B ?? 05 ?"), Some(vec![Some(0x48), Some(0x8B), None, Some(5), None]));
    assert_eq!(parse_pattern("48 8G"), None);
    assert_eq!(parse_pattern("?? ??"), None);
    let hay = [0x00, 0x48, 0x8B, 0x77, 0x05, 0x48, 0x8B];
    assert_eq!(find(&hay, &parse_pattern("48 8B ?? 05").unwrap()), Some(1));
    assert_eq!(find(&hay, &parse_pattern("48 8B ?? 06").unwrap()), None);
    assert_eq!(find(&hay[..2], &parse_pattern("48 8B ?? 05").unwrap()), None);
}

#[test]
fn thread_name_compare() {
    let name = wide("title-main");
    assert!(unsafe { wide_eq(wide("title-main").as_ptr(), &name) });
    assert!(!unsafe { wide_eq(wide("title").as_ptr(), &name) });
    assert!(!unsafe { wide_eq(wide("title-main2").as_ptr(), &name) });
}

#[test]
fn pattern_scan_skips_unreadable_pages_and_reads_fail_safely() {
    let page = 4096;
    let mem = unsafe { VirtualAlloc(std::ptr::null(), 3 * page, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
    assert_ne!(mem, 0);
    unsafe { *((mem + 2 * page + 7) as *mut [u8; 3]) = [0xDE, 0xAD, 0xBE] };
    let mut old = 0;
    unsafe { VirtualProtect((mem + page) as *const c_void, page, PAGE_NOACCESS, &mut old) };
    let pattern = c"DE ?? BE";
    assert_eq!(unsafe { api_find_pattern(mem, 3 * page, pattern.as_ptr()) }, mem + 2 * page + 7);
    assert_eq!(unsafe { api_find_pattern(mem, 2 * page, pattern.as_ptr()) }, 0);
    let mut buf = [0u8; 3];
    assert_eq!(unsafe { api_read_memory(mem + 2 * page + 7, buf.as_mut_ptr().cast(), 3) }, VI_OK);
    assert_eq!(buf, [0xDE, 0xAD, 0xBE]);
    assert_eq!(unsafe { api_read_memory(mem + page, buf.as_mut_ptr().cast(), 3) }, VI_E_FAILED);
}

// Three mods hook the same function; each adds its digit to the result.
#[inline(never)]
extern "C" fn base_fn(x: u32) -> u32 {
    std::hint::black_box(x)
}
static ORIG: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
fn call_orig(i: usize, x: u32) -> u32 {
    let f: extern "C" fn(u32) -> u32 = unsafe { std::mem::transmute(ORIG[i].load(Ordering::SeqCst)) };
    f(x)
}
extern "C" fn layer0(x: u32) -> u32 { call_orig(0, x) * 10 + 1 }
extern "C" fn layer1(x: u32) -> u32 { call_orig(1, x) * 10 + 2 }
extern "C" fn layer2(x: u32) -> u32 { call_orig(2, x) * 10 + 3 }

#[test]
fn hooks_chain_and_unhook_in_any_order() {
    let target = base_fn as *const () as usize;
    let call: extern "C" fn(u32) -> u32 = std::hint::black_box(base_fn);
    let layers = [layer0 as *const c_void, layer1 as *const c_void, layer2 as *const c_void];
    let mut ids = Vec::new();
    for (i, d) in layers.iter().enumerate() {
        let id = unsafe { api_hook(api(&format!("m{i}")), target, *d, ORIG[i].as_ptr().cast()) };
        assert!(id > 0);
        ids.push(id);
    }
    assert_eq!(call(9), 9123); // base, then layer 0, 1, 2 on the way out
    assert_eq!(unsafe { api_unhook(ids[1]) }, VI_OK); // middle
    assert_eq!(call(9), 913);
    assert_eq!(unsafe { api_unhook(ids[2]) }, VI_OK); // top
    assert_eq!(call(9), 91);
    assert_eq!(unsafe { api_unhook(ids[2]) }, VI_E_ARGS); // twice
    assert_eq!(unsafe { api_unhook(ids[0]) }, VI_OK); // last
    assert_eq!(call(9), 9);
    let id = unsafe { api_hook(api("m1"), target, layers[1], ORIG[1].as_ptr().cast()) }; // again
    assert!(id > 0);
    assert_eq!(call(9), 92);
    assert_eq!(unsafe { api_unhook(id) }, VI_OK);
}

#[test]
fn writes_change_readonly_bytes_and_overlaps_are_conflicts() {
    static DATA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8]; // in .rdata
    let at = DATA.as_ptr() as usize;
    assert_eq!(unsafe { api_write_memory(api("a"), at + 1, [9u8, 9].as_ptr().cast(), 2) }, VI_OK);
    assert_eq!(unsafe { std::ptr::read_volatile(&DATA) }, [1, 9, 9, 4, 5, 6, 7, 8]);
    assert!(hooks::claim_write(at + 2, 4, "a").is_empty()); // own patch: fine
    assert_eq!(hooks::claim_write(at + 2, 4, "b").len(), 2); // a's two patches
    assert!(hooks::claim_write(at + 6, 2, "c").is_empty());
}

#[test]
fn registry_publish_lookup_and_name_clash() {
    let mut value = 5u32;
    let p = (&raw mut value).cast::<c_void>();
    assert_eq!(unsafe { api_publish(api("a"), c"test.value".as_ptr(), p) }, VI_OK);
    assert_eq!(unsafe { api_publish(api("b"), c"test.value".as_ptr(), std::ptr::null_mut()) }, VI_E_TAKEN);
    assert_eq!(unsafe { api_lookup(c"test.value".as_ptr()) }, p);
    assert!(unsafe { api_lookup(c"test.none".as_ptr()) }.is_null());
}

#[test]
fn module_info_of_a_system_dll() {
    let (mut base, mut size) = (0, 0);
    assert_eq!(unsafe { api_module_info(c"kernel32.dll".as_ptr(), &mut base, &mut size) }, VI_OK);
    assert!(base != 0 && size != 0);
    assert_eq!(unsafe { api_module_info(c"no-such.dll".as_ptr(), &mut base, &mut size) }, VI_E_FAILED);
}

static FRAMES: AtomicU32 = AtomicU32::new(0);
unsafe extern "C" fn count_frame(_: *mut c_void, user: *mut c_void) {
    assert_eq!(user as usize, 42);
    FRAMES.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn present_event_fires_once_per_present() {
    if unsafe { api_on_present(api("p"), count_frame, 42 as *mut c_void) } != VI_OK {
        eprintln!("no D3D11 hardware device here: present test skipped");
        return;
    }
    // A second swap chain of our own: its Present goes through dxgi.dll's hooked one.
    let (present, _) = present::tests_swapchain_present_twice();
    assert!(present >= 0);
    assert_eq!(FRAMES.load(Ordering::SeqCst), 2);
}

static CRASHES: AtomicU32 = AtomicU32::new(0);

#[inline(never)]
extern "C" fn crashing(_: usize) -> usize {
    CRASHES.fetch_add(1, Ordering::SeqCst);
    unsafe { std::ptr::read_volatile(std::hint::black_box(0x10usize) as *const u8) as usize }
}

#[inline(never)]
extern "C" fn hooked_by_crashy(x: u32) -> u32 {
    std::hint::black_box(x) + 1
}
extern "C" fn crashy_detour(x: u32) -> u32 {
    x + 100
}

#[test]
fn a_crash_turns_its_mod_off_and_removes_its_hooks() {
    let f = crashing as *const () as usize;
    mods::add(mods::Mod { name: "crashy".into(), file: "crashy.dll".into(), base: f, size: 1, api: true, game_api: false, status: mods::Status::Running });
    let target = hooked_by_crashy as *const () as usize;
    let mut original = 0usize;
    unsafe { hooks::hook(target, crashy_detour as *const () as usize, "crashy", &mut original) }.unwrap();
    assert_eq!(hooked_by_crashy(1), 101);

    let mut ret = 7;
    assert_eq!(unsafe { api_call_guarded(f as *const c_void, 0, 0, 0, &mut ret) }, VI_E_CRASHED);
    assert_eq!((CRASHES.load(Ordering::SeqCst), ret), (1, 7));
    assert!(mods::is_off("crashy"));
    assert_eq!(hooked_by_crashy(1), 2, "its hook is gone");
    // Off now: not called again.
    assert_eq!(unsafe { api_call_guarded(f as *const c_void, 0, 0, 0, &mut ret) }, VI_E_CRASHED);
    assert_eq!(CRASHES.load(Ordering::SeqCst), 1);
    // A function of no mod's returns normally through the guard.
    assert_eq!(unsafe { api_call_guarded(hooked_by_crashy as *const c_void, 41, 0, 0, &mut ret) }, VI_OK);
    assert_eq!(ret as u32, 42);
}

#[test]
fn keys_parse_and_pads_map_to_gamepad_keys() {
    assert_eq!(input::parse_key("F7"), Some(0x76));
    assert_eq!(input::parse_key("f24"), Some(0x87));
    assert_eq!(input::parse_key("0x2d"), Some(0x2D));
    assert_eq!((input::parse_key("F0"), input::parse_key("x"), input::parse_key("0x100")), (None, None, None));
    let pad = ViPad { buttons: 0x1000 | 0x0001, left_trigger: 200, right_trigger: 10, ..Default::default() };
    assert_eq!(input::pad_keys(&pad).collect::<Vec<_>>(), [0xC3, 0xCB, 0xC9]);
}

#[test]
fn the_overlay_blends_rects_and_draws_text() {
    let mut px = 0;
    overlay::blend(&mut px, 0x80FF0000, 255);
    assert_eq!(px, 0x80800000); // premultiplied half red
    overlay::blend(&mut px, 0xFF0000FF, 255);
    assert_eq!(px, 0xFF0000FF);

    let mut c = overlay::Canvas::new(400, 200).unwrap();
    c.draw(&[overlay::Cmd::Rect { x: 0.0, y: 0.0, w: 0.5, h: 1.0, argb: 0xFF00FF00 }]);
    assert_eq!((c.pixels()[0], c.pixels()[399]), (0xFF00FF00, 0));
    let lines = vec![("Hello".to_string(), 0xFFFFFFFF)];
    c.draw(&[overlay::Cmd::Panel { x: 1.0, y: 1.0, size: 0.1, bg: 0x80000000, lines }]);
    let (lit, white) = c.pixels().iter().fold((0, 0), |(l, w), &p| (l + (p != 0) as u32, w + (p & 0xFF > 0xC0) as u32));
    assert!(lit > 0 && white > 20, "{lit} {white}");
    assert_eq!(c.pixels()[0], 0, "the panel sits at the bottom right");
}

#[test]
fn the_menu_shows_every_mod_plain_dlls_and_game_apis() {
    for (name, api, game_api, status) in [
        ("list_api", true, false, mods::Status::Running),
        ("list_plain", false, false, mods::Status::Running),
        ("list_bad", false, false, mods::Status::LoadFailed("bad image".into())),
        ("list_game", true, true, mods::Status::Running),
    ] {
        mods::add(mods::Mod { name: name.into(), file: format!("{name}.dll"), base: 0, size: 0, api, game_api, status });
    }
    let texts = |cmds: Vec<overlay::Cmd>| -> Vec<String> {
        cmds.into_iter().filter_map(|c| if let overlay::Cmd::Text { text, .. } = c { Some(text) } else { None }).collect()
    };
    let all = mods::list();
    let at = |name: &str| {
        let mut order = all.clone();
        order.sort_by_key(|m| m.game_api);
        order.iter().position(|m| m.name == name).unwrap()
    };
    let shown = texts(overlay::menu(at("list_bad"), 0x76));
    for want in ["VILoader", "list_api", "running", "list_plain", "plain DLL", "list_bad", "could not load", "list_game"] {
        assert!(shown.iter().any(|t| t == want), "{want} missing: {shown:?}");
    }
    assert!(shown.iter().any(|t| t.starts_with("GAME APIs")));
    assert!(shown.contains(&"list_bad.dll".to_string()) && shown.contains(&"could not load: bad image".to_string()), "the selected one's details");
    assert!(shown.iter().any(|t| t.contains("F7: close")));
    let shown = texts(overlay::menu(at("list_game"), 0x76));
    assert!(shown.iter().any(|t| t.starts_with("game API")));
    let ok = mods::list().iter().filter(|m| !m.game_api && m.status == mods::Status::Running).count();
    assert!(mods::summary().starts_with(&format!("{ok} mod")), "game APIs are not counted as mods: {}", mods::summary());

    overlay::notify("hello from a mod", 5.0);
    let lines = overlay::own_lines(true, std::time::Instant::now());
    assert!(lines.iter().any(|(t, _)| t == "hello from a mod"), "{lines:?}");
    let banner = &lines.last().unwrap().0;
    assert!(banner.starts_with(&format!("VILoader {}  -  ", env!("CARGO_PKG_VERSION"))) && banner.contains("mods loaded"), "{banner}");
    let later = overlay::own_lines(false, std::time::Instant::now() + std::time::Duration::from_secs(30));
    assert!(later.is_empty(), "the note and the banner are gone: {later:?}");
}

#[test]
fn mod_settings_come_from_its_ini() {
    let text = "[my_mod]\n; comment\nspeed = 190 ; units\nEnabled=on\n# other\n";
    assert_eq!(ini_value(text, "speed").as_deref(), Some("190"));
    assert_eq!(ini_value(text, "enabled").as_deref(), Some("on"));
    assert_eq!(ini_value(text, "missing"), None);
}

#[test]
fn every_match_of_a_pattern() {
    let hay: Vec<u8> = [0x48, 0x8B, 0x05, 0x00, 0x48, 0x8B, 0x05, 0x48, 0x8B].to_vec();
    let mut out = [0usize; 8];
    let n = unsafe { api_find_pattern_all(hay.as_ptr() as usize, hay.len(), c"48 8B ??".as_ptr(), out.as_mut_ptr(), out.len()) };
    let base = hay.as_ptr() as usize;
    assert_eq!(&out[..n], [base, base + 4]);
    assert_eq!(unsafe { api_find_pattern_all(base, hay.len(), c"48 8B ??".as_ptr(), out.as_mut_ptr(), 1) }, 1);
}

#[test]
fn lines_are_drawn_evenly() {
    let mut c = overlay::Canvas::new(100, 100).unwrap();
    c.draw(&[overlay::Cmd::Line { x0: 0.1, y0: 0.5, x1: 0.9, y1: 0.5, width: 0.04, argb: 0x80FFFFFF }]);
    let row: Vec<u32> = (10..90).map(|x| c.pixels()[50 * 100 + x]).collect();
    assert!(row.iter().all(|&p| p == row[0] && p >> 24 == 0x80), "{:x?}", &row[..4]);
    assert_eq!(c.pixels()[10 * 100 + 50], 0);
}
