use super::*;
use windows::Win32::System::{DataExchange::*, Memory::*, Ole::CF_DIB};

pub(super) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}
fn crop_box(w: u32, h: u32, b: [i64; 4]) -> Option<D3D11_BOX> {
    if w == 0 || h == 0 || w > 16384 || h > 16384 || b.iter().any(|v| !(0..=10000).contains(v)) {
        return None;
    }
    // Round inward. Never include hidden pixels from outside the selected area.
    let [x, y, u, v] = b.map(|n| n as u32);
    let area = D3D11_BOX {
        left: (w * x).div_ceil(10000),
        top: (h * y).div_ceil(10000),
        right: w * u / 10000,
        bottom: h * v / 10000,
        front: 0,
        back: 1,
    };
    (area.right > area.left && area.bottom > area.top).then_some(area)
}
impl Ui {
    pub(super) fn exportPixels(&self, f: Focus) -> WinResult<Pixels> {
        if !self.exportReady(f) {
            return Err(E_INVALIDARG.into());
        }
        let tex = self.presenter.displays[f.lane as usize]
            .front
            .as_deref()
            .ok_or(E_FAIL)?;
        self.readExport(tex, f.bounds)
    }
    pub(super) fn readExport(&self, tex: &ID3D11Texture2D, bounds: [i64; 4]) -> WinResult<Pixels> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                || desc.SampleDesc.Count != 1
                || desc.ArraySize != 1
            {
                return Err(E_INVALIDARG.into());
            }
            let area = crop_box(desc.Width, desc.Height, bounds).ok_or(E_INVALIDARG)?;
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            if width * height > 40_000_000 {
                return Err(E_OUTOFMEMORY.into());
            }
            let stride = width as usize * 4;
            let mut data = vec![0; stride * height as usize];
            let ctx = self.surface.ctx.as_ref().ok_or(E_FAIL)?;
            let stage = self.surface.texture(width, height, true)?;
            ctx.CopySubresourceRegion(&stage, 0, 0, 0, 0, tex, 0, Some(&area));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            if mapped.pData.is_null() || (mapped.RowPitch as usize) < stride {
                ctx.Unmap(&stage, 0);
                return Err(E_FAIL.into());
            }
            for (i, row) in data.chunks_exact_mut(stride).enumerate() {
                let src = mapped.pData.cast::<u8>().add(i * mapped.RowPitch as usize);
                std::ptr::copy_nonoverlapping(src, row.as_mut_ptr(), stride);
            }
            ctx.Unmap(&stage, 0);
            for alpha in data.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
            Ok(Pixels {
                width,
                height,
                data,
            })
        }
    }
}
impl Pixels {
    fn dib_header(&self) -> [u8; 40] {
        let mut h = [0u8; 40];
        h[..4].copy_from_slice(&40u32.to_le_bytes());
        h[4..8].copy_from_slice(&self.width.to_le_bytes());
        h[8..12].copy_from_slice(&(-(self.height as i32)).to_le_bytes());
        h[12..14].copy_from_slice(&1u16.to_le_bytes());
        h[14..16].copy_from_slice(&32u16.to_le_bytes());
        h[20..24].copy_from_slice(&(self.data.len() as u32).to_le_bytes());
        h
    }
    pub(super) fn copy(&self, owner: HWND) -> bool {
        if owner.is_invalid() {
            return false;
        }
        // Allocate both blocks before touching the clipboard. Transfer
        // ownership only on successful SetClipboardData.
        struct Block(Option<HGLOBAL>);
        impl Drop for Block {
            fn drop(&mut self) {
                if let Some(h) = self.0.take() {
                    unsafe {
                        let _ = GlobalFree(Some(h));
                    }
                }
            }
        }
        impl Block {
            unsafe fn from(header: &[u8], bytes: &[u8]) -> WinResult<Self> {
                let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, header.len() + bytes.len())?;
                let block = Self(Some(h));
                let p = GlobalLock(h).cast::<u8>();
                if p.is_null() {
                    return Err(E_FAIL.into());
                }
                std::ptr::copy_nonoverlapping(header.as_ptr(), p, header.len());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.add(header.len()), bytes.len());
                let _ = GlobalUnlock(h);
                Ok(block)
            }
            unsafe fn publish(mut self, format: u32) -> bool {
                if SetClipboardData(format, Some(HANDLE(self.0.unwrap().0))).is_err() {
                    return false;
                }
                self.0 = None;
                true
            }
        }
        unsafe {
            let exclude =
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            let Ok(marker) = Block::from(&1u32.to_le_bytes(), &[]) else {
                return false;
            };
            let Ok(image) = Block::from(&self.dib_header(), &self.data) else {
                return false;
            };
            if exclude == 0 || OpenClipboard(Some(owner)).is_err() {
                return false;
            }
            let result = EmptyClipboard().is_ok()
                && marker.publish(exclude)
                && image.publish(CF_DIB.0 as u32);
            let _ = CloseClipboard();
            result
        }
    }
}
#[test]
fn crop_bounds_are_inside_selection_and_dib_is_top_down() {
    let r = crop_box(1920, 1080, [10, 10, 9990, 9990]).unwrap();
    assert_eq!((r.left, r.top, r.right, r.bottom), (2, 2, 1918, 1078));
    assert!(crop_box(1920, 1080, [10, 10, 11, 11]).is_none());
    assert!(crop_box(1920, 1080, [-1, 0, 10000, 10000]).is_none());
    let h = Pixels {
        width: 1,
        height: 2,
        data: vec![0; 8],
    }
    .dib_header();
    assert_eq!(&h[8..12], &(-2i32).to_le_bytes());
    assert_eq!(&h[12..16], &[1, 0, 32, 0]);
}
