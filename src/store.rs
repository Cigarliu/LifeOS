//! One current-user DPAPI-protected file per moment. Only metadata stays in RAM.
//! The filename exposes the capture time and the OS exposes each file's size.
//! DPAPI does not isolate this app from other processes run by the same user.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use jpeg_decoder::{Decoder, PixelFormat};
use jpeg_encoder::{ColorType, Encoder};

const HEADER: &[u8; 4] = b"LOS1";
const META: &[u8; 4] = b"MTA1";
const IMAGE: &[u8; 4] = b"IMG1";
const MAX_META: usize = 512 * 1024;
const MAX_PIXELS: usize = 36_000_000;
const MAX_IMAGE: u64 = 128 * 1024 * 1024;
const DAY_MS: u64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub text: String,
    pub star: bool,
    pub w: u32,
    pub h: u32,
}

struct IndexItem {
    entry: Entry,
    size: u64,
}

pub struct Store {
    dir: PathBuf,
    items: BTreeMap<u64, IndexItem>,
    bytes: u64,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn pixels(w: u32, h: u32) -> Result<usize, String> {
    let n = u64::from(w) * u64::from(h);
    if n == 0 || n > MAX_PIXELS as u64 || w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err("画面尺寸超出限制".into());
    }
    Ok(n as usize)
}

#[cfg(windows)]
fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(err)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads the input during this synchronous call and allocates
    // an independent LocalAlloc buffer on success. Copy before releasing it.
    unsafe {
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        if protect {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, flags, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, flags, &mut out)
        }
        .map_err(err)?;
        if out.pbData.is_null() {
            return Err("DPAPI 返回空数据".into());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(bytes)
    }
}

// Never substitute cleartext on unsupported platforms.
#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Err("加密历史仅支持 Windows".into())
}

fn encode_meta(e: &Entry) -> Result<Vec<u8>, String> {
    pixels(e.w, e.h)?;
    let mut buf = Vec::from(META.as_slice());
    buf.extend(e.id.to_le_bytes());
    buf.extend(e.w.to_le_bytes());
    buf.extend(e.h.to_le_bytes());
    buf.push(e.star as u8);
    for field in [&e.app, &e.title, &e.text] {
        if field.len() > MAX_META || buf.len() + 4 + field.len() > MAX_META {
            return Err("文字过长".into());
        }
        buf.extend((field.len() as u32).to_le_bytes());
        buf.extend(field.as_bytes());
    }
    Ok(buf)
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes).map_err(err)?;
    Ok(bytes)
}

fn decode_meta(mut data: &[u8], expected_id: u64) -> Result<Entry, String> {
    if data.len() > MAX_META || &take::<4>(&mut data)? != META {
        return Err("历史格式无效".into());
    }
    let id = u64::from_le_bytes(take(&mut data)?);
    if id != expected_id {
        return Err("时间戳不匹配".into());
    }
    let w = u32::from_le_bytes(take(&mut data)?);
    let h = u32::from_le_bytes(take(&mut data)?);
    pixels(w, h)?;
    let star = match take::<1>(&mut data)?[0] {
        0 => false,
        1 => true,
        _ => return Err("收藏标记无效".into()),
    };
    let mut field = || -> Result<String, String> {
        let len = u32::from_le_bytes(take(&mut data)?) as usize;
        let (bytes, rest) = data.split_at_checked(len).ok_or("文字长度无效")?;
        data = rest;
        Ok(std::str::from_utf8(bytes).map_err(err)?.to_owned())
    };
    let entry = Entry {
        id,
        app: field()?,
        title: field()?,
        text: field()?,
        star,
        w,
        h,
    };
    if !data.is_empty() {
        return Err("历史数据异常".into());
    }
    Ok(entry)
}

