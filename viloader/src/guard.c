// Calls a mod's function under an SEH frame: Rust cannot catch a hardware exception itself.
#include <windows.h>
#include <stdint.h>

typedef uintptr_t (*vi_fn3)(uintptr_t, uintptr_t, uintptr_t);

// 0 and *ret on a normal return; the exception code if the call raised one.
unsigned long vi_guarded_call(void* f, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t* ret) {
    unsigned long code = 0;
    __try {
        *ret = ((vi_fn3)f)(a, b, c);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        return code ? code : 1;
    }
    return 0;
}
