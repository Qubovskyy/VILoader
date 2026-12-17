# VILoader

A mod loader and modding API for GTA VI. Mods are plain DLLs that get one
small, stable table of functions (a C ABI, with C++ and Rust
wrappers) for hooks, patches, safe memory access, input, drawing over the game,
settings and sharing code with each other. Several mods can change the same
function without breaking each other, and a mod that crashes is turned off
instead of taking the game down.

> [!NOTE]
> Made for build 1.0.2.1 running through **Larp** (`larp.exe`) or its fork
> **Vodka** (`vodka.exe`); neither needs configuration: VILoader knows how they
> load the game. Other launchers may work with a `viloader.ini` (see
> [Configuration](#configuration-viloaderini)), but are not tested.

> [!IMPORTANT]
> This repository contains no files from the game or its Xbox build: no
> executables, game data, assets, dumps or decompiled code. Everything it needs
> from the game is found at run time, in the copy you run, by short byte
> patterns. You need your own legally obtained copy of the game.

- [Install](#install)
- [Configuration](#configuration-viloaderini)
- [Writing a mod](#writing-a-mod)
- [API reference](#api-reference)
- [C++ helpers](#c-helpers-viloaderhpp) · [Rust](#rust-vi-modapi)
- [Game APIs and GTA VI natives](#game-apis-the-gta6-module)
- [Game types](#game-types) · [Native groups](#native-groups)
- [Mods using VILoader](#mods-using-viloader)
- [No conflicts](#no-conflicts) · [Rules](#rules)

## Install

Add these next to the launcher's executable: in Larp's `bin\` (beside
`larp.exe`), in Vodka's folder (beside `vodka.exe`). Nothing there is
replaced:

```
bin\
  larp.exe            (Larp's own)
  winmm.dll           VILoader
  VILoader\gta6.dll   the GTA VI API that mods use
  mods\               the mods (*.dll, *.asi, and their .ini files)
```

1. Build with `cargo build --release`, or take the files from a release zip.
   The build gives `target\release\winmm.dll` and `target\release\gta6.dll`.
2. Copy `winmm.dll` into `bin\`. Larp loads it at start-up; VILoader passes
   every export through to the real `winmm.dll` in System32.
3. Copy `gta6.dll` into `bin\VILoader\` and the mods into `bin\mods\`.
4. Start the game through Larp or Vodka as usual.

VILoader waits for the launcher to load the game (its `title-main` thread),
then loads `gta6.dll` and the mods. Larp and Vodka also load every DLL in
`mods\` by themselves; VILoader's mods do nothing until VILoader starts them, so that is
harmless. To update VILoader, close the game first: the launcher holds `winmm.dll` open while it runs.

What you see:

- **Start banner**: for a few seconds the bottom right corner shows
  `VILoader <version> - N mods loaded` (game APIs are not counted).
- **F7 menu**: every mod (plain DLLs too) and every game API with its state;
  failed or crashed ones in red. Up/Down (or the d-pad) selects one and shows
  its file, kind, state, how many hooks it holds and what it publishes.
- **Log**: `mods\viloader.log`, one `[mod] message` line per entry, with
  load results, conflicts and crashes.

## Configuration (viloader.ini)

Optional, next to the executable. Every key has a default.

```ini
mods_dir = mods            ; mods folder, relative to the executable
api_dir = VILoader         ; game APIs folder, loaded before the mods
game_module =              ; name prefix of the game module; empty = the executable
start = entry              ; entry | now | thread:<name>
overlay = on               ; on | off: the start banner, the menu, mods' drawing
menu_key = F7              ; F1-F24, or a virtual-key code (0x2D = Insert)
```

`start` decides when mods load:

| Value | Mods load |
| --- | --- |
| `entry` (default) | At the executable's entry point: its imports are loaded, none of its code has run. |
| `thread:<name>` | When a thread gets that name: for launchers that map the game themselves and start it on a named thread. |
| `now` | Right away, on a new thread (also used when VILoader is loaded late). |

`game_module` is for launchers that load the game as a separate module: mods
then see that module as "the game" (`game_base`, pattern scans). A few known
launchers have a built-in profile, so they need no ini; `larp.exe` and
`vodka.exe` get `game_module = larp-image-` and `start = thread:title-main`.

## Writing a mod

A mod is a DLL in `mods\` that exports:

| Export | When | Return |
| --- | --- | --- |
| `int vi_mod_init(const ViApi* api)` | Once, when the mod loads (required) | `0` = running; anything else = failed, shown in the menu |
| `void vi_mod_ready(const ViApi* api)` | Once, after every mod's `vi_mod_init` (optional) | The place to `lookup` what other mods `publish`ed |

Each mod gets its own `ViApi`, valid for the whole run; keep the pointer. Its
`mods_dir` is the folder the mod was loaded from, where its ini
(`<mod>.ini`) and other files go. A DLL without `vi_mod_init` still loads (its
`DllMain` runs) and is listed as a plain DLL. Load order: game APIs from
`VILoader\`, then mods from `mods\`, each folder alphabetically.

### Step by step (C++)

1. Copy [`include/`](include) to your project. `viloader.hpp` is the API with
   C++ helpers, `gta6.hpp` the GTA VI natives.
2. Write the entry point:

   ```cpp
   #include "viloader.hpp"

   VI_EXPORT int vi_mod_init(const ViApi* api) {
       if (!vi::init(api)) return 1;           // the loader is older than this header
       vi::log("hello");                      // mods\viloader.log: [my_mod] hello
       return 0;
   }
   ```
3. Build a DLL: `cl /std:c++17 /O2 /LD /EHsc /I include my_mod.cpp`.
4. Put `my_mod.dll` in `mods\`, start the game, press F7: `my_mod - running`.

Examples: [`examples/cpp-mod`](examples/cpp-mod/cpp_mod.cpp) (C++: frame
counter, drawing, sharing a function), [`examples/hello-mod`](examples/hello-mod)
(Rust: uses what the C++ example shares),
[`examples/gta6-trainer`](examples/gta6-trainer/trainer.cpp) (GTA VI natives).

### Threads

| Code | Runs on |
| --- | --- |
| `vi_mod_init`, `vi_mod_ready` | The loader's thread, before the game's code (with `start = entry`) |
| `on_present` callbacks | The game's render thread, once per presented frame |
| `on_key` callbacks | VILoader's input thread: set flags or queue work, don't call game code there |
| Hook detours | Whichever game thread calls the hooked function |
| `gta6` `on_tick` callbacks | The game's script thread: the only place natives may be called |

Everything in `ViApi` may be called from any thread.

## API reference

The table is defined in [`include/viloader.h`](include/viloader.h) (C), with
the same layout in [`vi-modapi`](vi-modapi) (Rust).

### Versions

`version` and `size` come first. Fields are only ever **appended**, so a mod
built for version N runs on every loader with version N or later; check with
`vi::init(api)` (C++) or `api.compatible()` (Rust). Current version: **4**.

### Return codes

| Code | Value | Meaning |
| --- | --- | --- |
| `VI_OK` | 0 | Done |
| `VI_E_ARGS` | -1 | Bad argument (null pointer, bad pattern, buffer too small) |
| `VI_E_FAILED` | -2 | Could not be done (unreadable memory, module not found, not set) |
| `VI_E_TAKEN` | -3 | The name is already published by another mod |
| `VI_E_CRASHED` | -4 | The call crashed and its mod is now off, or its mod was already off |

Functions taking `const ViApi* self` use it to name your mod in the log, the
menu and conflict reports: pass your own `api`.

### Fields

| Field | Type |
| --- | --- |
| `version`, `size` | `uint32_t`: API version and `sizeof(ViApi)` |
| `mod_name` | `const char*`: this mod's file name without extension (UTF-8) |
| `mods_dir` | `const wchar_t*`: the folder this mod was loaded from |
| `game_base`, `game_size` | `uintptr_t`, `size_t`: the game module (the executable, or what `game_module` names) |

### Log and modules

**`void log(const ViApi* self, const char* msg)`**: writes `[mod] msg` to
`mods\viloader.log`.

**`int module_info(const char* name, uintptr_t* base, size_t* size)`**: base
and size of a loaded module by name (`"kernel32.dll"`); `NULL` = the game.
`VI_OK` or `VI_E_FAILED`.

### Finding code

**`uintptr_t find_pattern(uintptr_t start, size_t len, const char* pattern)`**:
first match of an IDA-style pattern (`"48 8B ?? ?? 05"`, `??` or `?` = any
byte) in `[start, start + len)`; `start = 0` searches the game. Unreadable pages
are skipped. Returns the address, or 0.

**`size_t find_pattern_all(uintptr_t start, size_t len, const char* pattern, uintptr_t* out, size_t max)`**
(v4): every match, up to `max` written to `out`; returns how many.

Patterns break less across game updates when they cover the instructions
around what you need, with `??` over addresses and offsets. To follow a
`call`/`lea`/`mov` to its target, read its rel32: `vi::rip_relative(at, offset, len)`.

### Memory

**`int read_memory(uintptr_t addr, void* out, size_t len)`**: copies memory,
`VI_E_FAILED` instead of a crash if any of it is unreadable.

**`int write_memory(const ViApi* self, uintptr_t addr, const void* data, size_t len)`**:
writes at any page protection (restores it after) and flushes the instruction
cache, so it works on code. Recorded: a write overlapping another mod's patch
or hook is logged as `CONFLICT` with both mods named.

### Hooks

**`int64_t hook(const ViApi* self, uintptr_t target, const void* detour, const void** original)`**:
sends calls of the function at `target` to `detour`. `*original` is set
**before** the hook goes live, to a function that calls the next hook down (or
the game's function); call it from the detour to keep the game's behaviour.
Any number of mods may hook one function: they stack, newest first. Returns a
hook id (> 0) or an error.

**`int unhook(int64_t id)`**: removes one hook; the others on that function
keep working, in any order.

The detour must have the hooked function's exact signature (x64 has one
calling convention, so only the parameter list matters).

### Sharing between mods

**`int publish(const ViApi* self, const char* name, void* ptr)`**: shares a
pointer (a table of functions, some data) under a name. Use a prefix of your
mod's name (`"my_mod.api"`). `VI_E_TAKEN` if another mod has the name.

**`void* lookup(const char* name)`**: a pointer another mod published, or
`NULL`. Call it in `vi_mod_ready`, when every mod has published.

A shared table should start with its own `version`/`size`, like `ViApi`, and
only grow at the end. Call other mods' callbacks through `call_guarded`.

### Frames

**`int on_present(const ViApi* self, ViPresentCallback cb, void* user)`**:
`cb(swapchain, user)` on every DXGI Present (D3D10/11/12), on the render
thread. With frame generation, generated frames count too.

### Input

**`int on_key(const ViApi* self, ViKeyCallback cb, void* user)`** (v3):
`cb(vk, down, user)` on every key, mouse button or pad button change, while
the game window is in front. `vk` is a Windows virtual-key code; pad buttons are
`VK_GAMEPAD_*` (0xC3 `A` ... 0xD2).

**`int key_down(uint32_t vk)`** (v3): 1 if the key (or `VK_GAMEPAD_*` button
of pad 0) is down now.

**`int pad_state(uint32_t index, ViPad* out)`** (v3): pad 0-3 as XInput gives
it (buttons, triggers, sticks); `VI_E_FAILED` if not connected.

**`int cursor_pos(float* x, float* y)`** (v4): the mouse cursor as fractions
of the game window; `VI_E_FAILED` if there is none.

**`void* game_window(void)`** (v3): the game's main window (`HWND`), `NULL`
before it exists.

### Drawing over the game

Through VILoader's own overlay; nothing to set up.

| Function | |
| --- | --- |
| `void draw_begin(const ViApi* self)` | Starts this mod's picture |
| `void draw_rect(self, float x, float y, float w, float h, uint32_t argb)` | Filled rectangle |
| `void draw_text(self, float x, float y, float size, uint32_t argb, const char* text)` | Text (UTF-8); `size` = height as a fraction of the window's |
| `void draw_line(self, float x0, float y0, float x1, float y1, float width, uint32_t argb)` (v4) | Line; `width` as a fraction of the window's height |
| `void draw_end(const ViApi* self)` | Shows the picture until the next `draw_end`; an empty one clears |

Coordinates are fractions of the game window (0..1 from its top left), colours
`0xAARRGGBB`. Each mod has its own picture; they are drawn together. Draw
whenever the picture changes, from any thread: it stays up between frames.

**`void notify(const ViApi* self, const char* text, float seconds)`** (v3): a
line in the corner of the screen for some seconds.

### Settings

**`int config_get(const ViApi* self, const char* key, char* out, size_t len)`**
(v4): a value from `<mod>.ini` in the mod's folder (`key = value` lines, `;`
comments). Copies it NUL-terminated into `out` and returns its length;
`VI_E_FAILED` if the key is not set, `VI_E_ARGS` if `out` is too small.

### Crash protection

**`int call_guarded(const void* f, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t* ret)`**
(v3): calls `f(a, b, c)`; if it crashes, the mod `f` belongs to is turned off
(its callbacks stop, its hooks are removed, the menu shows it red) and
`VI_E_CRASHED` is returned. `ret` may be `NULL`.

The loader already calls every mod entry point and callback this way. Not
covered: hook detours (the game calls them directly), plain DLLs' own threads,
and a crash inside the game's code that leaves one of the game's locks held.

## C++ helpers (viloader.hpp)

Header only, C++17. `vi::init(api)` first; everything else uses the stored
pointer (`vi::api()`).

| Helper | What it does |
| --- | --- |
| `bool vi::init(const ViApi*)` | Stores the API; false if the loader is too old |
| `vi::log(std::string)` | `log` |
| `std::optional<uintptr_t> vi::find(pattern)` | Pattern in the game |
| `vi::find_in(module, pattern)` | Pattern in another module |
| `vi::find_all(pattern)` | Every match in the game |
| `std::optional<T> vi::read<T>(addr)` | Typed safe read |
| `vi::rip_relative(at, offset, len)` | Target of a RIP-relative operand (`48 8B 05 <rel32>`: 3, 7) |
| `vi::Hook<R(*)(A...)>` | Typed hook: `install(addr, detour)`, `original(args...)`, `remove()`; removed when it goes out of scope |
| `vi::Patch(addr, bytes)` | Writes bytes, puts the old ones back on `restore()` or when it goes out of scope; `applied()` |
| `vi::nops(n)` | `n` NOP bytes, for `Patch` |
| `vi::publish(name, T*)`, `vi::lookup<T>(name)` | Typed sharing |
| `vi::on_present(f)`, `vi::on_key(f)` | Any callable: `f(swapchain)`, `f(vk, down)` |
| `vi::key_down(vk)`, `vi::pad(index)` | Input now; `pad` gives `std::optional<ViPad>` |
| `vi::Draw` | `Draw().rect(...).text(...).line(...)`: one picture, shown when the `Draw` ends |
| `vi::notify(text, seconds = 4)` | Corner message |
| `vi::config(key)`, `vi::config(key, fallback)` | Setting as text (`std::optional<std::string>`), or as a number (`on`/`off`/`true`/`false` = 1/0) |
| `vi::call_guarded(f, a, b, c, ret)` | Crash-protected call |

```cpp
// Halve damage, stacking with any other mod that hooks the same function:
static vi::Hook<int (*)(void* ped, int amount)> damage;
damage.install(*vi::find("48 89 5C 24 ?? 57 48 83 EC 20 8B FA"),
               [](void* ped, int amount) { return damage.original(ped, amount / 2); });

// Patch 5 bytes, put back when `nop` goes out of scope:
static vi::Patch nop(address, vi::nops(5));

// Read without crashing on a bad pointer:
float health = vi::read<float>(ped + 0x280).value_or(0.0f);

// A toggle and a box with text:
static std::atomic<bool> open{false};
vi::on_key([](uint32_t vk, bool down) { if (vk == VK_F8 && down) open = !open; });
vi::on_present([](void*) {
    vi::Draw d;                                   // an empty Draw clears
    if (open) d.rect(0.02f, 0.02f, 0.25f, 0.06f, 0xC0101014).text(0.03f, 0.03f, 0.03f, 0xFFFFFFFF, "My menu");
});

// Settings from mods\my_mod.ini (speed = 190):
double speed = vi::config("speed", 190.0);

// Share a function table:
static MyTable table{1, sizeof(MyTable), &do_thing};
vi::publish("my_mod.api", &table);                // other mod: vi::lookup<MyTable>("my_mod.api")
```

## Rust (vi-modapi)

[`vi-modapi`](vi-modapi) has the same `ViApi` struct (`#[repr(C)]`, raw
function pointers) plus `compatible()`, `log_str(&str)`, `find(&str)` and
`rip_relative()`. A mod is a `cdylib`:

```rust
use std::ffi::c_int;
use vi_modapi::ViApi;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vi_mod_init(api: *const ViApi) -> c_int {
    let api = unsafe { &*api };
    if !api.compatible() { return 1; }
    api.log_str(&format!("game at {:#x}", api.game_base));
    0
}
```

## Game APIs: the `gta6` module

A game API is an ordinary mod that publishes functions for other mods, placed
in `VILoader\` so it loads first and is not counted as a mod.
[`mods/gta6`](mods/gta6) is the one for GTA VI: it gives mods the game's script
functions (natives). Build it with `cargo build --release -p gta6` and put
`gta6.dll` in `VILoader\`. At start it:

- finds every native (6,806 in the Xbox 1.0.2.1 build) by the shape of its
  handler: each checks its argument count first and, on a negative one, stores
  its own 64-bit hash. No hard-coded addresses or tables;
- hooks the script manager's per-frame update (found by its registration in the
  game's update graph), so mod code runs on the game's own thread, right after
  the game's scripts;
- lends the ticks a running game script, so natives that create things
  (cameras, peds, vehicles) have a script to own them;
- publishes `"gta6"` ([`include/gta6.h`](include/gta6.h)).

### Gta6Api

| Field | |
| --- | --- |
| `version`, `size` | `GTA6_API_VERSION` (3) and `sizeof(Gta6Api)` |
| `native_count` | How many natives were found |
| `uintptr_t native(uint64_t hash)` | A native's handler, 0 if there is none |
| `int invoke(uint64_t hash, const uint64_t* args, uint32_t nargs, uint64_t* ret, uint32_t nret)` | Calls a native. Only inside an `on_tick` callback (`VI_E_FAILED` elsewhere); `VI_E_ARGS` for an unknown hash; at most `GTA6_MAX_SLOTS` (32) slots |
| `int on_tick(Gta6TickCallback cb, void* user)` | `cb(user)` once per frame on the game's script thread |
| `uint64_t hash_of(const char* name)` | A native's hash by name (`"PLAYER_PED_ID"`), 0 if unknown; needs `natives.json` in `VILoader\` |
| `int script(int on)` | (2) Inside a tick: 0 takes the lent game script away, 1 gives it back (rays need it away) |
| `int models(uint64_t* out, int max)` | (3) Every model key the game knows (peds, vehicles, objects); the count |
| `int mounts(char* out, int size)` | (3) The file system's mount prefixes (`common:/`, `platform:/`...) |
| `int list_files(const char* path, Gta6FileCallback cb, void* user)` | (3) The files the game lists under a path, inside `.rpf` archives too |
| `int read_file(const char* path, void* buf, uint64_t max, uint64_t* size)` | (3) A whole file through the game's file system |
| `int spawn_vehicle(uint64_t key)` | (3) A vehicle of a model in front of the player, as the vehicle cheats spawn |
| `int cheat_vehicles(uint64_t* out, int max)` | (3) The models of the game's own vehicle cheats |

**Model keys are 64-bit**: the low half of MurmurHash3 x64-128 (seed 0) of the
lower-cased model name, `gta6::model_key("sanchez")`. The model natives
(`IS_MODEL_IN_CDIMAGE`, `REQUEST_MODEL`, `GET_ENTITY_MODEL`...) take and give
these, not the 32-bit `joaat` the database's `Hash` suggests.

Arguments and results are 8-byte slots. Entities (`Ped`, `Vehicle`, `Object`,
...) are 16-byte handles and `Vector3` is four floats: each takes two slots.
Everything else takes one.

### C++ (gta6.hpp)

| Helper | |
| --- | --- |
| `gta6::init()` | Finds the `gta6` API (call in `vi_mod_ready`); false if it is not loaded |
| `gta6::on_tick(f)` | Any callable, once per frame on the script thread |
| `gta6::invoke<R>(hash, args...)` | Packs the arguments into slots, returns `R` (`R{}` on error) |
| `gta6::invoke_raw(...)` | The C call, with its error code |
| `gta6::hash_of(name)` | Native hash by name |
| `gta6::joaat("adder")` | The game's name hash (models, controls, stats), at compile time |
| `gta6::Ped`, `Vehicle`, `Vector3`, ... | Argument types with the right slot sizes |

**Typed natives.** Download `natives.json` from
[ScriptHook VI's NativeDB](https://github.com/modpapi/scripthook-vi/tree/main/nativedb)
(CC BY 4.0) and generate the header (it is not committed):

```
python tools/gen_natives.py natives.json include/gta6_natives.hpp
```

```cpp
#include "gta6_natives.hpp"

VI_EXPORT int vi_mod_init(const ViApi* api) { return vi::init(api) ? 0 : 1; }

VI_EXPORT void vi_mod_ready(const ViApi*) {
    if (!gta6::init()) return;                       // gta6.dll is not there
    gta6::on_tick([] {                               // the game's thread: natives only here
        gta6::Ped me = PLAYER::PLAYER_PED_ID();
        gta6::Vector3 at = ENTITY::GET_ENTITY_COORDS(me, true);
        if (vi::key_down(VK_F9)) ENTITY::SET_ENTITY_COORDS(me, {at.x, at.y, at.z + 50.0f}, 0, 0, 0, 1, 0.0f);
    });
}
```

### Game types

The types natives take and return (`gta6.hpp`). A slot is 8 bytes; each
argument and result takes `ceil(size / 8)` slots.

**Entities** are 16-byte handles (two slots) with `valid()`, `==` and `!=`:

| Type | What it is |
| --- | --- |
| `gta6::Handle` | Any game entity: `{uint64_t lo, hi}`; zero = none |
| `gta6::Entity` | A ped, vehicle or object, where any of them is accepted |
| `gta6::Ped` | A character: the player (`PLAYER::PLAYER_PED_ID()`), people, animals |
| `gta6::Vehicle` | Cars, bikes, boats, aircraft |
| `gta6::Object` | Props: doors, crates, anything placed in the world |
| `gta6::Pickup` | Items lying in the world to collect |

**Values** take one slot:

| Type | C++ | What it is |
| --- | --- | --- |
| `gta6::Vector3` | `{float x, y, z, unused}`, 16 bytes, two slots | A position, direction or rotation (world coordinates, metres; rotations in degrees) |
| `gta6::Hash` | `uint32_t` | A name hash: models, weapons, controls, stats (`gta6::joaat("adder")`) |
| `gta6::BOOL` | `int` | 0 or 1 (the game's own bool) |
| `gta6::Any` | `uint64_t` | A value the database gives no type |
| `gta6::Cam` | `int` | A script camera |
| `gta6::Blip` | `int` | A map or radar marker |
| `gta6::Interior` | `int` | An interior (a building's inside) |
| `gta6::Volume` | `int` | A script volume (an area shape) |
| `gta6::Prompt` | `int` | An on-screen button prompt |
| `gta6::ScrHandle` | `int` | A script resource: shape tests, sequences |
| `gta6::ItemSet` | `int` | A set of entities collected by a query |
| `gta6::AnimScene` | `int` | A scripted animation scene |
| `gta6::FireId` | `int` | A fire started by a script |
| `int`, `float`, `const char*` | | As in C; strings are UTF-8 |
| `T*` (`gta6::Any*`, `gta6::Vector3*`...) | pointer, one slot | An out-parameter: the native writes the result there |
| `gta6::Slots<N>` | `uint64_t v[N]` | A result of N slots the database has no type for |

### Classes

`gta6_world.hpp` wraps the common natives in classes (namespace `gta6::sdk`),
with no generated header needed. They convert to `gta6::Handle`, so they pass
to the generated natives as they are.

| Class | What it gives |
| --- | --- |
| `Entity` | Position (get, set, exact), heading, rotation, turn, forward, offsets, speed, velocity, push, health, dead/in air/in water, invincible, frozen, visible, collision, gravity, alpha, model key, remove |
| `Ped` | Vehicle it uses, in vehicle/on foot/swimming/ragdoll, stop, put into a seat, infinite ammo, equip a weapon; `spawn_async` (experimental) |
| `Vehicle` | Driver and seats, repair, engine on/off and health, flip upright, forward speed, doors, locks, lights, explode; `spawn(key)`, `cheat_models()` |
| `Player` | The player's ped and vehicle, wanted level, `set_model(key)` |
| `Camera` | A script camera (RAII): position, rotation in degrees, FOV, show; the game camera's position, rotation and FOV |
| `Controls` | Pressed, just pressed, value, disable, enable, by input name |
| `Time` | Clock, pause, frame time, game timer, time scale |
| `World` | Weather, rain, wind, explosions, ground height, waypoint, world to screen, closest vehicle, closest ped |
| `Ray` | Line of sight through the map; from the camera |
| `Model` | By key or name: exists, valid, is vehicle, is ped, request, loaded, release; `Model::all()` every model the game knows |
| `Files` | `mounts()`, `list(path)`, `read(path)`: the game's file system, `.rpf` archives included |
| `Screen` | Lines, text and boxes in the world, inside a `vi::Draw` |

`Vector3` gets `+ - * /`, `dot`, `cross`, `length`, `distance`, `normalize`
and `direction_of(rotation)`.

A native that crashes no longer takes the game down: gta6 catches it, gives
back the lock the game's natives share, logs `native 0x... crashed` and returns
`VI_E_CRASHED` for it from then on.

### Native groups

The generated header puts each native in a namespace by its group, as the
NativeDB does (6,829 natives; counts from the database):

| Namespace | Natives | What for |
| --- | --- | --- |
| `PED` | 720 | Characters: health, armour, clothes, animations, relationships |
| `PLAYER` | 482 | The player: control, wanted level, money, abilities |
| `VEHICLE` | 444 | Vehicles: spawning, doors, engine, mods, damage |
| `TASK` | 407 | Telling peds what to do: drive, walk, fight, enter cover |
| `ENTITY` | 308 | Anything in the world: position, rotation, velocity, visibility |
| `AUDIO` | 225 | Sounds, speech, music, radio |
| `MISC` | 180 | Game state, random numbers, weather, misc helpers |
| `GRAPHICS` | 157 | Drawing, particles, post-effects |
| `CAM` | 138 | Script cameras, shake, the gameplay camera |
| `OBJECT` | 103 | Props and doors |
| `WEAPON` | 97 | Weapons and ammo |
| `NETWORK` | 80 | Online state (single player: read only) |
| `STREAMING` | 76 | Loading models, animations, textures |
| `PATHFIND` | 70 | Roads, nodes, routes |
| `HUD` | 66 | The HUD, the map, text |
| `SCRIPT` | 39 | Game scripts, events |
| `CLOCK`, `INTERIOR`, `INVENTORY`, `PAD`, `STATS`, `WATER`, ... | | Time, interiors, the inventory, pad input, stats, water and the rest |
| `_UNNAMED` | 2,831 | Natives the database knows only by hash |

Without the generated header, call by hash:
`gta6::invoke<gta6::Ped>(gta6::hash_of("PLAYER_PED_ID"))`.

Each generated native carries the database's confidence: only `verified-*`
ones were checked against the game, so check the others' arguments before
relying on them.

Ticks: some launchers run the game's frame through a different path, where the
script update `gta6` hooks is not called. Then `gta6` runs `on_tick` callbacks
from the game's cheat input step instead, on the game's thread through its
deferred call, where the game runs its own cheats. The log says which one
drives them (`ticks run from the script update` or `... the cheat step`).

Credits: the native handler shape and call context were found by
kylepelham/El1xr, the script update by ScriptHook VI.

## Mods using VILoader

| Mod | What it does |
| --- | --- |
| [GTAVI-FPP](https://github.com/Qubovskyy/GTAVI-FPP) | First person: switches on the game's own eye-level first-person view (V or D-pad Right). Also comes without a loader. |
| [GTAVI-HL2-MOVEMENT](https://github.com/Qubovskyy/GTAVI-HL2-MOVEMENT) | Half-Life 2's movement on foot (F1 or D-pad Left): Source's friction, air strafing, bunny hopping, HL2's jump boost, the camera at HL2's eye height, a speedometer. Also comes as one DLL with no loader to install. |
| [`gta6`](mods/gta6) (in this repository) | The game API: script natives for other mods |

Made a mod with VILoader? Open a pull request that adds it here.

## No conflicts

- **Several mods on one function**: hooks stack. Each mod's `original` calls
  the next hook down, and any hook can be removed in any order.
- **Mods writing over each other**: every patch and hook is recorded; an
  overlap between two mods is logged as `CONFLICT` with both named.
- **Mods sharing names**: `publish` refuses a name another mod has.
- **Several copies of VILoader** (say `winmm.dll` and `version.dll`): only the
  first loads mods; the others only pass their DLL through.
- **Overlays that hook Present** (RivaTuner/Afterburner, Steam, Discord): the
  frame event hooks DXGI both inline and through the swap chain vtable, so it
  survives overlays that rewrite inline hooks, and theirs keep working.
- **Other ASI loaders**: `.asi` files load as before; VILoader itself loads as
  an `.asi` too.
- **A mod that crashes**: turned off, said on screen and in the log; the game
  goes on (see [crash protection](#crash-protection)).

## Rules

- Never commit game files, game bytes or dumps to this repository. Game-specific
  code belongs in game APIs (like `mods/gta6`), never in the loader.
- Use it only with a game you own. Single-player only.
