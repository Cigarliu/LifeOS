//! Version-resource labels are optional hints. The process path stays in
//! memory and is never returned to the archive, even as a fallback.
use windows::{
    core::PCWSTR,
    Win32::{
        Globalization::GetUserDefaultUILanguage, Storage::FileSystem::*,
        System::WindowsProgramming::DRIVE_FIXED,
    },
};

const MAX_TITLE: usize = 120;

fn executable_path(raw: &[u16]) -> Option<Vec<u16>> {
    let path = raw.split(|&u| u == 0).next()?;
    if !(7..1024).contains(&path.len())
        || !u8::try_from(path[0]).ok()?.is_ascii_alphabetic()
        || path[1..3] != [b':' as u16, b'\\' as u16]
    {
        return None;
    }
    let path = String::from_utf16(path).ok()?;
    if !path.to_ascii_lowercase().ends_with(".exe")
        || path[3..].contains(['/', ':'])
        || path[3..]
            .split('\\')
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(path.encode_utf16().chain([0]).collect())
}

fn local_file(path: &mut [u16]) -> bool {
    let root = [path[0], path[1], path[2], 0];
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
        return false;
    }
    // A junction on a local drive can resolve to a share. Check each prefix
    // before descending into it. Skip offline files and cloud placeholders.
    for end in 3..path.len() {
        let ch = path[end];
        if ch == b'\\' as u16 || ch == 0 {
            path[end] = 0;
            let attributes = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
            path[end] = ch;
            if attributes == INVALID_FILE_ATTRIBUTES
                || attributes & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_OFFLINE.0) != 0
            {
                return false;
            }
        }
    }
    true
}

// VerQueryValueW counts translation entries in bytes and strings in UTF-16
// code units. Check both bounds and alignment against the owning allocation.
fn query<'a>(resource: &'a mut [u32], key: &str, binary: bool) -> Option<&'a [u16]> {
    let key: Vec<_> = key.encode_utf16().chain([0]).collect();
    let mut p = std::ptr::null_mut();
    let mut len = 0;
    let base = resource.as_mut_ptr().cast();
    if !unsafe { VerQueryValueW(base, PCWSTR(key.as_ptr()), &mut p, &mut len) }.as_bool() {
        return None;
    }
    let offset = (p as usize).checked_sub(base as usize)?;
    let bytes = (len as usize).checked_mul(if binary { 1 } else { 2 })?;
    if (offset | bytes) % 2 != 0 || offset.checked_add(bytes)? > size_of_val(resource) {
        return None;
    }
    // SAFETY: the query result lies in this aligned, initialized resource.
    Some(unsafe { std::slice::from_raw_parts(p.cast(), bytes / 2) })
}

fn clean(value: &[u16]) -> Option<String> {
    let value = value.strip_suffix(&[0]).unwrap_or(value);
    if value.len() > 512 {
        return None;
    }
    let text = String::from_utf16(value).ok()?;
    let text = text.trim();
    if text.is_empty()
        || text.contains(['/', '\\', ':', '@'])
        || text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(text.chars().take(MAX_TITLE).collect())
}

fn combined(product: Option<String>, description: Option<String>) -> Option<String> {
    match (product, description) {
        (Some(p), Some(d)) if p.to_lowercase() != d.to_lowercase() => {
            let room = MAX_TITLE.saturating_sub(p.chars().count() + 3);
            if room == 0 {
                return Some(p);
            }
            Some(format!(
                "{p} · {}",
                d.chars().take(room).collect::<String>()
            ))
        }
        (p, d) => p.or(d),
    }
}

pub(super) fn local_path(file: &[u16]) -> Option<Vec<u16>> {
    let mut path = executable_path(file)?;
    local_file(&mut path).then_some(path)
}

