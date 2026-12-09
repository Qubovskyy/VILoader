// Classes over the natives (gta6.hpp): entities, peds, vehicles, the player, cameras, the world, controls,
// rays, models, the game's file system and drawing in the world. Header-only, C++17; needs no generated header.
// Call everything inside a tick (Files and Models::all also work outside one).
//
//   #include "gta6_world.hpp"
//   gta6::on_tick([] {
//       using namespace gta6::sdk;
//       Ped me = Player::ped();
//       if (Controls::just_pressed("INPUT_JUMP")) me.push({0, 0, 8});
//       if (auto car = me.vehicle()) car.repair();
//       if (auto hit = Ray::from_camera(200)) World::explosion(hit.point);
//   });
//
// Hashes and arguments are from the NativeDB (CC BY 4.0) as tools/gen_natives.py gives them; the comment after
// each is the database's confidence. A native that crashes is turned off by gta6 and its calls return zero.
#pragma once
#include <cmath>
#include <functional>
#include <string>
#include <vector>

#include <cstring>

#include "gta6.hpp"

namespace gta6 {

// --- Vector3 arithmetic ---
inline Vector3 operator+(Vector3 a, Vector3 b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
inline Vector3 operator-(Vector3 a, Vector3 b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
inline Vector3 operator*(Vector3 a, float s) { return {a.x * s, a.y * s, a.z * s}; }
inline Vector3 operator*(float s, Vector3 a) { return a * s; }
inline Vector3 operator/(Vector3 a, float s) { return {a.x / s, a.y / s, a.z / s}; }
inline Vector3& operator+=(Vector3& a, Vector3 b) { return a = a + b; }
inline Vector3& operator-=(Vector3& a, Vector3 b) { return a = a - b; }
inline float dot(Vector3 a, Vector3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
inline Vector3 cross(Vector3 a, Vector3 b) { return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x}; }
inline float length(Vector3 a) { return std::sqrt(dot(a, a)); }
inline float distance(Vector3 a, Vector3 b) { return length(a - b); }
inline Vector3 normalize(Vector3 a) {
    float l = length(a);
    return l > 1e-6f ? a / l : Vector3{};
}
// The direction a camera looks with this rotation (degrees: x pitch, z yaw), as GTA's: yaw 0 looks along +Y.
inline Vector3 direction_of(Vector3 rot_deg) {
    constexpr float RAD = 3.14159265f / 180;
    float p = rot_deg.x * RAD, y = rot_deg.z * RAD;
    return {-std::sin(y) * std::cos(p), std::cos(y) * std::cos(p), std::sin(p)};
}

namespace sdk {

namespace n {  // the hashes used here
constexpr uint64_t DOES_ENTITY_EXIST = 0xD1F0E9882BD42914;            // corroborated
constexpr uint64_t GET_ENTITY_COORDS = 0x6C660BB25792A0F9;            // verified-medium
constexpr uint64_t SET_ENTITY_COORDS = 0xF9F5FD94F97BC258;            // verified-medium
constexpr uint64_t SET_ENTITY_COORDS_NO_OFFSET = 0x53E25C7ADC65CCAE;  // corroborated
constexpr uint64_t GET_ENTITY_HEADING = 0x91D0AAF83DCF226A;           // corroborated
constexpr uint64_t GET_ENTITY_ROTATION = 0x3CD34B701F635079;          // corroborated
constexpr uint64_t SET_ENTITY_ROTATION = 0x0121BBE16337CEB2;          // corroborated
constexpr uint64_t GET_ENTITY_FORWARD_VECTOR = 0xA44F6468DBED263F;    // corroborated
constexpr uint64_t GET_OFFSET_IN_WORLD = 0x4F1ED7B7E7660CD7;          // GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS
constexpr uint64_t GET_ENTITY_HEALTH = 0x158C3F087DC97878;            // verified-high
constexpr uint64_t GET_ENTITY_MAX_HEALTH = 0x92E8F3C3EA28A89F;        // verified-high
constexpr uint64_t SET_ENTITY_HEALTH = 0x742054EA53D89812;            // verified-medium
constexpr uint64_t SET_ENTITY_INVINCIBLE = 0x3BD903475A3C78C9;        // verified-medium
constexpr uint64_t FREEZE_ENTITY_POSITION = 0x294E68AB82610485;       // corroborated
constexpr uint64_t SET_ENTITY_VISIBLE = 0x37B27ED0E86B4B03;           // corroborated
constexpr uint64_t IS_ENTITY_VISIBLE = 0x805BFB3500369134;            // corroborated
constexpr uint64_t SET_ENTITY_COLLISION = 0xF6BAC47309907DF6;         // corroborated
constexpr uint64_t SET_ENTITY_HAS_GRAVITY = 0x5EF7C058F31248D7;       // corroborated
constexpr uint64_t SET_ENTITY_ALPHA = 0xE2618458F20896D4;             // corroborated
constexpr uint64_t RESET_ENTITY_ALPHA = 0xB88626548BB4610B;           // corroborated
constexpr uint64_t GET_ENTITY_MODEL = 0x6DEF2C9A2589560C;             // corroborated
constexpr uint64_t GET_ENTITY_SPEED = 0x5ACC207E04945AEF;             // corroborated
constexpr uint64_t SET_ENTITY_VELOCITY = 0x91692E90E3664484;          // corroborated
constexpr uint64_t SET_ENTITY_AS_MISSION_ENTITY = 0xF7D1A79123E63D77; // corroborated
constexpr uint64_t DELETE_ENTITY = 0x42E65B68B32C7387;                // corroborated
constexpr uint64_t IS_ENTITY_DEAD = 0x18AFB44582A4E077;               // corroborated
constexpr uint64_t IS_ENTITY_IN_AIR = 0xB68DFF497791C813;             // corroborated
constexpr uint64_t IS_ENTITY_IN_WATER = 0x53BB98DC221A3EDA;           // corroborated
constexpr uint64_t IS_ENTITY_A_PED = 0xD225B15A307E896E;              // corroborated
constexpr uint64_t IS_ENTITY_A_VEHICLE = 0xA03313B33C26950B;          // corroborated
constexpr uint64_t IS_ENTITY_AN_OBJECT = 0x5C8A0210F5D85AB9;          // corroborated
constexpr uint64_t APPLY_FORCE_TO_ENTITY = 0xCCC0F63B0EA170A2;        // corroborated
constexpr uint64_t PLAYER_PED_ID = 0x6471F11FF69D8A77;                // verified-medium
constexpr uint64_t GET_PLAYER_WANTED_LEVEL = 0xF6740262543ACD06;      // corroborated
constexpr uint64_t CLEAR_PLAYER_WANTED_LEVEL = 0x6D738559B1B46693;    // verified-medium
constexpr uint64_t IS_PED_IN_ANY_VEHICLE = 0xE2DA35F466854298;        // corroborated
constexpr uint64_t GET_VEHICLE_PED_IS_USING = 0xE5D157829F6B52FE;     // corroborated
constexpr uint64_t IS_PED_ON_FOOT = 0x4C80A64DFE011982;               // corroborated
constexpr uint64_t IS_PED_SWIMMING = 0xED6A4B3D621CD89C;              // corroborated
constexpr uint64_t IS_PED_RAGDOLL = 0xA7E3A4AAB81B1688;               // corroborated
constexpr uint64_t SET_PED_CAN_RAGDOLL = 0xA95AB1D54ED7C88F;          // corroborated
constexpr uint64_t CLEAR_PED_TASKS_IMMEDIATELY = 0x834CDF67555CB075;  // corroborated
constexpr uint64_t SET_PED_INTO_VEHICLE = 0x61E3F9C208A4F29D;         // corroborated
constexpr uint64_t SET_PED_INFINITE_AMMO_CLIP = 0x494358BE0455E1F9;   // corroborated
constexpr uint64_t GET_PED_IN_VEHICLE_SEAT = 0x8F49AC9944BF22DD;      // corroborated
constexpr uint64_t SET_VEHICLE_FIXED = 0x562E51A9867EED7D;            // corroborated
constexpr uint64_t SET_VEHICLE_ENGINE_ON = 0x3465D18749B305EB;        // corroborated
constexpr uint64_t SET_VEHICLE_ON_GROUND_PROPERLY = 0xFE1F80AD8D9CCCDA;  // corroborated
constexpr uint64_t SET_VEHICLE_FORWARD_SPEED = 0x60ED09180606D50B;    // corroborated
constexpr uint64_t GET_VEHICLE_ENGINE_HEALTH = 0xBC4DDF7E6F240053;    // corroborated
constexpr uint64_t SET_VEHICLE_ENGINE_HEALTH = 0x74B9AB107423A466;    // corroborated
constexpr uint64_t SET_VEHICLE_DOOR_OPEN = 0x5B98DBEDAAF31C6D;        // corroborated
constexpr uint64_t SET_VEHICLE_DOOR_SHUT = 0xE02F15F695C3DB46;        // corroborated
constexpr uint64_t SET_VEHICLE_DOORS_LOCKED = 0xF8A2AA2669087595;     // corroborated
constexpr uint64_t SET_VEHICLE_LIGHTS = 0x6AD351829D60F5F1;           // corroborated
constexpr uint64_t EXPLODE_VEHICLE = 0x13A896288A231261;              // corroborated
constexpr uint64_t CREATE_CAMERA = 0x15B993B9A8320786;                // checked in game
constexpr uint64_t DESTROY_CAM = 0x2802AEBAB1981F49;                  // checked in game
constexpr uint64_t SET_CAM_ACTIVE = 0x9EC7FF3778D6A435;               // checked in game
constexpr uint64_t RENDER_SCRIPT_CAMS = 0x1B6BD1B0CCD7EE98;           // checked in game
constexpr uint64_t SET_CAM_COORD = 0x611B6219061182BE;                // checked in game
constexpr uint64_t SET_CAM_ROT = 0xF52878E69C20597E;                  // checked in game: radians
constexpr uint64_t SET_CAM_FOV = 0x77262BD6D89991A6;                  // checked in game
constexpr uint64_t GET_GAMEPLAY_CAM_COORD = 0xF467A691A6ACDFDF;       // corroborated
constexpr uint64_t GET_GAMEPLAY_CAM_ROT = 0xA7D6A859FDAD2D4A;         // corroborated
constexpr uint64_t GET_GAMEPLAY_CAM_FOV = 0x311391AF095691A5;         // corroborated
constexpr uint64_t IS_CONTROL_PRESSED = 0x6A8DA5B50C5DE432;           // corroborated
constexpr uint64_t IS_CONTROL_JUST_PRESSED = 0xE224B6D0A7FBE8EF;      // corroborated
constexpr uint64_t GET_CONTROL_NORMAL = 0xACD84A9C13C36472;           // corroborated
constexpr uint64_t DISABLE_CONTROL_ACTION = 0xF863094301664992;       // verified-high
constexpr uint64_t ENABLE_CONTROL_ACTION = 0xA29B3EAACAEDDFDA;        // corroborated
constexpr uint64_t SET_CLOCK_TIME = 0x04D21127C5AD3A60;               // verified-high
constexpr uint64_t GET_CLOCK_HOURS = 0x3D4E6E6637D30DF7;              // verified-high
constexpr uint64_t GET_CLOCK_MINUTES = 0x47DC2440B1E9DDCE;            // verified-high
constexpr uint64_t GET_CLOCK_SECONDS = 0x9D4A0F7F49EFE541;            // corroborated
constexpr uint64_t PAUSE_CLOCK = 0x6D40C881B2E5A6F3;                  // corroborated
constexpr uint64_t SET_WEATHER_TYPE = 0x01F6A4A5A6E8B0E5;             // verified-high
constexpr uint64_t CLEAR_OVERRIDE_WEATHER = 0x9001C33C7F5C670E;       // corroborated
constexpr uint64_t SET_WEATHER_TYPE_FROZEN = 0x247EEB5028B53208;      // _SET_WEATHER_TYPE_FROZEN
constexpr uint64_t SET_RAIN = 0xD97CF029E6C203FA;                     // corroborated
constexpr uint64_t SET_WIND_SPEED = 0x23FB56602FF3D27D;               // corroborated
constexpr uint64_t SET_TIME_SCALE = 0xAF7AB7A9697D509F;               // corroborated
constexpr uint64_t GET_FRAME_TIME = 0xEB31C3C7A18DFDD6;               // corroborated
constexpr uint64_t GET_GAME_TIMER = 0x582C0998B0981713;               // corroborated
constexpr uint64_t ADD_EXPLOSION = 0x6256DACF8290A709;                // corroborated
constexpr uint64_t IS_WAYPOINT_ACTIVE = 0x3954A11BDFD4E440;           // corroborated
constexpr uint64_t GET_WAYPOINT_COORDS = 0x3C0878C4D64CF2F8;          // guide
constexpr uint64_t GET_GROUND_Z_AND_NORMAL = 0x9CE61954D5D63565;      // corroborated
constexpr uint64_t GET_SCREEN_COORD_FROM_WORLD_COORD = 0x3374F13934AF2850;  // corroborated
constexpr uint64_t SHAPE_TEST_LOS_PROBE = 0x5CE1AA79C886F927;         // START_EXPENSIVE_SYNCHRONOUS_..._LOS_PROBE
constexpr uint64_t GET_SHAPE_TEST_RESULT = 0xAEF704E212175383;        // checked in game
constexpr uint64_t REQUEST_MODEL = 0x9DB903CF05D701C5;                // corroborated
constexpr uint64_t HAS_MODEL_LOADED = 0x622A2E49ED7C4747;             // corroborated
constexpr uint64_t IS_MODEL_IN_CDIMAGE = 0x8E930071290C4928;          // corroborated
constexpr uint64_t SET_MODEL_AS_NO_LONGER_NEEDED = 0xD742B065B5269106;  // corroborated
constexpr uint64_t IS_MODEL_VALID = 0xF848F103C6D37271;               // corroborated
constexpr uint64_t IS_MODEL_A_VEHICLE = 0xD21824F5CAB09D98;           // corroborated
constexpr uint64_t IS_MODEL_A_PED = 0x292E82253C0F6216;               // corroborated
constexpr uint64_t SET_PLAYER_MODEL = 0x895CEAF912BFC7FF;             // corroborated; queued, model key 64-bit
constexpr uint64_t GET_CLOSEST_VEHICLE = 0xC9BAE7E4AD0BA2FC;          // corroborated
constexpr uint64_t GET_CLOSEST_PED = 0x58807E9B3CC54789;              // corroborated
constexpr uint64_t CREATE_PED_ASYNC = 0x84FAC91ED5FE7B56;             // VI_CREATE_PED_ASYNC, inferred-medium
constexpr uint64_t SET_CURRENT_PED_WEAPON = 0xAB6883F352096D4D;       // corroborated
constexpr uint64_t IS_WEAPON_VALID = 0xA30CCB4C6C838EE9;              // corroborated
}  // namespace n

class Vehicle;

// Any ped, vehicle or object. Converts to gta6::Handle, so it passes to the generated natives as is.
class Entity {
public:
    Handle h;
    Entity() = default;
    Entity(Handle handle) : h(handle) {}
    operator Handle() const { return h; }
    explicit operator bool() const { return h.valid() && exists(); }
    friend bool operator==(const Entity& a, const Entity& b) { return a.h == b.h; }
    friend bool operator!=(const Entity& a, const Entity& b) { return a.h != b.h; }

    bool exists() const { return h.valid() && invoke<BOOL>(n::DOES_ENTITY_EXIST, h); }
    bool is_ped() const { return invoke<BOOL>(n::IS_ENTITY_A_PED, h); }
    bool is_vehicle() const { return invoke<BOOL>(n::IS_ENTITY_A_VEHICLE, h); }
    bool is_object() const { return invoke<BOOL>(n::IS_ENTITY_AN_OBJECT, h); }
    // The model's key (64-bit, gta6::model_key of its name).
    uint64_t model() const { return invoke<uint64_t>(n::GET_ENTITY_MODEL, h); }

    Vector3 position() const { return invoke<Vector3>(n::GET_ENTITY_COORDS, h, BOOL{1}); }
    // Moves it there; `clear_area` lets the game push others out of the way.
    void set_position(Vector3 at, bool clear_area = true) const {
        invoke(n::SET_ENTITY_COORDS, h, at, BOOL{0}, BOOL{0}, BOOL{0}, BOOL{clear_area}, 0.0f);
    }
    // Moves it without the offset the game adds for a ped's feet.
    void set_position_exact(Vector3 at) const { invoke(n::SET_ENTITY_COORDS_NO_OFFSET, h, at, BOOL{0}, BOOL{0}, BOOL{0}, 0.0f); }
    float heading() const { return invoke<float>(n::GET_ENTITY_HEADING, h); }
    // As the game gives it, rotation order 2 (no SET heading: SET_ENTITY_HEADING crashed in tests).
    Vector3 rotation() const { return invoke<Vector3>(n::GET_ENTITY_ROTATION, h, 2); }
    void set_rotation(Vector3 rot) const { invoke(n::SET_ENTITY_ROTATION, h, rot, 2, BOOL{1}); }
    // Turns it about the vertical axis by `delta`, in the units rotation() gives (SET_ENTITY_HEADING crashed).
    void turn(float delta) const {
        Vector3 r = rotation();
        r.z += delta;
        set_rotation(r);
    }
    Vector3 forward() const { return invoke<Vector3>(n::GET_ENTITY_FORWARD_VECTOR, h); }
    // A point in its own space (x right, y forward, z up) in the world's.
    Vector3 offset(Vector3 local) const { return invoke<Vector3>(n::GET_OFFSET_IN_WORLD, h, local); }

    float speed() const { return invoke<float>(n::GET_ENTITY_SPEED, h); }
    void set_velocity(Vector3 v) const { invoke(n::SET_ENTITY_VELOCITY, h, v); }
    // An instant push (world space), as a jump or a blast would give.
    void push(Vector3 force) const {
        invoke(n::APPLY_FORCE_TO_ENTITY, h, 1, force, Vector3{}, 0, BOOL{0}, BOOL{1}, BOOL{1}, BOOL{0}, BOOL{1});
    }

    int health() const { return invoke<int>(n::GET_ENTITY_HEALTH, h); }
    int max_health() const { return invoke<int>(n::GET_ENTITY_MAX_HEALTH, h, BOOL{0}); }
    void set_health(int hp) const { invoke(n::SET_ENTITY_HEALTH, h, hp, Handle{}, BOOL{0}, BOOL{0}); }
    bool dead() const { return invoke<BOOL>(n::IS_ENTITY_DEAD, h); }
    bool in_air() const { return invoke<BOOL>(n::IS_ENTITY_IN_AIR, h); }
    bool in_water() const { return invoke<BOOL>(n::IS_ENTITY_IN_WATER, h); }

    void set_invincible(bool on) const { invoke(n::SET_ENTITY_INVINCIBLE, h, BOOL{on}); }
    void set_frozen(bool on) const { invoke(n::FREEZE_ENTITY_POSITION, h, BOOL{on}); }
    bool visible() const { return invoke<BOOL>(n::IS_ENTITY_VISIBLE, h); }
    void set_visible(bool on) const { invoke(n::SET_ENTITY_VISIBLE, h, BOOL{on}); }
    void set_collision(bool on) const { invoke(n::SET_ENTITY_COLLISION, h, BOOL{on}, BOOL{on}, BOOL{1}); }
    void set_gravity(bool on) const { invoke(n::SET_ENTITY_HAS_GRAVITY, h, BOOL{on}); }
    // 0 (see-through) to 255; 255 resets it.
    void set_alpha(int a) const {
        if (a >= 255) invoke(n::RESET_ENTITY_ALPHA, h);
        else invoke(n::SET_ENTITY_ALPHA, h, a, BOOL{0});
    }
    // Takes it over from whoever made it and removes it; the handle is cleared.
    void remove() {
        invoke(n::SET_ENTITY_AS_MISSION_ENTITY, h, BOOL{1}, BOOL{1});
        invoke(n::DELETE_ENTITY, &h);
        h = {};
    }
};

class Ped : public Entity {
public:
    using Entity::Entity;
    bool in_vehicle() const { return invoke<BOOL>(n::IS_PED_IN_ANY_VEHICLE, h, BOOL{0}, BOOL{0}, BOOL{0}); }
    // The vehicle it is in or getting into; empty when on foot.
    Vehicle vehicle() const;
    bool on_foot() const { return invoke<BOOL>(n::IS_PED_ON_FOOT, h); }
    bool swimming() const { return invoke<BOOL>(n::IS_PED_SWIMMING, h); }
    bool ragdoll() const { return invoke<BOOL>(n::IS_PED_RAGDOLL, h); }
    void set_can_ragdoll(bool on) const { invoke(n::SET_PED_CAN_RAGDOLL, h, BOOL{on}); }
    // Stops whatever it does at once.
    void stop() const { invoke(n::CLEAR_PED_TASKS_IMMEDIATELY, h, BOOL{0}, BOOL{0}); }
    // Experimental: asks the game for a ped of a model at a place (VI_CREATE_PED_ASYNC; needs the lent game
    // script). Gives the game's request id, 0 if refused; the ped comes later (World::closest_ped finds it).
    static uint64_t spawn_async(uint64_t model_key, Vector3 at, float heading = 0) {
        return invoke<uint64_t>(n::CREATE_PED_ASYNC, model_key, at, heading, BOOL{0}, BOOL{0}, BOOL{1}, uint64_t{0},
                                uint64_t{0}, 0, BOOL{0}, Handle{}, 0);
    }
    // Equips a weapon it has.
    void equip_weapon(Hash weapon) const { invoke(n::SET_CURRENT_PED_WEAPON, h, weapon, BOOL{1}, 0, BOOL{0}, BOOL{0}, 0); }
    // Seat -1 is the driver's.
    void put_into(const Entity& vehicle, int seat = -1) const { invoke(n::SET_PED_INTO_VEHICLE, h, vehicle.h, seat); }
    void set_infinite_ammo(bool on) const { invoke(n::SET_PED_INFINITE_AMMO_CLIP, h, BOOL{on}); }
};

class Vehicle : public Entity {
public:
    using Entity::Entity;
    Ped driver() const { return seat(-1); }
    Ped seat(int index) const { return invoke<Handle>(n::GET_PED_IN_VEHICLE_SEAT, h, index); }
    void repair() const { invoke(n::SET_VEHICLE_FIXED, h); }
    void set_engine(bool on) const { invoke(n::SET_VEHICLE_ENGINE_ON, h, BOOL{on}, BOOL{1}, BOOL{!on}); }
    float engine_health() const { return invoke<float>(n::GET_VEHICLE_ENGINE_HEALTH, h); }
    void set_engine_health(float v) const { invoke(n::SET_VEHICLE_ENGINE_HEALTH, h, v); }
    // Puts it back on its wheels.
    void flip_upright() const { invoke(n::SET_VEHICLE_ON_GROUND_PROPERLY, h, BOOL{0}, 0, BOOL{0}); }
    void set_forward_speed(float mps) const { invoke(n::SET_VEHICLE_FORWARD_SPEED, h, mps, BOOL{0}); }
    void open_door(int door, bool instantly = false) const { invoke(n::SET_VEHICLE_DOOR_OPEN, h, door, BOOL{0}, BOOL{instantly}); }
    void shut_door(int door, bool instantly = false) const { invoke(n::SET_VEHICLE_DOOR_SHUT, h, door, BOOL{instantly}); }
    // 1 unlocked, 2 locked (as GTA V).
    void set_locked(int status) const { invoke(n::SET_VEHICLE_DOORS_LOCKED, h, status); }
    // 0 normal, 1 always off, 2 always on (as GTA V).
    void set_lights(int state) const { invoke(n::SET_VEHICLE_LIGHTS, h, state); }
    void explode() const { invoke(n::EXPLODE_VEHICLE, h, BOOL{1}, BOOL{0}, Handle{}); }

    // A vehicle of a model in front of the player, as the game's vehicle cheats spawn them (it gives no handle:
    // World::closest_vehicle finds it). False if the game's spawn was not found or crashed.
    static bool spawn(uint64_t model_key) { return api()->spawn_vehicle(model_key) == VI_OK; }
    // The models the game's own vehicle cheats spawn.
    static std::vector<uint64_t> cheat_models() {
        std::vector<uint64_t> v(static_cast<size_t>(api()->cheat_vehicles(nullptr, 0)));
        if (!v.empty()) api()->cheat_vehicles(v.data(), static_cast<int>(v.size()));
        return v;
    }
};

inline Vehicle Ped::vehicle() const { return Vehicle(invoke<Handle>(n::GET_VEHICLE_PED_IS_USING, h, BOOL{0})); }

// The local player.
struct Player {
    static Ped ped() { return Ped(invoke<Handle>(n::PLAYER_PED_ID)); }
    static Vehicle vehicle() { return ped().vehicle(); }
    static int wanted_level() { return invoke<int>(n::GET_PLAYER_WANTED_LEVEL, ped().h); }
    static void clear_wanted() { invoke(n::CLEAR_PLAYER_WANTED_LEVEL, ped().h); }
    // Becomes a ped model: request it first (Model::request) and call once it is loaded. The game queues it.
    static void set_model(uint64_t model_key) { invoke(n::SET_PLAYER_MODEL, 0, model_key, BOOL{0}); }
};

// A script camera, shown instead of the game's while it lives and is active. Creating one needs a game script
// that can own it: gta6 lends one when it has found it (viloader.log: "ticks run as game script").
class Camera {
public:
    Camera() = default;
    explicit Camera(float fov) {
        id_ = invoke<Cam>(n::CREATE_CAMERA, joaat("DEFAULT_SCRIPTED_CAMERA"), BOOL{0});
        if (id_ > 0) set_fov(fov);
    }
    Camera(const Camera&) = delete;
    Camera& operator=(const Camera&) = delete;
    Camera(Camera&& o) noexcept : id_(o.id_), shown_(o.shown_) { o.id_ = 0, o.shown_ = false; }
    Camera& operator=(Camera&& o) noexcept {
        if (this != &o) destroy(), id_ = o.id_, shown_ = o.shown_, o.id_ = 0, o.shown_ = false;
        return *this;
    }
    ~Camera() { destroy(); }

    explicit operator bool() const { return id_ > 0; }
    Cam id() const { return id_; }
    void set_position(Vector3 at) const { invoke(n::SET_CAM_COORD, id_, at, BOOL{0}); }
    // Degrees (x pitch, y roll, z yaw); this build's SET_CAM_ROT takes radians.
    void set_rotation(Vector3 deg) const {
        constexpr float RAD = 3.14159265f / 180;
        invoke(n::SET_CAM_ROT, id_, Vector3{deg.x * RAD, deg.y * RAD, deg.z * RAD}, 2, BOOL{0});
    }
    void set_fov(float deg) const { invoke(n::SET_CAM_FOV, id_, deg); }
    void show(bool on, int ease_ms = 0) {
        if (id_ <= 0 || on == shown_) return;
        invoke(n::SET_CAM_ACTIVE, id_, BOOL{on});
        invoke(n::RENDER_SCRIPT_CAMS, BOOL{on}, BOOL{ease_ms > 0}, ease_ms, BOOL{1}, BOOL{0}, 0);
        shown_ = on;
    }
    void destroy() {
        if (id_ <= 0) return;
        show(false);
        invoke(n::DESTROY_CAM, id_, BOOL{0});
        id_ = 0;
    }

    // The game's own camera.
    static Vector3 gameplay_position() { return invoke<Vector3>(n::GET_GAMEPLAY_CAM_COORD); }
    static Vector3 gameplay_rotation() { return invoke<Vector3>(n::GET_GAMEPLAY_CAM_ROT, 2); }
    static float gameplay_fov() { return invoke<float>(n::GET_GAMEPLAY_CAM_FOV); }

private:
    Cam id_ = 0;
    bool shown_ = false;
};

// Inputs by name ("INPUT_JUMP", "INPUT_SPRINT", ...) through the game's control system, pad 0.
struct Controls {
    static bool pressed(const char* input) { return invoke<BOOL>(n::IS_CONTROL_PRESSED, 0, joaat(input)); }
    static bool just_pressed(const char* input) { return invoke<BOOL>(n::IS_CONTROL_JUST_PRESSED, 0, joaat(input)); }
    // -1..1 for sticks and mouse, 0..1 for triggers.
    static float value(const char* input) { return invoke<float>(n::GET_CONTROL_NORMAL, 0, joaat(input)); }
    // Until the end of this frame: call every tick to keep it off.
    static void disable(const char* input) { invoke(n::DISABLE_CONTROL_ACTION, 0, joaat(input), BOOL{1}); }
    static void enable(const char* input) { invoke(n::ENABLE_CONTROL_ACTION, 0, joaat(input), BOOL{1}); }
};

struct Time {
    static int hours() { return invoke<int>(n::GET_CLOCK_HOURS); }
    static int minutes() { return invoke<int>(n::GET_CLOCK_MINUTES); }
    static int seconds() { return invoke<int>(n::GET_CLOCK_SECONDS); }
    static void set(int h, int m, int s = 0) { invoke(n::SET_CLOCK_TIME, h, m, s, BOOL{0}); }
    static void pause(bool on) { invoke(n::PAUSE_CLOCK, BOOL{on}, BOOL{0}); }
    // Seconds the last frame took.
    static float frame() { return invoke<float>(n::GET_FRAME_TIME); }
    // Milliseconds since the game started.
    static int game_timer() { return invoke<int>(n::GET_GAME_TIMER); }
    // 1 normal, down to 0.05; slow motion.
    static void set_scale(float s) { invoke(n::SET_TIME_SCALE, s); }
};

struct World {
    // "EXTRASUNNY", "CLEAR", "CLOUDS", "OVERCAST", "FOGGY", "RAIN", "THUNDER", "SMOG", "WINDY".
    static void set_weather(const char* name) {
        invoke(n::SET_WEATHER_TYPE, joaat(name), BOOL{1}, BOOL{1}, BOOL{1}, 0.0f, BOOL{0}, BOOL{0});
    }
    static void clear_weather() { invoke(n::CLEAR_OVERRIDE_WEATHER); }
    static void freeze_weather(bool on) { invoke(n::SET_WEATHER_TYPE_FROZEN, BOOL{on}); }
    static void set_rain(float level) { invoke(n::SET_RAIN, level); }
    static void set_wind(float speed) { invoke(n::SET_WIND_SPEED, speed); }
    static void explosion(Vector3 at, int type = 0, float damage = 1, bool audible = true, float shake = 1) {
        invoke(n::ADD_EXPLOSION, at, type, damage, BOOL{audible}, BOOL{0}, shake);
    }
    // The height of the ground under (x, y) once it is loaded; false if it is not.
    static bool ground_z(float x, float y, float& z) {
        Vector3 probe{x, y, 1500.0f}, ground{}, normal{};
        if (!invoke<BOOL>(n::GET_GROUND_Z_AND_NORMAL, probe, &ground, &normal) || ground.x == 0) return false;
        z = ground.x;
        return true;
    }
    static bool waypoint(Vector3& at) {
        if (!invoke<BOOL>(n::IS_WAYPOINT_ACTIVE)) return false;
        at = invoke<Vector3>(n::GET_WAYPOINT_COORDS);
        return true;
    }
    // The vehicle nearest a point within `radius` m (any model); empty if none.
    static Vehicle closest_vehicle(Vector3 at, float radius) {
        return Vehicle(invoke<Handle>(n::GET_CLOSEST_VEHICLE, at, radius, uint64_t{0}, 70));
    }
    // The ped nearest a point within `radius` m, other than `ignore`; empty if none.
    static Ped closest_ped(Vector3 at, float radius, Entity ignore = {}) {
        alignas(16) Handle found{};
        if (!invoke<BOOL>(n::GET_CLOSEST_PED, at, radius, BOOL{1}, BOOL{1}, &found, BOOL{0}, BOOL{0}, BOOL{0}, -1))
            return {};
        return found == ignore.h ? Ped{} : Ped(found);
    }
    // Where a world point is on screen (0..1 each way); false when behind the camera or off screen.
    static bool to_screen(Vector3 world, float& x, float& y) {
        return invoke<BOOL>(n::GET_SCREEN_COORD_FROM_WORLD_COORD, world, &x, &y);
    }
};

#ifdef _MSC_VER
#pragma warning(push)
#pragma warning(disable : 4324)  // padded for the aligned vectors
#endif
// A line through the world, as the game's collision sees it.
struct Ray {
    bool hit = false;
    alignas(16) Vector3 point{};
    alignas(16) Vector3 normal{};
    Entity entity;  // what it hit, with entity flags
    explicit operator bool() const { return hit; }

    // Flags as the game's: 1 the map. Entity hits crashed GET_SHAPE_TEST_RESULT in tests (gta6 then turns it off
    // for the session), so the default is the map only. `ignore` is left out.
    static Ray cast(Vector3 from, Vector3 to, Entity ignore = {}, int flags = 1) {
        // The game turns the hit into a script handle and crashed doing so for a lent script: none for rays.
        NoScript no_script;
        Ray r;
        int test = invoke<int>(n::SHAPE_TEST_LOS_PROBE, from, to, flags, ignore.h, 7);
        BOOL hit = 0;
        Handle e{};
        invoke<Hash>(n::GET_SHAPE_TEST_RESULT, test, &hit, &r.point, &r.normal, &e, BOOL{0});
        r.hit = hit != 0;
        r.entity = Entity(e);
        return r;
    }
    // From the game's camera straight ahead, ignoring the player.
    static Ray from_camera(float range) {
        Vector3 from = Camera::gameplay_position();
        return cast(from, from + direction_of(Camera::gameplay_rotation()) * range, Player::ped());
    }
};
#ifdef _MSC_VER
#pragma warning(pop)
#endif

// A model by its key (64-bit). Streaming: request, wait until loaded (a tick or more), use, release.
struct Model {
    uint64_t key = 0;
    Model() = default;
    Model(uint64_t k) : key(k) {}
    Model(const char* name) : key(model_key(name)) {}
    // In the game's files at all.
    bool exists() const { return invoke<BOOL>(n::IS_MODEL_IN_CDIMAGE, key); }
    bool valid() const { return invoke<BOOL>(n::IS_MODEL_VALID, key); }
    bool is_vehicle() const { return invoke<BOOL>(n::IS_MODEL_A_VEHICLE, key); }
    bool is_ped() const { return invoke<BOOL>(n::IS_MODEL_A_PED, key); }
    void request() const { invoke(n::REQUEST_MODEL, key, BOOL{0}); }
    bool loaded() const { return invoke<BOOL>(n::HAS_MODEL_LOADED, key); }
    void release() const { invoke(n::SET_MODEL_AS_NO_LONGER_NEEDED, key); }

    // Every model key the game knows: peds, vehicles and objects (tens of thousands; sort them with is_vehicle /
    // is_ped, a few thousand a tick).
    static std::vector<uint64_t> all() {
        std::vector<uint64_t> v(static_cast<size_t>(api()->models(nullptr, 0)));
        if (!v.empty()) v.resize(static_cast<size_t>(api()->models(v.data(), static_cast<int>(v.size()))));
        return v;
    }
};

// The game's file system: what is mounted ("common:/", "platform:/"...) and the files under it, inside the .rpf
// archives too (as the game itself lists them).
struct Files {
    struct Entry {
        std::string name;  // inside an archive a path
        uint64_t size;
        uint32_t attributes;
        bool folder() const { return (attributes & 0x10) != 0; }
    };
    static std::vector<std::string> mounts() {
        std::vector<std::string> out;
        std::vector<char> buf(16384);
        api()->mounts(buf.data(), static_cast<int>(buf.size()));
        for (const char* p = buf.data(); *p; p += std::strlen(p) + 1) out.emplace_back(p);
        return out;
    }
    // Empty if nothing is there or nothing is mounted there.
    static std::vector<Entry> list(const std::string& path) {
        std::vector<Entry> out;
        api()->list_files(path.c_str(),
                          [](void* user, const char* name, uint64_t size, uint32_t attributes) {
                              static_cast<std::vector<Entry>*>(user)->push_back({name, size, attributes});
                          },
                          &out);
        return out;
    }
    // The whole file, as the device gives it; empty if it cannot be read.
    static std::vector<uint8_t> read(const std::string& path) {
        uint64_t size = 0;
        int rc = api()->read_file(path.c_str(), nullptr, 0, &size);
        if (rc != VI_E_ARGS || size == 0 || size > (1ull << 31)) return {};
        std::vector<uint8_t> data(static_cast<size_t>(size));
        if (api()->read_file(path.c_str(), data.data(), size, &size) != VI_OK) return {};
        data.resize(static_cast<size_t>(size));
        return data;
    }
};

// Drawing in the world over the game, inside a vi::Draw.
struct Screen {
    static bool point(Vector3 world, float& x, float& y) { return World::to_screen(world, x, y); }
    static void line(vi::Draw& d, Vector3 a, Vector3 b, float width, uint32_t argb) {
        float ax, ay, bx, by;
        if (point(a, ax, ay) && point(b, bx, by)) d.line(ax, ay, bx, by, width, argb);
    }
    static void text(vi::Draw& d, Vector3 at, float size, uint32_t argb, const std::string& s) {
        float x, y;
        if (point(at, x, y)) d.text(x, y, size, argb, s);
    }
    // A box around a point, `half` m each way.
    static void box(vi::Draw& d, Vector3 c, float half, uint32_t argb) {
        for (int i = 0; i < 4; ++i) {
            float sx = (i & 1) ? half : -half, sy = (i & 2) ? half : -half;
            line(d, c + Vector3{sx, sy, -half}, c + Vector3{sx, sy, half}, 0.002f, argb);
            line(d, c + Vector3{sx, -half, sy}, c + Vector3{sx, half, sy}, 0.002f, argb);
            line(d, c + Vector3{-half, sx, sy}, c + Vector3{half, sx, sy}, 0.002f, argb);
        }
    }
};

}  // namespace sdk
}  // namespace gta6
