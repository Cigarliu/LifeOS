use super::*;
use std::{
    ffi::OsString,
    fs::File,
    io::Write,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
};
use windows::Win32::{
    Graphics::Imaging::*,
    Storage::FileSystem::{
        GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        SYNCHRONIZE, VOLUME_NAME_GUID,
    },
    System::Com::{StructuredStorage::CreateStreamOnHGlobal, *},
    UI::Shell::{Common::COMDLG_FILTERSPEC, *},
};
thread_local! {static PICKER:RefCell<Option<IFileSaveDialog>>=const { RefCell::new(None) };}
pub(in crate::ui) fn cancelPicker() {
    if let Some(p) = PICKER.with_borrow(Clone::clone) {
        unsafe {
            let _ = p.Close(ERROR_CANCELLED.to_hresult());
        }
    }
}
pub(in crate::ui) fn choosePath(owner: HWND, job: Job) -> WinResult<Option<PathBuf>> {
    let (label, pattern, extension, title, name) = match job {
        Job::Png(f) => (
            w!("PNG 图像"),
            w!("*.png"),
            w!("png"),
            w!("保存未加密的原图 · 请使用新文件名"),
            format!(
                "LifeOS-{}-{}-{}.png",
                dateLabel(f.at),
                clockLabel(f.at, true).replace(':', "-"),
                screen(f.lane)
            ),
        ),
        Job::Markdown(..) => (
            w!("Markdown 文档"),
            w!("*.md"),
            w!("md"),
            w!("导出本轮提问、回答和引用时间 · 未加密，请使用新文件名"),
            "LifeOS-工作回顾.md".into(),
        ),
        Job::Copy(_) => return Err(E_INVALIDARG.into()),
    };
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            (dialog.GetOptions()? & !FOS_OVERWRITEPROMPT)
                | FOS_FORCEFILESYSTEM
                | FOS_DONTADDTORECENT
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_NOTESTFILECREATE
                | FOS_STRICTFILETYPES
                | FOS_NODEREFERENCELINKS,
        )?;
        dialog.SetTitle(title)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: label,
            pszSpec: pattern,
        }])?;
        dialog.SetDefaultExtension(extension)?;
        dialog.SetFileName(PCWSTR(wide(&name).as_ptr()))?;
        PICKER.with_borrow_mut(|p| *p = Some(dialog.clone()));
        let result = dialog.Show(Some(owner));
        PICKER.with_borrow_mut(|p| *p = None);
        match result {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
            other => other?,
        }
        let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        if raw.is_null() {
            return Err(E_FAIL.into());
        }
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(Some(path))
    }
}
pub(super) enum Output {
    Frame(pixels::Pixels),
    Document(String),
}
const LOCAL_ONLY: &str = "请选择本机磁盘上的普通目录，不支持网络驱动器或目录链接";
fn local_drive(kind: u32) -> bool {
    use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};
    matches!(kind, DRIVE_FIXED | DRIVE_RAMDISK | DRIVE_REMOVABLE)
}
fn valid_path(path: &Path, ext: &str) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    path.is_absolute()
        && !path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
        && path.components().all(|p| p != Component::ParentDir)
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
        && local_drive(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) })
}

// Require a volume GUID, not just a drive letter. Redirected shares have
// no local mount-manager volume. Keep paths as UTF-16, including long names.
fn resolved_local(file: &File) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, VOLUME_NAME_GUID)
    } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&buf[..n]));
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return None;
    };
    let Prefix::Verbatim(volume) = prefix.kind() else {
        return None;
    };
    let volume = volume.to_str()?;
    if !volume.starts_with("Volume{")
        || !volume.ends_with('}')
        || parts.next() != Some(Component::RootDir)
    {
        return None;
    }
    let root = wide(&format!(r"\\?\{volume}\"));
    local_drive(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }).then_some(path)
}

fn directory(path: &Path) -> Option<File> {
    // Reject links before following them, including intermediate junctions.
    // Reject unknown attributes too. A successful lookup is never sufficient
    // for writing: the resulting handles are independently checked below.
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let attrs = dir.symlink_metadata().ok()?.file_attributes();
        if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
    }
    std::fs::OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()
}
fn identity(handle: &File) -> Option<(u32, u32, u32)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &mut info) }.ok()?;
    (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0).then_some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}
