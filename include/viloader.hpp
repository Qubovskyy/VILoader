// VILoader mod API, C++ side: typed hooks, scoped patches, pattern helpers.
// Header-only over viloader.h; C++17.
#pragma once
#include "viloader.h"

#include <cstdlib>
#include <cstring>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace vi {

// The API this mod got in vi_mod_init. Call vi::init(api) first thing.
inline const ViApi*& api() {
    static const ViApi* a = nullptr;
    return a;
}

// False if the loader is older than this header.
inline bool init(const ViApi* a) {
    api() = a;
    return a && a->version >= VI_API_VERSION && a->size >= sizeof(ViApi);
}

inline void log(const std::string& msg) { api()->log(api(), msg.c_str()); }

// First match of an IDA-style pattern in the game, if any.
inline std::optional<uintptr_t> find(const char* pattern) {
    uintptr_t at = api()->find_pattern(0, 0, pattern);
    return at ? std::optional<uintptr_t>(at) : std::nullopt;
}

// First match in a loaded module ("kernel32.dll").
inline std::optional<uintptr_t> find_in(const char* module, const char* pattern) {
    uintptr_t base = 0;
    size_t size = 0;
    if (api()->module_info(module, &base, &size) != VI_OK) return std::nullopt;
    uintptr_t at = api()->find_pattern(base, size, pattern);
    return at ? std::optional<uintptr_t>(at) : std::nullopt;
}

// Reads a T without faulting.
template <typename T>
std::optional<T> read(uintptr_t addr) {
    T value;
    if (api()->read_memory(addr, &value, sizeof(T)) != VI_OK) return std::nullopt;
    return value;
}

// Target of a RIP-relative operand: `at` is the instruction, `offset` where
// its rel32 sits, `len` its length. "48 8B 05 <rel32>" (mov rax,[rip+x]): 3, 7.
inline std::optional<uintptr_t> rip_relative(uintptr_t at, size_t offset, size_t len) {
    auto rel = read<int32_t>(at + offset);
    if (!rel) return std::nullopt;
    return at + len + static_cast<intptr_t>(*rel);
}

// A typed hook, removed when it goes out of scope (keep it static or in a
// global to hook for the whole run).
//   static vi::Hook<int(*)(Ped*, int)> damage;
//   damage.install(addr, [](Ped* p, int amount) { return damage.original(p, amount / 2); });
template <typename Fn>
class Hook;

template <typename R, typename... A>
class Hook<R (*)(A...)> {
public:
    using Fn = R (*)(A...);
    Hook() = default;
    Hook(const Hook&) = delete;
    Hook& operator=(const Hook&) = delete;
    ~Hook() { remove(); }

    bool install(uintptr_t target, Fn detour) {
        remove();
        id_ = api()->hook(api(), target, reinterpret_cast<const void*>(detour),
                          reinterpret_cast<const void**>(&original_));
        return id_ > 0;
    }
    void remove() {
        if (id_ > 0) api()->unhook(id_);
        id_ = 0;
    }
    bool installed() const { return id_ > 0; }
    // Calls the next hook down, or the game's function.
    R original(A... args) const { return original_(std::forward<A>(args)...); }

private:
    Fn original_ = nullptr;
    int64_t id_ = 0;
};

// Bytes written now and put back when it goes out of scope (or on restore()).
class Patch {
public:
    Patch(uintptr_t addr, std::vector<uint8_t> bytes) : addr_(addr), new_(std::move(bytes)), old_(new_.size()) {
        ok_ = api()->read_memory(addr_, old_.data(), old_.size()) == VI_OK &&
              api()->write_memory(api(), addr_, new_.data(), new_.size()) == VI_OK;
    }
    Patch(const Patch&) = delete;
    Patch& operator=(const Patch&) = delete;
    ~Patch() { restore(); }
    void restore() {
        if (ok_) api()->write_memory(api(), addr_, old_.data(), old_.size());
        ok_ = false;
    }
    bool applied() const { return ok_; }

private:
    uintptr_t addr_;
    std::vector<uint8_t> new_, old_;
    bool ok_ = false;
};

// NOPs `len` bytes.
inline std::vector<uint8_t> nops(size_t len) { return std::vector<uint8_t>(len, 0x90); }

