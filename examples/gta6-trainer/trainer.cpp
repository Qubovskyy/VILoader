// F8 shows or hides a box with the player's position, drawn over the game.
// Shows the pieces together: a key (input thread) sets a flag, the tick (game thread) calls natives,
// the overlay draws. Natives by hash here; with the generated gta6_natives.hpp it would be
// PLAYER::PLAYER_PED_ID() and ENTITY::GET_ENTITY_COORDS(ped, true).
// Build: cl /std:c++17 /O2 /LD /EHsc /I include examples\gta6-trainer\trainer.cpp
#include <atomic>
#include <cstdio>

#include "gta6.hpp"

constexpr uint64_t PLAYER_PED_ID = 0x6471F11FF69D8A77;      // () -> Ped
constexpr uint64_t GET_ENTITY_COORDS = 0x6C660BB25792A0F9;  // (Entity, BOOL alive) -> Vector3

static std::atomic<bool> shown{false};

VI_EXPORT int vi_mod_init(const ViApi* api) { return vi::init(api) ? 0 : 1; }

VI_EXPORT void vi_mod_ready(const ViApi*) {
    if (!gta6::init()) {
        vi::log("the gta6 mod is not loaded");
        return;
    }
    vi::on_key([](uint32_t vk, bool down) {
        if (vk == 0x77 /* VK_F8 */ && down) {
            shown = !shown;
            vi::notify(shown ? "position on" : "position off", 2.0f);
        }
    });
    gta6::on_tick([] {
        if (!shown) {
            vi::Draw clear;  // an empty draw clears ours
            return;
        }
        gta6::Ped me = gta6::invoke<gta6::Ped>(PLAYER_PED_ID);
        gta6::Vector3 at = gta6::invoke<gta6::Vector3>(GET_ENTITY_COORDS, me, gta6::BOOL{1});
        char line[96];
        std::snprintf(line, sizeof line, "x %.1f   y %.1f   z %.1f", at.x, at.y, at.z);
        vi::Draw()
            .rect(0.02f, 0.02f, 0.22f, 0.05f, 0xC0101014)
            .text(0.03f, 0.03f, 0.03f, 0xFFFFFFFF, line);
    });
}
