use super::*;

/// A handler as the game's: prologue, count check, `js` to an error block after a `ret` that stores `hash`.
fn handler(hash: u64, far: bool) -> Vec<u8> {
    let mut c = vec![0x48, 0x89, 0x5C, 0x24, 0x08, 0x83, 0x79, 0x10, 0x00]; // mov [rsp+8], rbx; cmp [rcx+10h], 0
    let block_at = c.len() + if far { 6 } else { 2 } + 4; // after the js, `mov rsi, rcx` (3) and `ret` (1)
    if far {
        c.extend([0x0F, 0x88]);
        c.extend(((block_at - (c.len() + 4)) as i32).to_le_bytes());
    } else {
        c.extend([0x78, (block_at - (c.len() + 2)) as u8]);
    }
    c.extend([0x48, 0x8B, 0xF1, 0xC3]); // mov rsi, rcx; ret
    c.extend([0x48, 0x8B, 0x01, 0x48, 0xB9]); // mov rax, [rcx]; mov rcx, imm64
    c.extend(hash.to_le_bytes());
    c.extend([0x48, 0x89, 0x08, 0xC3]); // mov [rax], rcx; ret
    c.resize(64, 0xCC);
    c
}

fn pdata(functions: &[(u32, u32)]) -> Vec<u8> {
    functions.iter().flat_map(|&(b, e)| [b.to_le_bytes(), e.to_le_bytes(), [0; 4]].concat()).collect()
}

#[test]
fn finds_handlers_by_their_hash_and_drops_ambiguous_ones() {
    let hashes = [0x1111u64, 0x2222, 0x3333, 0x2222, 0x4444];
    let code: Vec<u8> = hashes.iter().enumerate().flat_map(|(i, &h)| handler(h, i % 2 == 1)).collect();
    let mut functions: Vec<_> = (0..hashes.len() as u32).map(|i| (0x1000 + 64 * i, 0x1000 + 64 * i + 64)).collect();
    functions.pop(); // the last handler is in no function of the unwind table
    let found = scan(&code, 0x1000, &functions_of(&pdata(&functions)));
    assert_eq!(found, HashMap::from([(0x1111, 0x1000), (0x3333, 0x1080)]));
}

#[test]
fn a_check_far_into_a_function_is_not_a_handler() {
    let mut code = vec![0x90; 0x40];
    code.extend(handler(0x5555, false));
    assert!(scan(&code, 0x1000, &[(0x1000, 0x1000 + code.len() as u32)]).is_empty());
    assert_eq!(scan(&code, 0x1000, &[(0x1040, 0x1000 + code.len() as u32)]), HashMap::from([(0x5555, 0x1040)]));
}

#[test]
fn the_script_getter_gives_its_offsets() {
    let code = [
        0x48, 0x8B, 0x00, 0x48, 0x8B, 0x90, 0x78, 0x14, 0, 0, 0x31, 0xC0, 0x48, 0x85, 0xD2, 0x75, 0x03, 0x89, 0x01, 0xC3,
        0x48, 0x8B, 0x42, 0x08, 0x8B, 0x80, 0x48, 0x03, 0, 0, 0x89, 0x01, 0xC3,
    ];
    assert_eq!(getter_offsets(&code), Some((0x1478, 0x348)));
    assert_eq!(getter_offsets(&code[1..]), None);
}

#[test]
fn thread_local_loads_as_compiled_and_as_darner_rewrites_them() {
    let none = |_: usize, _: usize| -> Option<Vec<u8>> { None };
    assert_eq!(tls_array_offset(&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0], 0x1000, none), Some(0));
    // call thunk (0x1000 + 5 + 0x0B = 0x1010); nop dword [rax+0]
    let call = [0xE8, 0x0B, 0, 0, 0, 0x0F, 0x1F, 0x40, 0x00];
    let thunk = |at: usize, n: usize| {
        assert_eq!(at, 0x1010);
        let mut c = vec![0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0, 0x48, 0x8D, 0x80, 0x18, 0, 0, 0, 0xC3];
        c.truncate(n);
        Some(c)
    };
    assert_eq!(tls_array_offset(&call, 0x1000, thunk), Some(0x18)); // TLS index 3
    assert_eq!(tls_array_offset(&[0x90; 9], 0x1000, none), None);
}

