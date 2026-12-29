#pragma once
#include <emmintrin.h>

// Packed, even-sized NV12 only. Windows x64 guarantees SSE2. Use the same
// signed 32-bit coefficients and single rounding step as Rust resample().
// This conversion is only for unscaled software fallback pictures.
extern "C" void pb_bgra(const unsigned char* src, unsigned char* dst, int width, int height) {
    const auto zero=_mm_setzero_si128();
    const auto alpha=_mm_set1_epi16(255);
    const auto bias=_mm_set1_epi32(128-16*298);
    auto channel=[](__m128i even,__m128i odd,__m128i adjustment){
        return _mm_packs_epi32(_mm_srai_epi32(_mm_add_epi32(even,adjustment),8),
                               _mm_srai_epi32(_mm_add_epi32(odd,adjustment),8));
    };
    for (int row=0;row<height;row+=2) {
        const auto* uv=src+width*height+row/2*width;
        const auto* y=src+row*width;
        auto* out=dst+row*width*4;
        int x=0;
        for (;x+8<=width;x+=8) {
            // One (U,V) pair is shared by four pixels. PMADDWD computes
            // all four chroma corrections once per pair of adjacent rows.
            auto c=_mm_loadl_epi64(reinterpret_cast<const __m128i*>(uv+x));
            c=_mm_sub_epi16(_mm_unpacklo_epi8(c,zero),_mm_set1_epi16(128));
            const auto blue=_mm_madd_epi16(c,_mm_set1_epi32(516));
            const auto green=_mm_madd_epi16(c,_mm_setr_epi16(-100,-208,-100,-208,-100,-208,-100,-208));
            const auto red=_mm_madd_epi16(c,_mm_set1_epi32(409<<16));
            for (int k=0;k<2;k++) {
                const int i=x+k*width;
                auto l=_mm_loadl_epi64(reinterpret_cast<const __m128i*>(y+i));
                l=_mm_unpacklo_epi8(l,zero);
                auto even=_mm_add_epi32(_mm_madd_epi16(l,_mm_set1_epi32(298)),bias);
                auto odd=_mm_add_epi32(_mm_madd_epi16(l,_mm_set1_epi32(298<<16)),bias);
                auto bg=_mm_packus_epi16(channel(even,odd,blue),channel(even,odd,green));
                auto ra=_mm_packus_epi16(channel(even,odd,red),alpha);
                auto br=_mm_unpacklo_epi8(bg,ra), ga=_mm_unpackhi_epi8(bg,ra);
                auto e=_mm_unpacklo_epi8(br,ga), o=_mm_unpackhi_epi8(br,ga);
                auto* d=reinterpret_cast<__m128i*>(out+i*4);
                _mm_storeu_si128(d,_mm_unpacklo_epi32(e,o));
                _mm_storeu_si128(d+1,_mm_unpackhi_epi32(e,o));
            }
        }
        for (;x<width;x++) {
            int u=int(uv[x&~1])-128,v=int(uv[x|1])-128;
            for (int k=0;k<2;k++) {
                int i=x+k*width, c=298*(int(y[i])-16)+128;
                auto sat=[](int n){return static_cast<unsigned char>(n<0?0:n>65535?255:n>>8);};
                auto* d=out+4*i;
                d[0]=sat(c+516*u);d[1]=sat(c-100*u-208*v);d[2]=sat(c+409*v);d[3]=255;
            }
        }
    }
}
