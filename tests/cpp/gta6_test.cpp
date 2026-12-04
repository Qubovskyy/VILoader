// Checks gta6.hpp's slot packing against a fake gta6 API, and that the generated header compiles.
//   python tools/gen_natives.py natives.json include/gta6_natives.hpp
//   cl /std:c++17 /W4 /EHsc /I include tests\cpp\gta6_test.cpp && gta6_test.exe
#include <cassert>
#include <cstdio>

#include "gta6_natives.hpp"

static uint64_t seen_hash, seen_args[GTA6_MAX_SLOTS];
static uint32_t seen_n, seen_nret;

static int fake_invoke(uint64_t hash, const uint64_t* args, uint32_t n, uint64_t* ret, uint32_t nret) {
    seen_hash = hash, seen_n = n, seen_nret = nret;
    for (uint32_t i = 0; i < n; i++) seen_args[i] = args[i];
    for (uint32_t i = 0; i < nret; i++) ret[i] = 0x1111111111111111ull * (i + 1);
    return VI_OK;
}

// GET_HASH_KEY("adder") in GTA V; the game folds case first.
static_assert(gta6::joaat("adder") == 0xB779A091u && gta6::joaat("ADDER") == 0xB779A091u);

int main() {
    Gta6Api fake{};
    fake.version = GTA6_API_VERSION;
    fake.size = sizeof fake;
    fake.invoke = fake_invoke;
    gta6::api() = &fake;

    gta6::Ped me = PLAYER::PLAYER_PED_ID();
    assert(seen_hash == 0x6471F11FF69D8A77ull && seen_n == 0 && seen_nret == 2);
    assert(me.lo == 0x1111111111111111ull && me.hi == 0x2222222222222222ull);

    gta6::Vector3 at = ENTITY::GET_ENTITY_COORDS(me, 1);
    assert(seen_n == 3 && seen_args[0] == me.lo && seen_args[1] == me.hi && seen_args[2] == 1 && seen_nret == 2);
    ENTITY::SET_ENTITY_COORDS(me, {at.x, at.y, at.z + 50.0f}, 0, 0, 0, 1, 0.0f);  // as in the README
    assert(seen_hash == 0xF9F5FD94F97BC258ull && seen_n == 2 + 2 + 5);

    gta6::Vector3 to{1.0f, 2.0f, 3.0f};
    float f = 0.5f;
    gta6::invoke(0x1234, to, f);
    float packed[4];
    std::memcpy(packed, seen_args, sizeof packed);
    assert(seen_n == 3 && packed[0] == 1.0f && packed[1] == 2.0f && packed[2] == 3.0f);
    float second;
    std::memcpy(&second, &seen_args[2], sizeof second);
    assert(second == 0.5f);
    std::puts("gta6.hpp: ok");
    return 0;
}
