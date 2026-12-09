// GTA VI natives in C++, over the gta6 mod (gta6.h). Header-only, C++17.
//
//   #include "gta6_natives.hpp"   // generated: tools/gen_natives.py (see README); includes this
//   VI_EXPORT int vi_mod_init(const ViApi* a) { return vi::init(a) ? 0 : 1; }
//   VI_EXPORT void vi_mod_ready(const ViApi*) {
//       if (!gta6::init()) return;
//       gta6::on_tick([] {
//           gta6::Ped me = PLAYER::PLAYER_PED_ID();
//           gta6::Vector3 at = ENTITY::GET_ENTITY_COORDS(me, true);
//       });
//   }
#pragma once
#include <cstring>
#include <type_traits>

#include "gta6.h"
#include "viloader.hpp"

namespace gta6 {

// Four packed floats in two slots, as the game moves them.
struct Vector3 {
    float x = 0, y = 0, z = 0;
    float unused = 0;
};
static_assert(sizeof(Vector3) == 16);

// Entities (peds, vehicles, objects, pickups) are 16-byte handles: two slots.
struct Handle {
    uint64_t lo = 0, hi = 0;
    bool valid() const { return lo != 0 || hi != 0; }
    friend bool operator==(const Handle& a, const Handle& b) { return a.lo == b.lo && a.hi == b.hi; }
    friend bool operator!=(const Handle& a, const Handle& b) { return !(a == b); }
};
using Entity = Handle;
using Ped = Handle;
using Vehicle = Handle;
using Object = Handle;
using Pickup = Handle;

// One-slot values.
using Any = uint64_t;
using Hash = uint32_t;
using BOOL = int;
using Cam = int;
using Blip = int;
using Interior = int;
using Volume = int;
using Prompt = int;
using ScrHandle = int;
using ItemSet = int;
using AnimScene = int;
using FireId = int;

// Results the database gives no type that fits.
template <size_t N>
struct Slots {
    uint64_t v[N];
};

inline const Gta6Api*& api() {
    static const Gta6Api* a = nullptr;
    return a;
}

// Finds the gta6 mod; call it in vi_mod_ready (after vi::init). False if it is not loaded.
inline bool init() {
    api() = vi::lookup<const Gta6Api>(GTA6_API_NAME);
    return api() && api()->version >= GTA6_API_VERSION;
}

// Once per frame on the game's script thread: the only place natives may be called.
template <typename F>
bool on_tick(F f) {
    auto* boxed = new F(std::move(f));
    return api()->on_tick([](void* user) { (*static_cast<F*>(user))(); }, boxed) == VI_OK;
}

// A native's hash by name (needs natives.json in VILoader\); 0 if unknown.
inline uint64_t hash_of(const char* name) { return api()->hash_of(name); }

// Inside a tick, while it lives: natives run as outside any game script (see Gta6Api::script).
struct NoScript {
    bool taken = api()->script(0) == VI_OK;
    NoScript() = default;
    NoScript(const NoScript&) = delete;
    NoScript& operator=(const NoScript&) = delete;
    ~NoScript() {
        if (taken) api()->script(1);
    }
};

namespace detail {
template <typename T>
constexpr uint32_t slots() { return static_cast<uint32_t>((sizeof(T) + 7) / 8); }

template <typename T>
void push(uint64_t* args, uint32_t& n, const T& v) {
    static_assert(std::is_trivially_copyable_v<T>, "native arguments are plain values");
    if (n + slots<T>() > GTA6_MAX_SLOTS) return;
    std::memcpy(args + n, &v, sizeof v);
    n += slots<T>();
}
}  // namespace detail

// Calls a native by hash: each argument takes sizeof/8 slots (rounded up), the result likewise.
// Off the tick or with an unknown hash the result is R{} (invoke_raw gives the error).
template <typename R = void, typename... A>
R invoke(uint64_t hash, const A&... a) {
    alignas(16) uint64_t args[GTA6_MAX_SLOTS] = {};
    uint32_t n = 0;
    (detail::push(args, n, a), ...);
    if constexpr (std::is_void_v<R>) {
        api()->invoke(hash, args, n, nullptr, 0);
    } else {
        static_assert(std::is_trivially_copyable_v<R> && detail::slots<R>() <= GTA6_MAX_SLOTS);
        alignas(16) uint64_t ret[detail::slots<R>()] = {};
        R r{};
        if (api()->invoke(hash, args, n, ret, detail::slots<R>()) == VI_OK) std::memcpy(&r, ret, sizeof r);
        return r;
    }
}

// The game's name hash (Jenkins one-at-a-time, lower-cased first): models, controls, stats by name.
constexpr uint32_t joaat(const char* s) {
    uint32_t h = 0;
    for (; *s; ++s) {
        char c = *s;
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
        h += static_cast<unsigned char>(c);
        h += h << 10;
        h ^= h >> 6;
    }
    h += h << 3;
    h ^= h >> 11;
    h += h << 15;
    return h;
}

// A model's key as GTA VI's model natives take it (64-bit): the low half (h1) of MurmurHash3 x64-128, seed 0,
// of the lower-cased name. MurmurHash3 is Austin Appleby's, public domain.
inline uint64_t model_key(const char* name) {
    auto rotl = [](uint64_t x, int r) { return (x << r) | (x >> (64 - r)); };
    auto fmix = [](uint64_t k) {
        k ^= k >> 33;
        k *= 0xff51afd7ed558ccdULL;
        k ^= k >> 33;
        k *= 0xc4ceb9fe1a85ec53ULL;
        return k ^ (k >> 33);
    };
    uint8_t buf[256];
    size_t len = 0;
    for (; name[len] && len < sizeof buf; ++len) {
        char c = name[len];
        buf[len] = static_cast<uint8_t>(c >= 'A' && c <= 'Z' ? c - 'A' + 'a' : c);
    }
    const uint64_t c1 = 0x87c37b91114253d5ULL, c2 = 0x4cf5ad432745937fULL;
    uint64_t h1 = 0, h2 = 0;
    size_t blocks = len / 16;
    for (size_t i = 0; i < blocks; ++i) {
        uint64_t k1, k2;
        std::memcpy(&k1, buf + i * 16, 8);
        std::memcpy(&k2, buf + i * 16 + 8, 8);
        h1 ^= rotl(k1 * c1, 31) * c2;
        h1 = (rotl(h1, 27) + h2) * 5 + 0x52dce729;
        h2 ^= rotl(k2 * c2, 33) * c1;
        h2 = (rotl(h2, 31) + h1) * 5 + 0x38495ab5;
    }
    const uint8_t* tail = buf + blocks * 16;
    size_t rest = len & 15;
    uint64_t k1 = 0, k2 = 0;
    for (size_t i = rest; i > 8; --i) k2 = (k2 << 8) | tail[i - 1];
    for (size_t i = rest < 8 ? rest : 8; i > 0; --i) k1 = (k1 << 8) | tail[i - 1];
    if (rest > 8) h2 ^= rotl(k2 * c2, 33) * c1;
    if (rest > 0) h1 ^= rotl(k1 * c1, 31) * c2;
    h1 ^= len;
    h2 ^= len;
    h1 += h2;
    h2 += h1;
    h1 = fmix(h1);
    h2 = fmix(h2);
    return h1 + h2;
}

// The C call, with its error code.
inline int invoke_raw(uint64_t hash, const uint64_t* args, uint32_t nargs, uint64_t* ret, uint32_t nret) {
    return api()->invoke(hash, args, nargs, ret, nret);
}

}  // namespace gta6
