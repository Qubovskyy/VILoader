// Runs a native handler under an SEH frame (Rust cannot catch a hardware exception itself).
#include <windows.h>

// 0 on a normal return; the exception code if the handler raised one.
unsigned long gta6_guarded_native(void (*handler)(void*), void* context) {
    unsigned long code = 0;
    __try {
        handler(context);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        return code ? code : 1;
    }
    return 0;
}
