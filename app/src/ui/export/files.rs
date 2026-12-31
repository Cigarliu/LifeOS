use super::*;
use std::{
    ffi::OsString,
    io::Write,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Component, Path, Prefix},
};
use windows::Win32::{
    Graphics::Imaging::*,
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
fn valid_path(path: &Path, ext: &str) -> bool {
    // Reject device paths, network shares, streams, and unrelated extensions.
    path.is_absolute()
        && matches!(path.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)))
        && !path.as_os_str().as_encoded_bytes()[2..].contains(&b':')
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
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
    let bytes = match data {
        Output::Document(md) => md.into_bytes(),
        Output::Frame(frame) => encode(&frame).map_err(|_| "PNG 编码失败")?,
    };
    if cancel.load(Ordering::Acquire) {
        return Err("已取消");
    }
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    };
    let file = std::fs::OpenOptions::new()
        .write(true)
        .access_mode(GENERIC_WRITE.0 | DELETE.0)
        .create_new(true)
        .share_mode(0)
        .open(&path)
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
    pending(true).map_err(|_| "目录不支持受保护写入，请换一个目录")?;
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
