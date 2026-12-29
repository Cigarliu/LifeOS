// GPU Engine counters live in their own short-lived process. Only its main
// thread calls this API. The Rust caller owns the target lifetime and cadence.
#include <windows.h>
#include <pdh.h>
#include <pdhmsg.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cwchar>
#include <limits>
#include <string_view>

namespace {
using Item = PDH_FMT_COUNTERVALUE_ITEM_W;
using View = std::wstring_view;
constexpr DWORD cap = 16u * 1024 * 1024;
constexpr auto more = static_cast<PDH_STATUS>(PDH_MORE_DATA);
PDH_HQUERY query = nullptr;
PDH_HCOUNTER engine = nullptr;
wchar_t prefix[32]{};

bool valid_size(DWORD bytes) {
    return bytes >= sizeof(Item) && bytes <= cap;
}

// PDH packs the name strings after the array. Never let a bad count or name
// pointer turn into an unbounded string read, even for a different PID.
bool parse(const Item* items, DWORD bytes, DWORD count, View pid, double* peaks) {
    std::fill_n(peaks, 3, -1.);
    if (!items || !valid_size(bytes) || !count || count > bytes / sizeof(Item) || pid.empty())
        return false;
    const auto base = reinterpret_cast<std::uintptr_t>(items);
    double found[3]{-1., -1., -1.};
    for (DWORD i = 0; i < count; ++i) {
        const auto& v = items[i].FmtValue;
        if (v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA) continue;
        const auto* name = items[i].szName;
        const auto addr = reinterpret_cast<std::uintptr_t>(name);
        if (addr < base || addr - base < count * sizeof(Item) || addr - base >= bytes ||
            addr % alignof(wchar_t)) return false;
        const size_t remaining = (bytes - (addr - base)) / sizeof(wchar_t);
        const size_t limit = std::min<size_t>(remaining, 1024);
        size_t len = 0;
        while (len < limit && name[len]) ++len;
        if (len == limit) return false;
        View instance(name, len);
        if (!instance.starts_with(pid) || !std::isfinite(v.doubleValue) || v.doubleValue < 0)
            continue;
        constexpr View tag = L"_engtype_";
        size_t index = instance.find(tag);
        if (index == View::npos) continue;
        auto type = instance.substr(index + tag.size());
        type = type.substr(0, type.find(L'#')); // PDH duplicate instance suffix
        if (type.empty()) continue;
        found[0] = std::max(found[0], v.doubleValue);
        if (type == L"VideoEncode") found[1] = std::max(found[1], v.doubleValue);
        if (type == L"VideoDecode") found[2] = std::max(found[2], v.doubleValue);
    }
    std::copy_n(found, 3, peaks);
    return peaks[0] >= 0;
}
}

extern "C" void meter_close() {
    if (query) PdhCloseQuery(query);
    query = nullptr;
    engine = nullptr;
    prefix[0] = 0;
}

extern "C" int meter_open(unsigned long pid) {
    meter_close();
    if (!pid || std::swprintf(prefix, 32, L"pid_%lu_", pid) <= 0) return 0;
    if (PdhOpenQueryW(nullptr, 0, &query) != ERROR_SUCCESS ||
        PdhAddEnglishCounterW(query, LR"(\GPU Engine(*)\Utilization Percentage)", 0, &engine) != ERROR_SUCCESS ||
        PdhCollectQueryData(query) != ERROR_SUCCESS) {
        meter_close();
        return 0;
    }
    return 1;
}

extern "C" int meter_tick(double* peaks3) {
    if (!peaks3) return 0;
    std::fill_n(peaks3, 3, -1.);
    if (!query || !engine || PdhCollectQueryData(query) != ERROR_SUCCESS) return 0;
    // Size the array afresh when instances change. Use a separate page-aligned,
    // zeroed buffer per read. Never retain a previous sample or a PDH pointer.
    for (int attempt = 0; attempt < 3; ++attempt) {
        DWORD size = 0, count = 0;
        if (PdhGetFormattedCounterArrayW(engine, PDH_FMT_DOUBLE, &size, &count, nullptr) != more ||
            !valid_size(size)) return 0;
        const DWORD allocated = size;
        auto* items = static_cast<Item*>(VirtualAlloc(nullptr, size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE));
        if (!items) return 0;
        auto rc = PdhGetFormattedCounterArrayW(engine, PDH_FMT_DOUBLE, &size, &count, items);
        bool ok = rc == ERROR_SUCCESS && size <= allocated && parse(items, size, count, prefix, peaks3);
        VirtualFree(items, 0, MEM_RELEASE);
        if (rc != more) return ok ? 1 : 0;
    }
    return 0;
}

extern "C" int meter_selftest() {
    struct Data {
        Item entries[7]{};
        wchar_t names[7][96]{
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_1_engtype_VideoEncode",
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_2_engtype_VideoDecode",
            L"pid_420_luid_0x00000000_0x0000F674_phys_0_eng_1_engtype_VideoEncode",
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_3_engtype_3D",
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_1_engtype_VideoEncode#1",
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_1_engtype_VideoEncode",
            L"pid_42_luid_0x00000000_0x0000F674_phys_0_eng_2_engtype_VideoDecode"
        };
    } d;
    const double values[]{4., 0., 99., 24., 13., 90., std::numeric_limits<double>::infinity()};
    for (int i = 0; i < 7; ++i) {
        d.entries[i].szName = d.names[i];
        d.entries[i].FmtValue.doubleValue = values[i];
    }
    d.entries[4].FmtValue.CStatus = PDH_CSTATUS_NEW_DATA;
    d.entries[5].FmtValue.CStatus = PDH_CSTATUS_INVALID_DATA;
    double peaks[3]{};
    auto run = [&](DWORD bytes, DWORD count) { return parse(d.entries, bytes, count, L"pid_42_", peaks); };
    if (!run(sizeof d, 7) || peaks[0] != 24. || peaks[1] != 13. || peaks[2] != 0.) return 0;
    if (!run(sizeof d, 1) || peaks[2] != -1. || peaks[0] != 4.) return 0;
    if (run(cap + 1, 7) || run(0, 7) || run(sizeof d, UINT32_MAX) || run(sizeof d, 0)) return 0;
    d.entries[1].szName = nullptr;
    if (run(sizeof d, 7) || peaks[0] != -1. || peaks[1] != -1. || peaks[2] != -1.) return 0;
    d.entries[0].szName = reinterpret_cast<wchar_t*>(d.entries);
    if (run(sizeof d, 1)) return 0;
    d.entries[0].szName = d.names[0];
    if (run(sizeof d.entries + 8, 1)) return 0; // truncated name
    d.entries[0].szName = d.names[2];
    if (run(sizeof d, 1) || peaks[0] != -1.) return 0;
    return 1;
}
