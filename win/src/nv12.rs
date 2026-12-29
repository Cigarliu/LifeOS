//! Packed, even NV12 to BGRA. Use signed 32-bit BT.601 coefficients and a
//! single rounding step, matching the scalar software resampler.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn channel(even: __m128i, odd: __m128i, adj: __m128i) -> __m128i {
    _mm_packs_epi32(
        _mm_srai_epi32::<8>(_mm_add_epi32(even, adj)),
        _mm_srai_epi32::<8>(_mm_add_epi32(odd, adj)),
    )
}

// One UV pair is shared by four pixels. Compute the four chroma corrections
// once per two rows. SSE2 is part of the x64 baseline.
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn eight(y: *const u8, uv: *const u8, out: *mut u8, width: usize) {
    let zero = _mm_setzero_si128();
    let bias = _mm_set1_epi32(128 - 16 * 298);
    let alpha = _mm_set1_epi16(255);
    let c = _mm_loadl_epi64(uv.cast());
    let c = _mm_sub_epi16(_mm_unpacklo_epi8(c, zero), _mm_set1_epi16(128));
    let blue = _mm_madd_epi16(c, _mm_set1_epi32(516));
    let green = _mm_madd_epi16(
        c,
        _mm_setr_epi16(-100, -208, -100, -208, -100, -208, -100, -208),
    );
    let red = _mm_madd_epi16(c, _mm_set1_epi32(409 << 16));
    for i in [0, width] {
        let l = _mm_unpacklo_epi8(_mm_loadl_epi64(y.add(i).cast()), zero);
        let even = _mm_add_epi32(_mm_madd_epi16(l, _mm_set1_epi32(298)), bias);
        let odd = _mm_add_epi32(_mm_madd_epi16(l, _mm_set1_epi32(298 << 16)), bias);
        let bg = _mm_packus_epi16(channel(even, odd, blue), channel(even, odd, green));
        let ra = _mm_packus_epi16(channel(even, odd, red), alpha);
        let br = _mm_unpacklo_epi8(bg, ra);
        let ga = _mm_unpackhi_epi8(bg, ra);
        let e = _mm_unpacklo_epi8(br, ga);
        let o = _mm_unpackhi_epi8(br, ga);
        let d = out.add(i * 4).cast::<__m128i>();
        _mm_storeu_si128(d, _mm_unpacklo_epi32(e, o));
        _mm_storeu_si128(d.add(1), _mm_unpackhi_epi32(e, o));
    }
}

#[no_mangle]
pub unsafe extern "C" fn pb_bgra(src: *const u8, dst: *mut u8, width: i32, height: i32) {
    if src.is_null() || dst.is_null() || width <= 0 || height <= 0 || (width | height) & 1 != 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    for row in (0..h).step_by(2) {
        let uv = src.add(w * h + row / 2 * w);
        let y = src.add(row * w);
        let out = dst.add(row * w * 4);
        #[cfg(target_arch = "x86_64")]
        let tail = {
            let end = w / 8 * 8;
            for x in (0..end).step_by(8) {
                eight(y.add(x), uv.add(x), out.add(x * 4), w);
            }
            end
        };
        #[cfg(not(target_arch = "x86_64"))]
        let tail = 0;
        for x in tail..w {
            let u = *uv.add(x & !1) as i32 - 128;
            let v = *uv.add(x | 1) as i32 - 128;
            for i in [x, x + w] {
                let c = 298 * (*y.add(i) as i32 - 16) + 128;
                let sat = |n: i32| (n >> 8).clamp(0, 255) as u8;
                out.add(i * 4).cast::<[u8; 4]>().write([
                    sat(c + 516 * u),
                    sat(c - 100 * u - 208 * v),
                    sat(c + 409 * v),
                    255,
                ]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simd_and_tail_match_scalar_for_unaligned_rows() {
        for w in (2..=130).step_by(2) {
            let h = 6;
            let src: Vec<u8> = (0..w * h * 3 / 2 + 1)
                .map(|i| ((i * 113) ^ (i * 5 + 31)) as u8)
                .collect();
            let mut dst = vec![0x77; w * h * 4 + 2];
            unsafe {
                pb_bgra(src.as_ptr().add(1), dst.as_mut_ptr().add(1), w as _, h as _);
            }
            assert_eq!(dst[0], 0x77);
            assert_eq!(dst[w * h * 4 + 1], 0x77);
            for i in 0..w * h {
                let pos = 1 + w * h + i / w / 2 * w + ((i % w) & !1);
                let y = (src[i + 1] as i32 - 16) * 298;
                let u = src[pos] as i32 - 128;
                let v = src[pos + 1] as i32 - 128;
                let sat = |n: i32| ((n + 128) >> 8).clamp(0, 255) as u8;
                assert_eq!(
                    &dst[1 + 4 * i..5 + 4 * i],
                    [
                        sat(y + u * 516),
                        sat(y - u * 100 - v * 208),
                        sat(y + v * 409),
                        255
                    ]
                );
            }
        }
    }
}
