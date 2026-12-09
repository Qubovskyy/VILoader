// Runs a native handler under an SEH frame (Rust cannot catch a hardware exception itself).
#include <windows.h>
#include <string.h>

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

// Calls f with six 8-byte arguments (a function taking fewer ignores the rest); 0 or the exception code.
unsigned long gta6_guarded_call(void* f, const unsigned long long a[6], unsigned long long* ret) {
    typedef unsigned long long (*fn6)(unsigned long long, unsigned long long, unsigned long long,
                                      unsigned long long, unsigned long long, unsigned long long);
    unsigned long code = 0;
    __try {
        *ret = ((fn6)f)(a[0], a[1], a[2], a[3], a[4], a[5]);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        return code ? code : 1;
    }
    return 0;
}

// Copies len bytes from game memory that may go away; 0 or the exception code.
unsigned long gta6_guarded_read(void* dst, const void* src, size_t len) {
    unsigned long code = 0;
    __try {
        memcpy(dst, src, len);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        return code ? code : 1;
    }
    return 0;
}
