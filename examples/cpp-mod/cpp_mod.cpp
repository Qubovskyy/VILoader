// Example C++ mod: counts frames, shares a function with other mods.
// Build (x64 Native Tools prompt): cl /std:c++17 /O2 /LD /EHsc /I..\..\include cpp_mod.cpp
// then copy cpp_mod.dll to mods\.
#include "viloader.hpp"

#include <atomic>

static std::atomic<uint64_t> frames{0};

// Other mods can call this after vi::lookup<...>("cpp_mod.frames").
static uint64_t frame_count() { return frames.load(); }
using FrameCount = uint64_t (*)();
static FrameCount shared = frame_count;

VI_EXPORT int vi_mod_init(const ViApi* api) {
    if (!vi::init(api)) return 1;
    vi::log("hello from C++, game at " + std::to_string(api->game_base));
    vi::publish("cpp_mod.frames", &shared);
    vi::on_present([](void*) {
        if (++frames % 600 == 0) vi::log(std::to_string(frames.load()) + " frames");
    });
    return 0;
}
