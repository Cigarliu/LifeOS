// Process-local breadcrumbs. One worker owns one fresh scratch directory.
// No dump, command line, module path, absolute address or desktop data.
// Keep the mapping alive until process exit, including MF/COM/CRT teardown.
#include <windows.h>

namespace hevc_trace {
constexpr unsigned stage_size = 128;
constexpr unsigned file_size = 1792;
char* view = nullptr;
volatile LONG fault_seen = 0;
DWORD worker_thread = 0;

// No heap, locale, file streams or printf in the exception filter. The
// faulting thread may hold locks. Only the first terminal exception writes.
struct Text {
    char* out;
    unsigned left;
    void put(char ch) {
        if (left) {
            *out++ = ch;
            --left;
        }
    }
    void add(const char* p) {
        while (*p && left) put(*p++);
    }
    void number(ULONG_PTR n, unsigned base, unsigned width = 1) {
        char digits[2 * sizeof(ULONG_PTR) + 4];
        unsigned size = 0;
        do {
            digits[size++] = "0123456789ABCDEF"[n % base];
            n /= base;
        } while (n || size < width);
        while (size) put(digits[--size]);
    }
};

void module(Text& line, const void* ip) {
    MEMORY_BASIC_INFORMATION page{};
    if (!VirtualQuery(ip, &page, sizeof page) || page.Type != MEM_IMAGE || !page.AllocationBase) {
        line.add("unknown");
        return;
    }
    // Avoid a large allocation on a faulting thread's stack.
    static wchar_t path[32768];
    constexpr DWORD capacity = sizeof(path) / sizeof(path[0]);
    const DWORD count = GetModuleFileNameW(static_cast<HMODULE>(page.AllocationBase), path, capacity);
    if (!count || count >= capacity) {
        line.add("unknown");
    } else {
        DWORD start = count;
        while (start && path[start - 1] != L'\\' && path[start - 1] != L'/') --start;
        for (DWORD i = start; i < count && i - start < 128; ++i) {
            wchar_t c = path[i];
            line.put(c >= 32 && c < 127 ? static_cast<char>(c) : '_');
        }
    }
    line.add("+0x");
    line.number(reinterpret_cast<ULONG_PTR>(ip) - reinterpret_cast<ULONG_PTR>(page.AllocationBase), 16);
}

// Only unwind the faulting thread from its exception context. No symbol
// loading or stack dump, only image names and module-relative offsets.
// Stop at any unrecognized, inaccessible or non-monotonic stack frame.
#if defined(_M_X64)
void callers(Text& line, CONTEXT* source) {
    if (!source) return;
    __try {
        CONTEXT c=*source;
        for (unsigned i=0; i<8 && c.Rip && line.left>160; ++i) {
            DWORD64 base=0, frame=0, oldSp=c.Rsp;
            PVOID data=nullptr;
            auto runtime=RtlLookupFunctionEntry(c.Rip,&base,nullptr);
            if (runtime) {
                RtlVirtualUnwind(UNW_FLAG_NHANDLER,base,c.Rip,runtime,&c,&data,&frame,nullptr);
            } else {
                SIZE_T read=0;
                if (!ReadProcessMemory(GetCurrentProcess(),reinterpret_cast<void*>(c.Rsp),
                    &c.Rip,sizeof(c.Rip),&read) || read!=sizeof(c.Rip)) break;
                c.Rsp+=sizeof(c.Rip);
            }
            if (!c.Rip || c.Rsp<=oldSp || c.Rsp-oldSp>(1<<20)) break;
            line.add(" <- ");
            module(line,reinterpret_cast<void*>(c.Rip));
        }
    } __except(EXCEPTION_EXECUTE_HANDLER) {}
}
#endif

LONG WINAPI terminal(EXCEPTION_POINTERS* e) {
    if (!view || !e || !e->ExceptionRecord || InterlockedExchange(&fault_seen, 1))
        return EXCEPTION_EXECUTE_HANDLER;
    const auto& r = *e->ExceptionRecord;
    // The second field never overlaps the ordinary stage writer. Publish
    // the error before any best-effort module lookup in a damaged process.
    Text line{view + stage_size, file_size - stage_size - 1};
    line.add(" | code=0x");
    line.number(r.ExceptionCode, 16, 8);
    if (r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION || r.ExceptionCode == EXCEPTION_IN_PAGE_ERROR) {
        line.add(" op=");
        const ULONG_PTR op = r.NumberParameters ? r.ExceptionInformation[0] : 9;
        line.add(op == 0 ? "read" : op == 1 ? "write" : op == 8 ? "execute" : "unknown");
    }
    line.add(GetCurrentThreadId() == worker_thread ? " thread=worker" : " thread=async");
    line.add(" module=");
    module(line, r.ExceptionAddress);
#if defined(_M_X64)
    if (r.ExceptionCode != EXCEPTION_STACK_OVERFLOW) callers(line,e->ContextRecord);
#endif
    FlushViewOfFile(view, file_size);
    return EXCEPTION_EXECUTE_HANDLER;
}
} // namespace hevc_trace

extern "C" void trace_mark(const char* stage, int track, int frame) {
    using namespace hevc_trace;
    if (!view || !stage || InterlockedCompareExchange(&fault_seen, 0, 0)) return;
    // The worker's main thread is the sole stage writer. Blank padding keeps
    // a concurrent terminal record readable even during an update.
    char buffer[stage_size];
    Text line{buffer, stage_size};
    for (unsigned i = 0; i < 88 && stage[i]; ++i) {
        const unsigned char c = static_cast<unsigned char>(stage[i]);
        line.put(c >= 32 && c < 127 ? static_cast<char>(c) : '_');
    }
    if (track > 0) {
        line.add(" track=");
        line.number(static_cast<unsigned>(track), 10);
    }
    if (frame > 0) {
        line.add(" frame=");
        line.number(static_cast<unsigned>(frame), 10);
    }
    while (line.left) line.put(' ');
    CopyMemory(view, buffer, stage_size);
}

extern "C" int trace_init() {
    using namespace hevc_trace;
    if (view) return 0;
    SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    HANDLE file = CreateFileW(L"last-stage.txt", GENERIC_READ | GENERIC_WRITE,
                              FILE_SHARE_READ, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (file == INVALID_HANDLE_VALUE) return 0;
    HANDLE mapping = CreateFileMappingW(file, nullptr, PAGE_READWRITE, 0, file_size, nullptr);
    CloseHandle(file);
    if (!mapping) return 0;
    view = static_cast<char*>(MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, file_size));
    CloseHandle(mapping);
    if (!view) return 0;
    ZeroMemory(view, file_size);
    worker_thread = GetCurrentThreadId();
    trace_mark("worker", 0, 0);
    SetUnhandledExceptionFilter(terminal);
    return 1;
}
