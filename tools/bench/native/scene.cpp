// A deterministic, off-screen desktop fixture. No files, time or window pixels
// participate in the image. Coordinates of both quality crops stay physical.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include "lab.h"
#include <windows.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cwchar>
#include <cstring>

namespace {
using Color = unsigned; // RRGGBB
constexpr Color ink = 0x172136, muted = 0x606D81, pearl = 0xF5F7FA, white = 0xFFFFFF;
constexpr Color mint = 0x81E4C3, lilac = 0xC9A4FF, gold = 0xFFCB80;
constexpr wchar_t sans[] = L"Segoe UI", mono[] = L"Consolas", cn[] = L"Microsoft YaHei UI";
COLORREF color(Color x) { return RGB(x >> 16, (x >> 8) & 255, x & 255); }

struct Canvas {
    HDC dc = nullptr;
    HBITMAP bitmap = nullptr;
    HGDIOBJ original = nullptr;
    uint32_t* pixel = nullptr;
    int w, h;
    bool ok = false;
    Canvas(int width, int height) : w(width), h(height) {
        BITMAPINFO bi{};
        auto& b = bi.bmiHeader;
        b.biSize = sizeof(b);
        b.biWidth = w;
        b.biHeight = -h;
        b.biPlanes = 1;
        b.biBitCount = 32;
        b.biCompression = BI_RGB;
        dc = CreateCompatibleDC(nullptr);
        if (!dc) return;
        void* p = nullptr;
        bitmap = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &p, nullptr, 0);
        if (!p || !bitmap) return;
        original = SelectObject(dc, bitmap);
        if (!original || original == HGDI_ERROR) return;
        pixel = static_cast<uint32_t*>(p);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT);
        ok = true;
    }
    ~Canvas() {
        if (original && original != HGDI_ERROR) SelectObject(dc, original);
        if (bitmap) DeleteObject(bitmap);
        if (dc) DeleteDC(dc);
    }
    void box(int x, int y, int dx, int dy, Color c, int radius = 0) {
        SetDCBrushColor(dc, color(c));
        if (radius == 0) {
            RECT r{x,y,x+dx,y+dy};
            if (!FillRect(dc,&r,static_cast<HBRUSH>(GetStockObject(DC_BRUSH)))) ok = false;
        } else if (!RoundRect(dc, x, y, x+dx, y+dy, radius*2, radius*2)) ok = false;
    }
    void text(int x, int y, int size, Color c, const wchar_t* str,
              const wchar_t* name = sans, int weight = 400, int clip = 8192) {
        if (y > h || y + size*2 < 0 || x >= w) return;
        auto font = CreateFontW(-size, 0, 0, 0, weight, FALSE, FALSE, FALSE, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, DEFAULT_PITCH, name);
        if (!font) { ok = false; return; }
        auto old = SelectObject(dc, font);
        SetTextColor(dc, color(c));
        RECT r{x,y,x+clip,y+size*2};
        if (!ExtTextOutW(dc,x,y,ETO_CLIPPED,&r,str,static_cast<UINT>(std::wcslen(str)),nullptr))
            ok = false;
        SelectObject(dc, old);
        DeleteObject(font);
    }
};

// Layered ridgelines use precomputed horizontal profiles. The moving version
// pans at different rates on each plane, with a changing sky and a grain layer.
void landscape(Canvas& g, int frame, bool moving) {
    int ridge[4][8192];
    for (int layer = 0; layer < 4; ++layer) for (int x = 0; x < g.w; ++x) {
        double t = (x + frame * (11 + layer*16)) * 6.283185 / g.w;
        ridge[layer][x] = int(g.h * (0.40 + layer * 0.135 + 0.105*std::sin(1.6*t+layer)
            + 0.034*std::sin(4.7*t+layer*2) + 0.009*std::cos(17*t+layer)
            + 0.004*std::sin(39*t)));
    }
    unsigned seed = 843u + frame * 37u;
    int sunX = 700 + frame * 13; // Keep the moving edge inside the 480px motion crop.
    int sunY = 172 + frame * 5;
    int radius = std::min(100,g.h / 10);
    for (int y = 0; y < g.h; ++y) {
        int v = std::min(255, 410*y/g.h);
        auto rgb = [](int r,int green,int b) { return unsigned((r << 16) | (green << 8) | b); };
        Color tones[] = { rgb(64+v*7/10+frame*2, 94+v/3, 194-v/6),
                          rgb(125+frame*5, 65+v/6, 159), rgb(88, 49+frame*4, 130),
                          rgb(46+frame*2, 36, 89), rgb(18, 22, 51) };
        int dy = y - sunY;
        for (int x = 0; x < g.w; ++x) {
            int layer = (y >= ridge[0][x]) + (y >= ridge[1][x])
                      + (y >= ridge[2][x]) + (y >= ridge[3][x]);
            int dx = x - sunX;
            Color base = layer == 0 && dx*dx + dy*dy < radius*radius ? 0xFFDE99 : tones[layer];
            seed = seed * 1664525u + 1013904223u;
            unsigned grain = (seed >> (moving ? 28 : 30));
            g.pixel[y*g.w+x] = base - grain*0x010101u;
        }
    }
}