fn encode_image(e: &Entry, bgra: &[u8]) -> Result<Vec<u8>, String> {
    if bgra.len() != pixels(e.w, e.h)? * 4 {
        return Err("BGRA 数据长度不符".into());
    }
    let mut image = Vec::from(IMAGE.as_slice());
    image.extend(e.id.to_le_bytes());
    // No full-frame RGB staging buffer. Keep coloured text sharp at 4:4:4.
    let mut encoder = Encoder::new(&mut image, 88);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    encoder
        .encode(bgra, e.w as u16, e.h as u16, ColorType::Bgra)
        .map_err(err)?;
    Ok(image)
}

#[cfg(test)]
fn decode_image(e: &Entry, data: &[u8]) -> Result<Vec<u8>, String> {
    Ok(decode(e, data, false)?.2)
}
fn decode(e: &Entry, mut data: &[u8], preview: bool) -> Result<(u32, u32, Vec<u8>), String> {
    if &take::<4>(&mut data)? != IMAGE || u64::from_le_bytes(take(&mut data)?) != e.id {
        return Err("画面记录不匹配".into());
    }
    let count = pixels(e.w, e.h)?;
    let mut decoder = Decoder::new(data);
    decoder.set_max_decoding_buffer_size(count * 4);
    decoder.read_info().map_err(err)?;
    let info = decoder.info().ok_or("图片不可读")?;
    if info.width as u32 != e.w
        || info.height as u32 != e.h
        || info.pixel_format != PixelFormat::RGB24
    {
        return Err("图片尺寸或像素格式不符".into());
    }
    let (w, h) = if preview {
        decoder.scale(1, 1).map_err(err)?
    } else {
        (info.width, info.height)
    };
    let count = w as usize * h as usize;
    let mut rgb = decoder.decode().map_err(err)?;
    if rgb.len() != count * 3 {
        return Err("图片数据缺失".into());
    }
    // Expand from the end in-place, so no second full frame is retained.
    rgb.reserve_exact(count);
    rgb.resize(count * 4, 255);
    for i in (0..count).rev() {
        let p = [rgb[3 * i + 2], rgb[3 * i + 1], rgb[3 * i], 255];
        rgb[4 * i..4 * i + 4].copy_from_slice(&p);
    }
    Ok((w as u32, h as u32, rgb))
}

// On disk: LOS1 | u32 meta length | DPAPI(metadata) | DPAPI(image).
fn read_header(file: &mut File) -> Result<usize, String> {
    let mut header = [0; 8];
    file.read_exact(&mut header).map_err(err)?;
    if &header[..4] != HEADER {
        return Err("未知文件格式".into());
    }
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if len == 0 || len > MAX_META + 4096 {
        return Err("历史数据长度异常".into());
    }
    Ok(len)
}

fn read_index(path: &Path, id: u64, size: u64) -> Result<Entry, String> {
    let mut file = File::open(path).map_err(err)?;
    let len = read_header(&mut file)?;
    let image_len = size.saturating_sub(8 + len as u64);
    if image_len == 0 || image_len > MAX_IMAGE {
        return Err("加密画面长度异常".into());
    }
    let mut blob = vec![0; len];
    file.read_exact(&mut blob).map_err(err)?;
    decode_meta(&dpapi(&blob, false)?, id)
}

fn image_reader(path: &Path) -> Result<File, String> {
    let mut file = File::open(path).map_err(err)?;
    let len = read_header(&mut file)?;
    file.seek(SeekFrom::Current(len as i64)).map_err(err)?;
    Ok(file)
}

