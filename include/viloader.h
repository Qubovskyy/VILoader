/* VILoader mod API (C). For C++ use viloader.hpp, which includes this.
 * Same layout as the vi-modapi Rust crate.
 *
 * A mod is a DLL (or .asi) in mods\ that exports:
 *     VI_EXPORT int  vi_mod_init(const ViApi* api);   // required; return 0 on success
 *     VI_EXPORT void vi_mod_ready(const ViApi* api);  // optional; after every mod's init
 * Each mod gets its own ViApi, valid for the whole run. Functions taking
 * `const ViApi* self` use it to name the mod in logs and conflict reports. */
#pragma once
#include <stddef.h>
#include <stdint.h>

/* Fields are only ever appended: a mod built for version N runs on any loader with version >= N. */
#define VI_API_VERSION 4

#define VI_OK 0
#define VI_E_ARGS (-1)
#define VI_E_FAILED (-2)
#define VI_E_TAKEN (-3)
#define VI_E_CRASHED (-4) /* the call crashed (its mod is now off), or its mod is off */

#ifdef __cplusplus
#define VI_EXPORT extern "C" __declspec(dllexport)
extern "C" {
#else
#define VI_EXPORT __declspec(dllexport)
#endif

typedef struct ViApi ViApi;
/* Called on every presented frame, on the render thread. */
typedef void (*ViPresentCallback)(void* swapchain, void* user);
/* A key or pad button went down (1) or up (0). vk: a Windows virtual-key code; pad
 * buttons are VK_GAMEPAD_* (0xC3 A ... 0xD2). On VILoader's input thread, only while
 * the game window is in front. */
typedef void (*ViKeyCallback)(uint32_t vk, int down, void* user);

/* A pad's state, as XInput gives it (XINPUT_GAMEPAD). */
typedef struct ViPad {
    uint16_t buttons;
    uint8_t left_trigger, right_trigger;
    int16_t thumb_lx, thumb_ly, thumb_rx, thumb_ry;
} ViPad;

struct ViApi {
    uint32_t version;          /* VI_API_VERSION */
    uint32_t size;             /* sizeof(ViApi); fields added later go at the end */
    const char* mod_name;      /* this mod's file name without extension (UTF-8) */
    const wchar_t* mods_dir;   /* the mods folder, for the mod's own files */
    uintptr_t game_base;       /* the game module: the executable, or what viloader.ini names */
    size_t game_size;

    /* Writes "[mod] msg" to mods\viloader.log. */
    void (*log)(const ViApi* self, const char* msg);
    /* Base and size of a loaded module (name NULL: the game). VI_OK or VI_E_FAILED. */
    int (*module_info)(const char* name, uintptr_t* base, size_t* size);
    /* IDA-style pattern ("48 8B ?? 05") in [start, start+len) (start 0: the
     * game). Unreadable pages are skipped. First match, or 0. */
    uintptr_t (*find_pattern)(uintptr_t start, size_t len, const char* pattern);
    /* Copies memory without faulting: VI_OK, or VI_E_FAILED if unreadable. */
    int (*read_memory)(uintptr_t addr, void* out, size_t len);
    /* Writes at any protection and flushes the instruction cache. Overlaps
     * with other mods' patches or hooks are logged as conflicts. */
    int (*write_memory)(const ViApi* self, uintptr_t addr, const void* data, size_t len);
    /* Hooks the function at target. *original is set, before the hook is
     * live, to a pointer that calls the next hook down or the original. Any
     * number of mods may hook one function. Hook id (> 0), or an error. */
    int64_t (*hook)(const ViApi* self, uintptr_t target, const void* detour, const void** original);
    /* Removes one hook; other hooks on that function stay. */
    int (*unhook)(int64_t id);
    /* Shares a pointer (a function table, data) under a name; VI_E_TAKEN if another mod has it. */
    int (*publish)(const ViApi* self, const char* name, void* ptr);
    /* A pointer another mod published, or NULL. Use it in vi_mod_ready. */
    void* (*lookup)(const char* name);
    /* Calls cb on every DXGI Present in the process (D3D10/11/12). With frame
     * generation, generated frames count too. */
    int (*on_present)(const ViApi* self, ViPresentCallback cb, void* user);

    /* ---- version 3 */
    /* Calls f(a, b, c) so that a crash in it does not end the game: the mod f belongs to
     * is turned off (callbacks stop, hooks removed) and VI_E_CRASHED returned. ret may be
     * NULL. Mods that run other mods' callbacks call them through this. */
    int (*call_guarded)(const void* f, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t* ret);
    /* cb for every key and pad button change while the game window is in front. */
    int (*on_key)(const ViApi* self, ViKeyCallback cb, void* user);
    /* 1 if the key (or VK_GAMEPAD_* button of pad 0) is down now, else 0. */
    int (*key_down)(uint32_t vk);
    /* Pad index 0-3; VI_E_FAILED if not connected. */
    int (*pad_state)(uint32_t index, ViPad* out);
    /* Shows text in the corner of the screen for some seconds. */
    void (*notify)(const ViApi* self, const char* text, float seconds);
    /* Drawing over the game: draw_begin, rects and texts, draw_end shows them (until the
     * next draw_end; an empty one clears). x, y, w, h: fractions of the game window (0..1
     * from its top left); size: text height as a fraction of the window's; 0xAARRGGBB. */
    void (*draw_begin)(const ViApi* self);
    void (*draw_rect)(const ViApi* self, float x, float y, float w, float h, uint32_t argb);
    void (*draw_text)(const ViApi* self, float x, float y, float size, uint32_t argb, const char* text);
    void (*draw_end)(const ViApi* self);
    /* The game's main window (HWND), NULL before it exists. */
    void* (*game_window)(void);

    /* ---- version 4 */
    /* A setting from mods\<mod name>.ini ("key = value" lines, ; comments): copied into out
     * (NUL-terminated); its length, VI_E_FAILED if not set, VI_E_ARGS if out is too small. */
    int (*config_get)(const ViApi* self, const char* key, char* out, size_t len);
    /* Every match of a pattern (start 0: the game), up to max into out; how many. */
    size_t (*find_pattern_all)(uintptr_t start, size_t len, const char* pattern, uintptr_t* out, size_t max);
    /* A line between draw_begin and draw_end; width is a fraction of the window's height. */
    void (*draw_line)(const ViApi* self, float x0, float y0, float x1, float y1, float width, uint32_t argb);
    /* The mouse cursor over the game window, as fractions of it; VI_E_FAILED without one. */
    int (*cursor_pos)(float* x, float* y);
};

#ifdef __cplusplus
}
#endif