fn parent_matches(parent: &File, path: &Path, expected: &Path) -> bool {
    let Some(reopened) = path.parent().and_then(directory) else {
        return false;
    };
    identity(parent).is_some_and(|id| Some(id) == identity(&reopened))
        && resolved_local(&reopened).as_deref() == expected.parent()
}
pub(super) fn save(path: PathBuf, data: Output, cancel: &AtomicBool) -> Result<(), &'static str> {
    let ext = if matches!(&data, Output::Document(_)) {
        "md"
    } else {
        "png"
    };
    if !valid_path(&path, ext) {
        return Err("请选择本机目录和正确的文件扩展名");
    }
    if cancel.load(Ordering::Acquire) {
        return Err("已取消");
    }
    // Pin the destination directory across encoding. Create through its
    // resolved volume name, never via a drive mapping that may change.
    let parent = path.parent().and_then(directory).ok_or(LOCAL_ONLY)?;
    identity(&parent).ok_or(LOCAL_ONLY)?;
    let expected = resolved_local(&parent)
        .ok_or(LOCAL_ONLY)?
        .join(path.file_name().ok_or(LOCAL_ONLY)?);
    let bytes = match data {
        Output::Document(md) => md.into_bytes(),
        Output::Frame(frame) => encode(&frame).map_err(|_| "PNG 编码失败")?,
    };
    if cancel.load(Ordering::Acquire) {
        return Err("已取消");
    }
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    };
    // Encoding can take a while on a large frame. Refuse stale selections
    // before creating anything, then recheck against the resulting file.
    if !parent_matches(&parent, &path, &expected) {
        return Err(LOCAL_ONLY);
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .access_mode(GENERIC_WRITE.0 | FILE_READ_ATTRIBUTES.0 | DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .create_new(true)
        .share_mode(0)
        .open(&expected)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "同名文件已存在，请换一个文件名"
            } else {
                "无法创建文件，请换一个目录"
            }
        })?;
    // An interrupted write must not leave a partial plaintext file. Mark
    // this exact handle for deletion before writing; never unlink by name.
    let pending = |delete| {
        let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }
    };
    let verified = resolved_local(&file).as_deref() == Some(expected.as_path())
        && parent_matches(&parent, &path, &expected);
    pending(true).map_err(|_| "目录不支持受保护写入，请换一个目录")?;
    if !verified {
        return Err(LOCAL_ONLY);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("已取消");
    }
    let mut writer = &file;
    writer
        .write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| "文件未保存，请检查可用空间")?;
    if cancel.load(Ordering::Acquire) {
        return Err("已取消");
    }
    pending(false).map_err(|_| "文件未保存，请检查目录权限")?;
    Ok(())
}
fn encode(frame: &pixels::Pixels) -> WinResult<Vec<u8>> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        struct Uninit;
        impl Drop for Uninit {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        let _guard = Uninit;
        encode_in_apartment(frame)
    }
}
pub(super) fn encode_in_apartment(image: &pixels::Pixels) -> WinResult<Vec<u8>> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or(E_FAIL)?;
        frame.Initialize(None)?;
        frame.SetSize(image.width, image.height)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(E_FAIL.into());
        }
        frame.WritePixels(image.height, image.width * 4, &image.data)?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        if stat.cbSize == 0 || stat.cbSize > 180_000_000 {
            return Err(E_FAIL.into());
        }
        let mut bytes = vec![0u8; stat.cbSize as usize];
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut n = 0;
        stream
            .Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut n))
            .ok()?;
        if n as usize != bytes.len() {
            return Err(E_FAIL.into());
        }
        Ok(bytes)
    }
}

#[test]
fn output_requires_new_file_and_observes_cancellation() {
    for bad in [
        r"C:\a.md:other.md",
        r"C:\dir\..\a.md",
        r"\\?\UNC\server\items\a.md",
        r"\\?\C:\a.md",
        r"\\server\items\a.md",
        r"\\.\PhysicalDrive0\a.md",
        r"C:\file.html",
        "x.md",
    ] {
        assert!(!valid_path(Path::new(bad), "md"));
    }
    let tmp = std::env::temp_dir().join(format!(
        "LifeOS-export-{}-{}.md",
        std::process::id(),
        now_ms()
    ));
    let cancel = AtomicBool::new(true);
    assert!(save(tmp.clone(), Output::Document("cancel".into()), &cancel).is_err());
    assert!(!tmp.exists());
    cancel.store(false, Ordering::Release);
    save(tmp.clone(), Output::Document("第一次".into()), &cancel).unwrap();
    assert!(save(tmp.clone(), Output::Document("第二次".into()), &cancel).is_err());
    assert_eq!(std::fs::read_to_string(&tmp).unwrap(), "第一次");
    std::fs::remove_file(tmp).unwrap();
}

#[test]
fn export_rejects_remote_drives_and_changed_directory_identity() {
    use windows::Win32::System::WindowsProgramming::{
        DRIVE_FIXED, DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN,
    };
    assert!(local_drive(DRIVE_FIXED));
    for kind in [DRIVE_UNKNOWN, DRIVE_NO_ROOT_DIR, DRIVE_REMOTE] {
        assert!(!local_drive(kind));
    }
    let dir =
        std::env::temp_dir().join(format!("LifeOS-volume-{}-{}", std::process::id(), now_ms()));
    let other = dir.join("other");
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir(&other).unwrap();
    {
        let parent = directory(&dir).unwrap();
        let expected = resolved_local(&parent).unwrap().join("review.md");
        let selected = dir.join("review.md");
        let changed = other.join("review.md");
        assert!(parent_matches(&parent, &selected, &expected));
        assert!(!parent_matches(&parent, &changed, &expected));
        assert!(!parent_matches(
            &directory(&other).unwrap(),
            &selected,
            &expected
        ));
        assert!(!selected.exists() && !changed.exists());
        // Some Windows runners lack symlink privilege. Identity checks above
        // must run regardless. This optional fixture never accesses a share.
        let link = dir.join("alias");
        if std::os::windows::fs::symlink_dir(&other, &link).is_ok() {
            let dest = link.join("review.md");
            assert!(save(
                dest,
                Output::Document("test".into()),
                &AtomicBool::new(false)
            )
            .is_err());
            assert!(!changed.exists());
            std::fs::remove_dir(link).unwrap();
        }
    }
    std::fs::remove_dir(other).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn png_save_checks_the_output_handle_on_a_fresh_worker() {
    // Model the actual save thread, isolated from any pre-existing test STA.
    let dst = std::env::temp_dir().join(format!(
        "LifeOS-图像-{}-{}.png",
        std::process::id(),
        now_ms()
    ));
    let path = dst.clone();
    std::thread::spawn(move || {
        let frame = pixels::Pixels {
            width: 1,
            height: 1,
            data: vec![1, 2, 3, 255],
        };
        save(path, Output::Frame(frame), &AtomicBool::new(false)).unwrap()
    })
    .join()
    .unwrap();
    let content = std::fs::read(&dst).unwrap();
    std::fs::remove_file(dst).unwrap();
    assert!(content.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(&content[16..24], &[0, 0, 0, 1, 0, 0, 0, 1]);
}