// Shares / finds a typed pointer between mods.
template <typename T>
bool publish(const char* name, T* ptr) { return api()->publish(api(), name, ptr) == VI_OK; }
template <typename T>
T* lookup(const char* name) { return static_cast<T*>(api()->lookup(name)); }

// Per-frame callback; any callable stored for the whole run.
template <typename F>
bool on_present(F f) {
    auto* boxed = new F(std::move(f));
    return api()->on_present(api(), [](void* sc, void* user) { (*static_cast<F*>(user))(sc); }, boxed) == VI_OK;
}

// A key or pad button change: f(vk, down). Runs on VILoader's input thread: set flags or queue work
// there, don't call game functions. VK_F5, 'A', VK_GAMEPAD_A...
template <typename F>
bool on_key(F f) {
    auto* boxed = new F(std::move(f));
    return api()->on_key(api(), [](uint32_t vk, int down, void* user) { (*static_cast<F*>(user))(vk, down != 0); }, boxed) == VI_OK;
}

// Is the key (or VK_GAMEPAD_* button of pad 0) down now?
inline bool key_down(uint32_t vk) { return api()->key_down(vk) != 0; }

// Pad 0-3, if connected.
inline std::optional<ViPad> pad(uint32_t index = 0) {
    ViPad p;
    if (api()->pad_state(index, &p) != VI_OK) return std::nullopt;
    return p;
}

// A line in the corner of the screen.
inline void notify(const std::string& text, float seconds = 4.0f) { api()->notify(api(), text.c_str(), seconds); }

// Drawing over the game, replaced as a whole each time a Draw ends:
//   { vi::Draw d; d.rect(0.1f, 0.1f, 0.2f, 0.05f, 0xC0000000); d.text(0.11f, 0.11f, 0.03f, 0xFFFFFFFF, "Hi"); }
// Coordinates are fractions of the game window, colours 0xAARRGGBB. An empty Draw clears.
class Draw {
public:
    Draw() { api()->draw_begin(api()); }
    Draw(const Draw&) = delete;
    Draw& operator=(const Draw&) = delete;
    ~Draw() { api()->draw_end(api()); }
    Draw& rect(float x, float y, float w, float h, uint32_t argb) {
        api()->draw_rect(api(), x, y, w, h, argb);
        return *this;
    }
    Draw& text(float x, float y, float size, uint32_t argb, const std::string& s) {
        api()->draw_text(api(), x, y, size, argb, s.c_str());
        return *this;
    }
    Draw& line(float x0, float y0, float x1, float y1, float width, uint32_t argb) {
        api()->draw_line(api(), x0, y0, x1, y1, width, argb);
        return *this;
    }
};

// Calls f(a, b, c) so a crash turns its mod off instead of ending the game.
inline int call_guarded(const void* f, uintptr_t a = 0, uintptr_t b = 0, uintptr_t c = 0, uintptr_t* ret = nullptr) {
    return api()->call_guarded(f, a, b, c, ret);
}

// A setting from mods\<this mod>.ini, as text.
inline std::optional<std::string> config(const char* key) {
    char buf[512];
    int n = api()->config_get(api(), key, buf, sizeof buf);
    if (n < 0) return std::nullopt;
    return std::string(buf, static_cast<size_t>(n));
}

// A number or bool setting, or `fallback` if it is not set or not a number ("on"/"off" count as 1/0).
inline double config(const char* key, double fallback) {
    auto v = config(key);
    if (!v) return fallback;
    if (*v == "on" || *v == "true" || *v == "yes") return 1;
    if (*v == "off" || *v == "false" || *v == "no") return 0;
    char* end = nullptr;
    double d = std::strtod(v->c_str(), &end);
    return end != v->c_str() ? d : fallback;
}

// Every match of a pattern in the game (or in a module, with find_in's lookup).
inline std::vector<uintptr_t> find_all(const char* pattern, size_t max = 4096, uintptr_t start = 0, size_t len = 0) {
    std::vector<uintptr_t> out(max);
    out.resize(api()->find_pattern_all(start, len, pattern, out.data(), max));
    return out;
}

// The mouse cursor over the game window, as fractions of it.
inline std::optional<std::pair<float, float>> cursor() {
    float x, y;
    if (api()->cursor_pos(&x, &y) != VI_OK) return std::nullopt;
    return std::make_pair(x, y);
}

}  // namespace vi