// A VERSIONINFO translation is a LANGID/code-page pair. Rank the entire
// table before limiting expensive string lookups, preserving resource order
// among ties. The low ten bits of a LANGID identify its primary language.
fn preferred_pages(translations: &[u16], ui: u16) -> Vec<[u16; 2]> {
    let priority = |lang: u16| {
        if lang == ui {
            0
        } else if lang & 0x03ff == ui & 0x03ff {
            1
        } else if lang == 0 {
            2
        } else {
            3
        }
    };
    let mut pages = Vec::with_capacity(8);
    for rank in 0..=3 {
        for page in translations.as_chunks::<2>().0 {
            if priority(page[0]) == rank && !pages.contains(page) {
                pages.push(*page);
                if pages.len() == 8 {
                    return pages;
                }
            }
        }
    }
    pages
}

/// Called only when the archive needs a new application label.
pub fn local_app_title(file: &[u16]) -> Option<String> {
    let path = local_path(file)?;
    let path_ptr = PCWSTR(path.as_ptr());
    let len = unsafe { GetFileVersionInfoSizeW(path_ptr, None) };
    if !(1..=1024 * 1024).contains(&len) {
        return None;
    }
    let mut resource = vec![0u32; (len as usize).div_ceil(4)];
    unsafe { GetFileVersionInfoW(path_ptr, None, len, resource.as_mut_ptr().cast()) }.ok()?;
    let translations = query(&mut resource, r"\VarFileInfo\Translation", true)?;
    let pages = preferred_pages(translations, unsafe { GetUserDefaultUILanguage() });
    pages.into_iter().find_map(|[lang, cp]| {
        // Keep the two fields in one translation, even when only one exists.
        let mut field = |name: &str| {
            let key = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{name}");
            clean(query(&mut resource, &key, false)?)
        };
        combined(field("ProductName"), field("FileDescription"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferred_page_matches_ui_then_language_then_neutral_then_file_order() {
        let en_us = [0x0409, 1200];
        let zh_tw = [0x0404, 950];
        let zh_cn = [0x0804, 1200];
        let neutral = [0, 1200];
        let ja = [0x0411, 932];
        let table = [en_us, neutral, zh_tw, ja, zh_cn, en_us];
        assert_eq!(
            preferred_pages(table.as_flattened(), 0x0804),
            [zh_cn, zh_tw, neutral, en_us, ja]
        );
        assert_eq!(
            preferred_pages(table.as_flattened(), 0x0809),
            [en_us, neutral, zh_tw, ja, zh_cn]
        );
    }
    #[test]
    fn preferred_translation_beyond_first_eight_still_gets_a_lookup() {
        let mut entries: Vec<u16> = (1..=12).flat_map(|lang| [lang, 1200]).collect();
        entries.extend([0x0411, 932, 0x0411, 1200, 0x0411]);
        let pages = preferred_pages(&entries, 0x0411);
        assert_eq!(pages.len(), 8);
        assert_eq!(&pages[..2], &[[0x0411, 932], [0x0411, 1200]]);
        assert!(preferred_pages(&[0x0411], 0x0411).is_empty());
    }
    #[test]
    fn rejects_network_device_and_relative_paths_before_io() {
        for bad in [
            r"\\server\share\a.exe",
            r"\\?\C:\app.exe",
            r"C:a.exe",
            r"C:\..\a.exe",
            r"C:\a.exe:stream.exe",
            r"C:\a.dll",
        ] {
            assert!(executable_path(&bad.encode_utf16().collect::<Vec<_>>()).is_none());
        }
        assert!(
            executable_path(&r"C:\Program Files\a.exe".encode_utf16().collect::<Vec<_>>())
                .is_some()
        );
    }
    #[test]
    fn title_is_bounded_deduplicated_and_path_free() {
        let field = |s: &str| clean(&s.encode_utf16().chain([0]).collect::<Vec<_>>());
        assert_eq!(
            combined(field(" Foo "), field("FOO")).as_deref(),
            Some("Foo")
        );
        assert_eq!(
            combined(field(" Foo "), field("例子")).as_deref(),
            Some("Foo · 例子")
        );
        assert_eq!(
            combined(field(r"C:\secret\a.exe"), field("例子")).as_deref(),
            Some("例子")
        );
        assert!(field("one\ntwo").is_none());
        assert!(field("bad\0name").is_none());
        assert_eq!(
            combined(field("Foo"), field(&"例".repeat(130)))
                .unwrap()
                .chars()
                .count(),
            MAX_TITLE
        );
    }
}