void chart(Canvas& g, int x, int y, int w) {
    g.box(x,y,w,184,0x153C42,15);
    g.text(x+22,y+16,13,mint,L"WORKSPACE    /    DAILY CAPTURE",mono);
    g.text(x+22,y+43,35,white,L"2,864",sans,600);
    g.text(x+140,y+59,14,mint,L"frames");
    for (int i=0; i < (w-44)/11; ++i) {
        int n = 12 + (i*i*17 + i*19 + 11) % 58;
        g.box(x+22+11*i,y+159-n,7,n,i%7 ? 0x72CDB8 : 0xFFC66B,3);
    }
}

void notes(Canvas& g, int step) {
    int w = g.w-584;
    g.box(548,32,w,g.h-118,0xFCFBF7,16);
    int state = SaveDC(g.dc);
    IntersectClipRect(g.dc,548,85,g.w-36,g.h-92);
    constexpr const wchar_t* articles[] = {
        L"Keeping a desktop journal",L"Sampling moving surfaces",
        L"Writing the timeline",L"Small text and color",L"Restoring a keyframe"
    };
    for (int i = 0; i < 14; ++i) {
        int y = 98 + i*302 - step*53;
        if (y+300 < 85 || y > g.h-92) continue;
        wchar_t section[128];
        std::swprintf(section,128,L"%02d     /     RESEARCH NOTE",i+1);
        g.text(580,y,13,0x0A7668,section,mono,600);
        g.text(580,y+26,30,ink,articles[i%5],sans,600);
        g.text(580,y+77,17,0x404C60,L"Use the same reference frame for each evaluation. Check the");
        g.text(580,y+103,17,0x404C60,L"luminance of fine strokes and match the source frame by time.");
        g.text(580,y+142,15,ink,L"时间轴只记录有效变化。切换窗口后，保留切换时的画面。",cn);
        g.text(580,y+170,15,ink,L"快速拖动时优先显示预览，松开鼠标后恢复细节。",cn);
        g.box(580,y+212,std::min(510,w-64),51,0xE6EEEB,8);
        g.text(599,y+227,16,0x065A58,L"frame = history.lookup(monitor_id, timestamp)?;",mono);
        g.box(580,y+282,w-64,1,0xE0E2DF);
    }
    RestoreDC(g.dc,state);
    g.box(567,48,144,26,0xF2EDE1,9);
    g.text(584,51,14,ink,L"Research notes",sans,500);
    g.text(739,52,13,muted,L"lifeos.local   /   journals   /   gpu",mono);
    g.box(550,84,w-4,1,0xE0E2DF);
}

void editor(Canvas& g, int step) {
    int w = g.w-584;
    g.box(548,32,w,g.h-118,0x151C2C,16);
    g.text(574,48,14,mint,L"src  /  capture.rs",mono);
    g.box(548,84,w,1,0x283249);
    constexpr const wchar_t* code[] = {
        L"pub fn record(screen: &Display) -> Result<()> {",
        L"    let mut track = Track::new(screen.id());",
        L"    let mut sample = screen.capture()?;",
        L"    if sample.is_dirty() {",
        L"        let clock = Instant::now();",
        L"", L"        track.push(frame, clock)?;", L"    }",
        L"    Ok(())", L"}",L"// Keep screen updates on the same clock."
    };
    wchar_t typed[] = L"        let frame = encoder.push(sample)?;";
    typed[14+step*2] = 0;
    for (int i=0; i<(g.h-210)/26; ++i) {
        int y=98+i*26;
        int row = i%11;
        if (i==5) g.box(552,y-2,w-8,25,0x24324F);
        wchar_t num[16];
        std::swprintf(num,16,L"%3d",i+1);
        g.text(563,y+2,14,0x7F8EAB,num,mono);
        g.text(610,y,17,i==5 ? gold : row==10 ? 0x8D9DB2 : row%3==0 ? lilac : mint,
               i==5 ? typed : row==5 ? L"        let frame = encoder.push(sample)?;" : code[row],mono);
    }
}

