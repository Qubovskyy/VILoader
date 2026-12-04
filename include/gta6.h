/* GTA VI script natives for VILoader mods: what the gta6 mod (mods/gta6) publishes as "gta6".
 *
 *   const Gta6Api* g = (const Gta6Api*)api->lookup(GTA6_API_NAME);   // in vi_mod_ready
 *   g->on_tick(my_tick, NULL);                                      // natives only inside a tick
 *
 * Arguments and results are 8-byte slots; an entity (Ped, Vehicle...) or a Vector3 takes two.
 * Hashes and names: ScriptHook VI's NativeDB (github.com/modpapi/scripthook-vi, CC BY 4.0). */
#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define GTA6_API_NAME "gta6"
#define GTA6_API_VERSION 2
#define GTA6_MAX_SLOTS 32

typedef void (*Gta6TickCallback)(void* user);

typedef struct Gta6Api {
    uint32_t version;
    uint32_t size;
    uint32_t native_count;
    /* The handler of a native, 0 if there is none with that hash. */
    uintptr_t (*native)(uint64_t hash);
    /* Calls a native; only inside an on_tick callback (VI_E_FAILED elsewhere), VI_E_ARGS for an unknown hash. */
    int (*invoke)(uint64_t hash, const uint64_t* args, uint32_t nargs, uint64_t* ret, uint32_t nret);
    /* cb(user) once per frame on the game's script thread, after the game's scripts. */
    int (*on_tick)(Gta6TickCallback cb, void* user);
    /* A native's hash by name, 0 if unknown; needs natives.json (the NativeDB) next to gta6.dll (VILoader). */
    uint64_t (*hash_of)(const char* name);
    /* Version 2. Inside a tick: 0 takes the game script lent to the ticks away (natives run as outside any
       script), 1 gives it back. GET_SHAPE_TEST_RESULT needs it away: it makes a script handle of what a ray hit and
       crashes on the map. VI_E_FAILED outside a tick or when no script is lent. */
    int (*script)(int on);
} Gta6Api;

#ifdef __cplusplus
}
#endif
