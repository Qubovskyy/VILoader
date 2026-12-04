// One DLL that can stand in for any of the system DLLs in exports/: every
// export name of all of them becomes a stub `jmp [slot]`. At start-up
// (proxy.rs) the DLL looks at its own file name, loads the real DLL of that
// name from System32 and fills the slots. Names shared by several DLLs
// (DllGetClassObject, XInputGetState...) share one slot.
// xinput also has exports reachable only by ordinal (XInputGetStateEx = 100...):
// those get stubs exported under fixed ordinals with no name (ORDINALS).
use std::collections::BTreeSet;
use std::fmt::Write;

/// xinput1_3/1_4 ordinal-only exports.
const ORDINALS: [u16; 6] = [100, 101, 102, 103, 104, 108];

fn main() {
    println!("cargo:rerun-if-changed=exports");
    println!("cargo:rerun-if-changed=src/guard.c");
    cc::Build::new().file("src/guard.c").compile("viguard");
    let mut dlls = Vec::new();
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir("exports").expect("exports/") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "txt") {
            dlls.push(path.file_stem().unwrap().to_string_lossy().to_lowercase());
            let text = std::fs::read_to_string(&path).unwrap();
            // Our own DllMain is the real one.
            names.extend(text.lines().map(str::trim).filter(|n| !n.is_empty() && *n != "DllMain").map(String::from));
        }
    }
    dlls.sort();
    let names: Vec<_> = names.into_iter().collect();
    let mut out = String::new();
    writeln!(out, "pub const DLLS: [&str; {}] = {:?};", dlls.len(), dlls).unwrap();
    writeln!(out, "pub const NAMES: [&str; {}] = {:?};", names.len(), names).unwrap();
    writeln!(out, "pub static SLOTS: [core::sync::atomic::AtomicUsize; {}] = [const {{ core::sync::atomic::AtomicUsize::new(0) }}; {}];", names.len(), names.len()).unwrap();
    for (i, name) in names.iter().enumerate() {
        writeln!(
            out,
            "#[unsafe(naked)] #[unsafe(export_name = \"{name}\")] unsafe extern \"C\" fn proxy_{i}() {{ core::arch::naked_asm!(\"jmp qword ptr [rip + {{s}} + {}]\", s = sym SLOTS) }}",
            i * 8
        )
        .unwrap();
    }
    writeln!(out, "pub const ORDINALS: [u16; {}] = {:?};", ORDINALS.len(), ORDINALS).unwrap();
    writeln!(out, "pub static ORD_SLOTS: [core::sync::atomic::AtomicUsize; {}] = [const {{ core::sync::atomic::AtomicUsize::new(0) }}; {}];", ORDINALS.len(), ORDINALS.len()).unwrap();
    for (i, ord) in ORDINALS.iter().enumerate() {
        writeln!(
            out,
            "#[unsafe(naked)] #[unsafe(no_mangle)] unsafe extern \"C\" fn vi_ordinal_{ord}() {{ core::arch::naked_asm!(\"jmp qword ptr [rip + {{s}} + {}]\", s = sym ORD_SLOTS) }}",
            i * 8
        )
        .unwrap();
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:vi_ordinal_{ord},@{ord},NONAME");
    }
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("proxy_exports.rs");
    std::fs::write(dest, out).unwrap();
}