void chat(Canvas& g, int step) {
    g.box(548,32,g.w-584,g.h-118,pearl,16);
    g.text(574,47,20,ink,L"LifeOS Lab",sans,600);
    g.text(711,53,13,muted,L"4 members");
    g.box(548,84,g.w-584,1,0xDDE2EA);
    constexpr const wchar_t* messages[] = {
        L"早上好，今天跑一轮桌面回放。",L"收到，监视器已经接好。",L"编码器初始化完成，开始采样。",
        L"先看中文小字，再看滚动画面。",L"请检查色彩、细线和渐变。",L"我来核对时间轴和采集数量。",
        L"等会儿一起复查关键帧位置。",L"第二块屏幕保持静止。",L"切换窗口时请保留原始画面。",
        L"还需要测一下列表的滚动效果。",L"正在回放高分辨率场景。",L"好的，我会整理测试结果。"
    };
    for (int i=0;i<(g.h-245)/72;++i) {
        int y=102+i*72, j=(i+step)%12;
        bool outgoing=j%3==1;
        int x=outgoing ? 665 : 573;
        g.box(x,y+1,38,38,outgoing?0x187F71:0x6954A8,18);
        g.text(x+12,y+8,16,white,outgoing?L"L":L"Q",sans,600);
        g.box(x+49,y,312,44,outgoing?0xB4F0D7:white,11);
        g.text(x+64,y+10,15,ink,messages[j],cn);
    }
    g.box(572,g.h-157,g.w-632,50,white,14);
    g.text(588,g.h-144,15,muted,L"输入消息…",cn);
}

void reference(Canvas& g, int phase, int step) {
    g.box(58,58,492,204,0xDCE6EF,10);
    g.box(64,64,480,192,white);
    // Keep the first row isolated: a known OCR phrase at a fixed pixel scale.
    g.text(80,72,26,ink,L"LifeOS Windows 2026",sans,600);
    g.text(80,117,16,0x1036AA,L"let t = frame.timestamp() + Duration::ZERO;",mono);
    g.text(80,144,15,0xB12058,L"硬件加速  ·  屏幕回放     细节与色彩  01 / 60",cn,500);
    g.text(80,172,12,ink,L"0O1Il   .,:;!?   [x,y]   <RGBA>   4:2:0   @60 Hz",mono);
    wchar_t line[] = L"let sample = capture.next_frame()?;";
    if (phase==1) line[12+step*2] = 0;
    g.text(80,197,14,0x00776A,line,mono);
    for (int i=0; i<222; i++) {
        Color bars[] = {0x172136,0xF13655,0x164CE6,0x168761};
        g.box(81+2*i,229,1,13,bars[i/56]);
    }
}

void desktop(Canvas& g, int phase, int step) {
    const int app = phase==4 ? (step+1)%4 : phase;
    if (app==5) {
        landscape(g,step,true);
        g.box(580,g.h-80,g.w-620,5,0x534D70,2);
        g.box(580,g.h-80,(g.w-620)*(step+1)/12,5,0xFFBA75,2);
        g.text(72,g.h-112,35,white,L"Violet Hour",sans,600);
        g.text(74,g.h-64,15,mint,L"LAB   /   SYNTHETIC MOTION",mono);
    } else {
        for (int y=0;y<g.h;++y) {
            unsigned n=unsigned(28*y/g.h);
            std::fill_n(g.pixel+y*g.w,g.w,0x25365B+n*0x010101);
        }
        if (app==0) {
            landscape(g,0,false);
            chart(g,565,88,466);
        }
        else if (app==1) editor(g,step);
        else if (app==2) notes(g,step);
        else chat(g,step);
        g.text(66,301,14,mint,L"LIFEOS    /    DESKTOP LAB",mono,600);
        g.text(64,333,42,white,app==1?L"Workspace":app==2?L"Reading":app==3?L"Messages":L"Overview",sans,600);
        g.text(68,409,16,white,L"Local recording    •    GPU diagnostics");
        g.box(66,g.h-114,g.w-132,52,0x131D32,17);
        g.text(92,g.h-99,15,white,L"LifeOS      /      Editor      /      Notes      /      Team      /      Studio",sans,500);
        g.text(g.w-190,g.h-98,15,mint,L"14:06   MON",mono);
    }
    reference(g,phase,step);
}
} // namespace

extern "C" int render(unsigned char* bgra, int w, int h, int phase, int step) {
    if (!bgra || w<1280 || h<720 || w>8192 || h>8192 || phase<0 || phase>5 || step<0 || step>11) return 0;
    Canvas g(w,h);
    if (!g.ok) return 0;
    desktop(g,phase,step);
    if (!GdiFlush() || !g.ok) return 0;
    // GDI is allowed to leave the unused high byte unset on a 32-bit DIB.
    for (int i=0;i<w*h;++i) g.pixel[i] |= 0xff000000u;
    std::memcpy(bgra,g.pixel,size_t(w)*h*4);
    return 1;
}
