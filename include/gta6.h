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
#define GTA6_API_VERSION 3
#define GTA6_MAX_SLOTS 32

typedef void (*Gta6TickCallback)(void* user);
/* A file the game's file system lists: its name (inside an archive a path), size and attributes (0x10: folder). */
typedef void (*Gta6FileCallback)(void* user, const char* name, uint64_t size, uint32_t attributes);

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

    /* ---- version 3: the game's own stores */
    /* Every model key the game knows (peds, vehicles, objects): 64-bit, the low half of MurmurHash3 x64-128 of
       the lower-cased name (gta6::model_key). Up to max into out (may be NULL); the count. */
    int (*models)(uint64_t* out, int max);
    /* The file system's mount prefixes ("common:/", "platform:/"...) into out, each ending with a 0, then a 0;
       their count. */
    int (*mounts)(char* out, int size);
    /* cb for every file the game lists under path ("common:/data"), inside the .rpf archives too; the count,
       VI_E_FAILED if nothing is mounted there. */
    int (*list_files)(const char* path, Gta6FileCallback cb, void* user);
    /* A whole file through the game's file system into buf if max is enough (else VI_E_ARGS); *size gets its
       size as the device gives it (a resource may come compressed). VI_E_FAILED: no such file. */
    int (*read_file)(const char* path, void* buf, uint64_t max, uint64_t* size);
    /* Spawns a vehicle of a model key in front of the player, as the game's vehicle cheats do. In a tick. */
    int (*spawn_vehicle)(uint64_t key);
    /* The model keys of the game's own vehicle cheats; the count. */
    int (*cheat_vehicles)(uint64_t* out, int max);
} Gta6Api;

#ifdef __cplusplus
}
#endif