#[test]
fn names_load_from_a_nativedb() {
    let path = std::env::temp_dir().join(format!("gta6-names-{}.json", std::process::id()));
    std::fs::write(&path, r#"{"PLAYER": {"0x00000000000000AB": {"name": "PLAYER_ID"}}, "MISC": {"0xFF": {"name": "X"}, "bad": {}}}"#).unwrap();
    let names = load_names(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(names, HashMap::from([("PLAYER_ID".into(), 0xAB), ("X".into(), 0xFF)]));
}

/// With GTA6_EXE set to game_scarlett_master.exe: thousands of natives, among them PLAYER_PED_ID.
#[test]
fn natives_of_the_real_executable() {
    let Ok(path) = std::env::var("GTA6_EXE") else { return };
    let file = std::fs::read(path).unwrap();
    let pe = u32::from_le_bytes(file[0x3C..0x40].try_into().unwrap()) as usize;
    let n = u16::from_le_bytes(file[pe + 6..pe + 8].try_into().unwrap()) as usize;
    let opt = u16::from_le_bytes(file[pe + 20..pe + 22].try_into().unwrap()) as usize;
    let raw = |name: &[u8]| {
        (0..n).map(|i| &file[pe + 24 + opt + 40 * i..][..40]).find(|s| s.starts_with(name) && s[name.len()] == 0).map(|s| {
            let u = |o: usize| u32::from_le_bytes(s[o..o + 4].try_into().unwrap());
            (u(12), &file[u(20) as usize..(u(20) + u(16).min(u(8))) as usize])
        })
    };
    let (_, pdata) = raw(b".pdata").unwrap();
    let (tva, text) = raw(b".text").unwrap();
    let found = scan(text, tva, &functions_of(pdata));
    assert!(found.len() > 6000, "{}", found.len());
    assert!(found.contains_key(&0x6471_F11F_F69D_8A77)); // PLAYER_PED_ID
}

/// With GTA6_EXE set: the executable mapped as an image (not run), read the way `init` reads the game.
#[cfg(windows)]
#[test]
fn the_mapped_image_gives_natives_and_the_script_update() {
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    }
    const LOAD_LIBRARY_AS_IMAGE_RESOURCE: u32 = 0x20;
    let Ok(path) = std::env::var("GTA6_EXE") else { return };
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // The low bits of a resource mapping's handle are flags; the image starts at the page.
    let base = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_AS_IMAGE_RESOURCE) } as usize & !0xFFFF;
    assert_ne!(base, 0);
    let secs = sections(unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) }).unwrap();
    let get = |n: &[u8]| *secs.iter().find(|s| s.0.starts_with(n) && s.0[n.len()] == 0).unwrap();
    let (_, pva, psize) = get(b".pdata");
    let (_, tva, tsize) = get(b".text");
    let functions = functions_of(unsafe { std::slice::from_raw_parts((base + pva as usize) as *const u8, psize as usize) });
    let code = unsafe { std::slice::from_raw_parts((base + tva as usize) as *const u8, tsize as usize) };
    assert!(scan(code, tva, &functions).len() > 6000);
    // TICK_REGISTRATION: every registration of the update leads to one function start.
    let targets: std::collections::BTreeSet<u32> = code
        .windows(13)
        .enumerate()
        .filter(|(_, w)| w[..3] == [0x48, 0x8D, 0x0D] && w[7..] == [0xBA, 0x67, 0x58, 0x3A, 0x0B, 0xE8])
        .map(|(i, w)| (tva as i64 + i as i64 + 7 + i32::from_le_bytes(w[3..7].try_into().unwrap()) as i64) as u32)
        .collect();
    assert_eq!(targets.len(), 1, "{targets:x?}");
    // The running script's getter, the table of scripts, the cheat step and the deferred call: once each.
    for pattern in [SCRIPT_GETTER, SCRIPT_LOOKUP, CHEAT_STEP, DEFER_CALL] {
        let p: Vec<Option<u8>> = pattern.split_whitespace().map(|b| u8::from_str_radix(b, 16).ok()).collect();
        let hits: Vec<usize> = code.windows(p.len()).enumerate().filter(|(_, w)| w.iter().zip(&p).all(|(b, q)| q.is_none_or(|q| q == *b))).map(|(i, _)| i).collect();
        assert_eq!(hits.len(), 1, "{pattern}");
        if pattern == SCRIPT_GETTER {
            assert_eq!(getter_offsets(&code[hits[0]..]), Some((0x1478, 0x348)));
            assert_eq!(tls_array_offset(code[hits[0] - GS_LOAD_LEN..hits[0]].try_into().unwrap(), 0, |_, _| None), Some(0));
        }
    }
    assert!(functions.binary_search_by_key(targets.first().unwrap(), |f| f.0).is_ok());
}

