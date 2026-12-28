//! Native Windows CI exercises the production MF decoder independently of the
//! hardware encoder availability. The fixture below is generated in memory.
use crate::native::{Decoder, Platform};

const W: usize = 128;
const H: usize = 96;

fn pcm(data: &mut Vec<u8>, y: u8) {
    data.extend([y; 16 * 16]); // one I_PCM luma macroblock
    data.extend([128; 2 * 8 * 8]); // Cb/Cr
}

fn idr(y: u8) -> Vec<u8> {
    // No emulation-prevention bytes are needed in this PCM payload.
    assert!(y >= 16);
    // AVC Constrained Baseline L3.1, POC type 2, one reference, 8x6 macroblocks.
    let mut data = vec![
        0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xda, 0x08, 0x36, 0x40, // SPS
        0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, // PPS, CAVLC
        0, 0, 0, 1, 0x65, 0xb8, 0x4a, // IDR slice, deblocking disabled
    ];
    for _ in 0..48 {
        data.extend([0x0d, 0x00]); // ue(25) then pcm_alignment_zero_bit
        pcm(&mut data, y);
    }
    data.push(0x80); // rbsp_trailing_bits
    data
}

fn patch(y: u8) -> Vec<u8> {
    // P picture. One replacement I_PCM block, then 47 skipped blocks that
    // require the previous frame. This catches stale or reordered output.
    let mut data = vec![0, 0, 0, 1, 0x41, 0xe2, 0x2a, 0x1f];
    pcm(&mut data, y);
    data.extend([0x06, 0x10]);
    data
}

#[link(name = "shlwapi")]
extern "system" {
    fn IsOS(kind: u32) -> i32;
}

#[test]
fn windows_mf_avc_seek_drains_and_resets() {
    const OS_ANYSERVER: u32 = 29;
    let server = unsafe { IsOS(OS_ANYSERVER) } != 0;
    let platform = Platform::new(true);
    let mut dec = match Decoder::new(&platform, W, H, false) {
        Ok(d) => d,
        Err(e)
            if server
                && (e.contains("0xC00D5212")
                    || e.contains("0x80040154")
                    || e == "Media Foundation startup failed") =>
        {
            eprintln!("::warning::SKIP Windows Server AVC decoder unavailable: {e}");
            return;
        }
        Err(e) => panic!("Windows AVC decoder initialization failed: {e}"),
    };
    let mut nv12 = vec![0u8; W * H * 3 / 2];
    dec.submit(&idr(36), None).unwrap();
    dec.submit(&patch(195), Some(&mut nv12)).unwrap();
    for y in 0..H {
        for x in 0..W {
            let expected = if x < 16 && y < 16 { 195 } else { 36 };
            assert_eq!(nv12[y * W + x], expected, "luma at {x},{y}");
        }
    }
    assert!(nv12[W * H..].iter().all(|&v| v == 128));
    dec.submit(&idr(82), Some(&mut nv12)).unwrap();
    assert!(nv12[..W * H].iter().all(|&v| v == 82));
    println!(
        "Windows AVC reference-frame and restart checks passed via {}",
        dec.info
    );
}