fn commit(path: &Path, entry: &Entry, mut image: impl Read) -> Result<u64, String> {
    let meta = dpapi(&encode_meta(entry)?, true)?;
    let tmp = path.with_extension("los.part");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(err)?;
    let result = (|| -> Result<u64, String> {
        file.write_all(HEADER).map_err(err)?;
        file.write_all(&(meta.len() as u32).to_le_bytes())
            .map_err(err)?;
        file.write_all(&meta).map_err(err)?;
        let written = io::copy(&mut (&mut image).take(MAX_IMAGE + 1), &mut file).map_err(err)?;
        if written == 0 || written > MAX_IMAGE {
            return Err("加密画面长度异常".into());
        }
        file.sync_all().map_err(err)?;
        drop(file);
        drop(image);
        fs::rename(&tmp, path).map_err(err)?;
        Ok(8 + meta.len() as u64 + written)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

impl Store {
    /// One writer per directory. An unreadable record never becomes an
    /// automatic deletion candidate, but counts against the disk quota.
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        let dir = dir.join("frames");
        fs::create_dir_all(&dir).map_err(err)?;
        let mut items = BTreeMap::new();
        let mut bytes = 0u64;
        for row in fs::read_dir(&dir).map_err(err)? {
            let row = row.map_err(err)?;
            if !row.file_type().map_err(err)?.is_file() {
                continue;
            }
            let name = row.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if let Some(tmp) = name.strip_suffix(".los.part") {
                if tmp.parse::<u64>().is_ok() {
                    fs::remove_file(row.path()).map_err(err)?;
                }
                continue;
            }
            let Some(id) = name
                .strip_suffix(".los")
                .and_then(|s| s.parse::<u64>().ok())
            else {
                continue;
            };
            if name != format!("{id}.los") {
                continue;
            }
            let size = row.metadata().map_err(err)?.len();
            bytes = bytes.saturating_add(size);
            if let Ok(entry) = read_index(&row.path(), id, size) {
                items.insert(id, IndexItem { entry, size });
            }
        }
        Ok(Self { dir, items, bytes })
    }

    fn path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.los"))
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn list(&self) -> Vec<Entry> {
        self.items.values().map(|x| x.entry.clone()).collect()
    }

    pub fn save(&mut self, entry: Entry, bgra: &[u8]) -> Result<(), String> {
        let path = self.path(entry.id);
        if self.items.contains_key(&entry.id) || path.try_exists().map_err(err)? {
            return Err("该时刻已保存".into());
        }
        let image = dpapi(&encode_image(&entry, bgra)?, true)?;
        let size = commit(&path, &entry, image.as_slice())?;
        self.bytes += size;
        self.items.insert(entry.id, IndexItem { entry, size });
        Ok(())
    }

    pub fn load(&self, id: u64) -> Result<(u32, u32, Vec<u8>), String> {
        self.image(id, false)
    }
    pub fn image(&self, id: u64, preview: bool) -> Result<(u32, u32, Vec<u8>), String> {
        let e = &self.items.get(&id).ok_or("未找到记录")?.entry;
        let mut image = Vec::new();
        image_reader(&self.path(id))?
            .take(MAX_IMAGE + 1)
            .read_to_end(&mut image)
            .map_err(err)?;
        if image.is_empty() || image.len() as u64 > MAX_IMAGE {
            return Err("画面文件异常".into());
        }
        decode(e, &dpapi(&image, false)?, preview)
    }

    pub fn delete(&mut self, id: u64) -> Result<(), String> {
        let path = self.path(id);
        let size = fs::metadata(&path).map_err(err)?.len();
        fs::remove_file(path).map_err(err)?;
        self.items.remove(&id);
        self.bytes = self.bytes.saturating_sub(size);
        Ok(())
    }

    pub fn star(&mut self, id: u64) -> Result<(), String> {
        let path = self.path(id);
        let item = self.items.get_mut(&id).ok_or("未找到记录")?;
        let mut entry = item.entry.clone();
        entry.star = !entry.star;
        let size = commit(&path, &entry, image_reader(&path)?)?;
        self.bytes = self.bytes.saturating_sub(item.size) + size;
        *item = IndexItem { entry, size };
        Ok(())
    }

    pub fn prune(&mut self, days: u32, mb: u64) -> Result<(), String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(err)?
            .as_millis() as u64;
        let cutoff = now.saturating_sub(u64::from(days) * DAY_MS);
        let limit = mb.saturating_mul(1024 * 1024);
        for id in self.victims(cutoff, limit) {
            self.delete(id)?;
        }
        if self.bytes > limit {
            return Err("收藏或不可读记录已超过容量限制".into());
        }
        Ok(())
    }

    fn victims(&self, cutoff: u64, limit: u64) -> Vec<u64> {
        let mut victims = Vec::new();
        let mut remaining = self.bytes;
        for (&id, item) in &self.items {
            if remaining <= limit && id >= cutoff {
                break;
            }
            if !item.entry.star {
                victims.push(id);
                remaining = remaining.saturating_sub(item.size);
            }
        }
        victims
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: u64) -> Entry {
        Entry {
            id,
            app: "测试.exe".to_owned(),
            title: "<title>\0β".to_owned(),
            text: "secret-keyword-未上传\nOne\tTwo".to_owned(),
            star: false,
            w: 17,
            h: 13,
        }
    }

    #[test]
    fn metadata_roundtrip_and_malformed_input() {
        let entry = sample(20);
        let mut raw = encode_meta(&entry).unwrap();
        assert_eq!(decode_meta(&raw, 20).unwrap(), entry);
        assert!(decode_meta(&raw, 21).is_err());
        for n in 0..raw.len() {
            assert!(decode_meta(&raw[..n], 20).is_err());
        }
        raw[21..25].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_meta(&raw, 20).is_err());
        assert!(pixels(u32::MAX, u32::MAX).is_err());
        assert!(pixels(0, 1).is_err());
    }

    #[test]
    fn odd_size_jpeg_roundtrip_preserves_bgra_and_id() {
        let entry = sample(41);
        let pixels = [19, 88, 202, 255].repeat(17 * 13);
        let bytes = encode_image(&entry, &pixels).unwrap();
        let decoded = decode_image(&entry, &bytes).unwrap();
        assert_eq!(decoded.len(), pixels.len());
        assert!(pixels
            .iter()
            .zip(&decoded)
            .all(|(x, y)| x.abs_diff(*y) <= 4));
        assert!(decode_image(&sample(45), &bytes).is_err());
        assert!(encode_image(&entry, &pixels[..4]).is_err());
        assert!(decode_image(&entry, &bytes[..20]).is_err());
    }

    #[test]
    fn quota_skips_stars_and_expires_oldest_first() {
        let mut store = Store {
            dir: PathBuf::new(),
            items: BTreeMap::new(),
            bytes: 3 * 1024 * 1024,
        };
        for i in 1..=3 {
            let mut entry = sample(i);
            entry.star = i == 1;
            store.items.insert(
                i,
                IndexItem {
                    entry,
                    size: 1024 * 1024,
                },
            );
        }
        assert_eq!(store.victims(0, 2 * 1024 * 1024), vec![2]);
        assert_eq!(store.victims(3, u64::MAX), vec![2]);
        assert_eq!(store.victims(0, 0), vec![2, 3]);
        assert_eq!(store.victims(0, u64::MAX), Vec::<u64>::new());
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_reopen_prune_delete_and_recover() {
        let root = std::env::temp_dir().join(format!(
            "lifeos-store-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut store = Store::open(root.clone()).unwrap();
        let pixels = [10, 20, 30, 255].repeat(17 * 13);
        for id in [31, 10, 27] {
            store.save(sample(id), &pixels).unwrap();
        }
        assert!(store.save(sample(10), &pixels).is_err());
        assert_eq!(store.list(), vec![sample(10), sample(27), sample(31)]);
        let path = store.path(10);
        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(14).any(|w| w == b"secret-keyword"));
        store.star(10).unwrap();
        let size = store.bytes();
        drop(store);
        fs::write(path.with_extension("los.part"), b"interrupted write").unwrap();
        let mut store = Store::open(root.clone()).unwrap();
        assert!(store.list()[0].star);
        assert!(!path.with_extension("los.part").exists());
        assert_eq!(store.bytes(), size);
        assert_eq!(store.load(10).unwrap().2.len(), pixels.len());
        store.prune(1, 16).unwrap();
        assert_eq!(store.list().len(), 1);
        assert!(store.prune(1, 0).is_err());
        assert_eq!(store.bytes(), path.metadata().unwrap().len());
        store.star(10).unwrap();
        store.prune(0, 0).unwrap();
        assert_eq!(store.bytes(), 0);
        assert!(store.load(10).is_err());
        assert!(!path.exists());
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}