#[test]
fn finds_the_natives_lock_and_its_leave() {
    let at = 0x1000usize;
    let rel = |c: &Vec<u8>, len: usize, target: usize| ((target as isize - (at + c.len() + len) as isize) as i32).to_le_bytes();
    // As the game's: lea rdi, [lock]; mov rcx, rdi; call enter; ...; mov rcx, rdi; add rsp; pop; jmp leave.
    let mut c = vec![0x56, 0x57, 0x83, 0x79, 0x10, 0x00, 0x48, 0x8D, 0x3D];
    let r = rel(&c, 4, 0x9000);
    c.extend(r);
    c.extend([0x48, 0x89, 0xF9, 0xE8]);
    let r = rel(&c, 4, 0x2000);
    c.extend(r);
    c.extend([0x48, 0x8B, 0x06, 0x48, 0x89, 0xF9, 0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xE9]);
    let r = rel(&c, 4, 0x4000);
    c.extend(r);
    assert_eq!(handler_lock(&c, at), Some((0x9000, 0x4000)));
    // The next handler right after (enters again): not taken for leave.
    let mut next = c.clone();
    next.truncate(17); // up to after this handler's enter
    next.extend([0xC3, 0x48, 0x89, 0xF9, 0xE8]);
    let r = rel(&next, 4, 0x2000);
    next.extend(r);
    assert_eq!(handler_lock(&next, at), None);
    // The lock straight into rcx: lea rcx, [lock]; call enter; ...; lea rcx, [lock]; call leave.
    let mut c = vec![0x48, 0x8D, 0x0D];
    let r = rel(&c, 4, 0x9000);
    c.extend(r);
    c.push(0xE8);
    let r = rel(&c, 4, 0x2000);
    c.extend(r);
    c.extend([0x90, 0x48, 0x8D, 0x0D]);
    let r = rel(&c, 4, 0x9000);
    c.extend(r);
    c.push(0xE8);
    let r = rel(&c, 4, 0x4000);
    c.extend(r);
    assert_eq!(handler_lock(&c, at), Some((0x9000, 0x4000)));
    assert_eq!(handler_lock(&c[..12], at), None);
}

#[test]
fn reads_every_model_key_of_the_store() {
    // Two buckets: keys {5, 3} with sorted pairs {(3, x), (9, x)}; keys {0, 7} and no pairs.
    let keys0 = [5u64, 3];
    let pairs0 = [3u64, 100, 9, 101];
    let keys1 = [0u64, 7];
    let mut buckets = vec![0u8; 0x58 * 2];
    let put = |b: &mut Vec<u8>, at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    put(&mut buckets, 4, &2u32.to_le_bytes());
    put(&mut buckets, 8, &(keys0.as_ptr() as usize).to_le_bytes());
    put(&mut buckets, 0x48, &(pairs0.as_ptr() as usize).to_le_bytes());
    put(&mut buckets, 0x50, &2u16.to_le_bytes());
    put(&mut buckets, 0x58 + 4, &2u32.to_le_bytes());
    put(&mut buckets, 0x58 + 8, &(keys1.as_ptr() as usize).to_le_bytes());
    let count = 2u32;
    let got = world::keys_in(&count as *const u32 as usize, buckets.as_ptr() as usize);
    assert_eq!(got, vec![3, 5, 7, 9]);
}
