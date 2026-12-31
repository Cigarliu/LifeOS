fn main() {
    let sha = std::env::var("GITHUB_SHA").unwrap_or_default();
    if sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit()) {
        println!("cargo:rustc-env=LIFEOS_COMMIT={sha}");
    }
    println!(
        "cargo:rustc-env=BUILD_ID={}",
        std::env::var("GITHUB_SHA")
            .unwrap_or_else(|_| "local".into())
            .chars()
            .take(8)
            .collect::<String>()
    );
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=qa");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    if std::env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let v = std::fs::read("native/rewind.vec").unwrap();
    let packed = pack(&v, 4);
    let root = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let res = root.join("lifeos.res");
    let icon = std::fs::read("native/LifeOS.ico").expect("read the Windows application icon");
    std::fs::write(&res, icon_resources(&icon)).unwrap();
    println!("cargo:rustc-link-arg={}", res.display());
    for file in ["det.bin", "rec.bin"] {
        let input = format!("model/{file}");
        println!("cargo:rerun-if-changed={input}");
        let data = std::fs::read(&input).unwrap();
        let bytes = pack(&data, 2);
        std::fs::write(root.join(file), bytes).unwrap();
    }
    std::fs::write(root.join("layout.bin"), packed).unwrap();
    println!("cargo:rustc-env=STYLE_LEN={}", v.len());
    for lib in [
        "d3d11",
        "imm32",
        "d2d1",
        "dwrite",
        "dcomp",
        "cabinet",
        "dwmapi",
        "dxgi",
        "dxguid",
        "d3dcompiler",
        "user32",
        "shell32",
        "version",
        "advapi32",
        "crypt32",
        "wtsapi32",
        "comctl32",
        "windowscodecs",
        "gdi32",
        "windowsapp",
        "runtimeobject",
        "ole32",
        "psapi",
        "pdh",
        "powrprof",
        "mf",
        "mfplat",
        "mfuuid",
        "wmcodecdspuuid",
        "strmiids",
        "propsys",
        "oleaut32",
        "shlwapi",
        "uuid",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}

// Native Win32 .res records use DWORD alignment. The group directory is the
// ICO directory with file offsets replaced by 16-bit RT_ICON resource IDs.
fn icon_resources(ico: &[u8]) -> Vec<u8> {
    fn record(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&32u32.to_le_bytes());
        for word in [
            0xffff,
            kind,
            0xffff,
            id,
            0,
            0,
            if kind == 0 { 0 } else { 0x1030 },
            if kind == 0 { 0 } else { 0x0409 },
            0,
            0,
            0,
            0,
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert!(n > 0);
    let mut out = Vec::with_capacity(ico.len() + 1024);
    record(&mut out, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    for (i, e) in ico[6..6 + 16 * n].chunks_exact(16).enumerate() {
        let id = (i + 1) as u16;
        let size = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        record(&mut out, 3, id, &ico[offset..offset + size]);
        group.extend_from_slice(&e[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    record(&mut out, 14, 101, &group);
    record(&mut out, 16, 1, &version_info());
    out
}

// Encode a Win32 VS_VERSION_INFO tree in the same .res as the icon.
// String lengths count UTF-16 units, binary lengths count bytes. Child
// blocks begin on DWORD boundaries and exclude their trailing padding.
fn version_info() -> Vec<u8> {
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    fn block(key: &str, text: bool, data: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0, 0];
        let size = if text { data.len() / 2 } else { data.len() };
        out.extend(u16::try_from(size).unwrap().to_le_bytes());
        out.extend(u16::from(text).to_le_bytes());
        out.extend(utf16(key));
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(data);
        for child in children {
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend(child);
        }
        let len = u16::try_from(out.len()).unwrap();
        out[..2].copy_from_slice(&len.to_le_bytes());
        out
    }
    let version = env!("CARGO_PKG_VERSION");
    let num = |s: &str| u32::from(s.parse::<u16>().expect("16-bit Windows version component"));
    let hi = num(env!("CARGO_PKG_VERSION_MAJOR")) << 16 | num(env!("CARGO_PKG_VERSION_MINOR"));
    let lo = num(env!("CARGO_PKG_VERSION_PATCH")) << 16;
    let fixed = [
        0xfeef04bd, 0x10000, hi, lo, hi, lo, 0x3f, 0, 0x40004, 1, 0, 0, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect::<Vec<_>>();
    let strings = [
        ("CompanyName", "Cigarliu"),
        ("FileDescription", "LifeOS for Windows"),
        ("FileVersion", version),
        (
            "LegalCopyright",
            "Copyright (c) 2026 Cigarliu and LifeOS contributors",
        ),
        ("ProductName", "LifeOS"),
        ("ProductVersion", version),
    ]
    .map(|(k, v)| block(k, true, &utf16(v), &[]));
    let info = block(
        "StringFileInfo",
        true,
        &[],
        &[block("040904B0", true, &[], &strings)],
    );
    let var = block(
        "VarFileInfo",
        true,
        &[],
        &[block("Translation", false, &[9, 4, 176, 4], &[])],
    );
    block("VS_VERSION_INFO", false, &fixed, &[info, var])
}

// Compress vector commands with the inbox Windows XPRESS Huffman codec.
// Cross-platform Rust checks generate the uncompressed form.
#[cfg(not(windows))]
fn pack(data: &[u8], _algorithm: u32) -> Vec<u8> {
    data.to_vec()
}
#[cfg(windows)]
fn pack(data: &[u8], _algorithm: u32) -> Vec<u8> {
    #[link(name = "cabinet")]
    extern "system" {
        fn CreateCompressor(alg: u32, opt: usize, out: *mut usize) -> i32;
        fn Compress(
            handle: usize,
            input: *const u8,
            n: usize,
            dst: *mut u8,
            m: usize,
            used: *mut usize,
        ) -> i32;
        fn CloseCompressor(handle: usize) -> i32;
    }
    let mut b = vec![0; data.len() * 2 + 1024];
    let mut n = 0;
    let mut handle = 0;
    unsafe {
        assert_ne!(CreateCompressor(_algorithm, 0, &mut handle), 0);
        let ok = Compress(
            handle,
            data.as_ptr(),
            data.len(),
            b.as_mut_ptr(),
            b.len(),
            &mut n,
        );
        CloseCompressor(handle);
        assert!(ok != 0 && n < data.len());
    }
    b.truncate(n);
    b
}
