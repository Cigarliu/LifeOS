fn main() {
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
    println!("cargo:rerun-if-changed=qa/dda.cpp");
    println!("cargo:rerun-if-changed=qa/tray.cpp");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    if std::env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let v = std::fs::read("native/rewind.vec").unwrap();
    let packed = pack(&v, 4);
    let root = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for file in ["det.bin", "rec.bin"] {
        let input = format!("model/{file}");
        println!("cargo:rerun-if-changed={input}");
        let data = std::fs::read(&input).unwrap();
        let bytes = pack(&data, 2);
        std::fs::write(root.join(file), bytes).unwrap();
    }
    let mut code = format!(
        "static constexpr size_t styleLen={};\nstatic const unsigned char layoutBytes[]={{",
        v.len()
    );
    for row in packed.chunks(48) {
        code.push('\n');
        for byte in row {
            code.push_str(&format!("{byte},"));
        }
    }
    code.push_str("};\n");
    std::fs::write(root.join("layout.inc"), code).unwrap();
    let mut b = cc::Build::new();
    println!("cargo:rerun-if-changed=qa");
    if std::env::var_os("CARGO_FEATURE_ACCEPTANCE").is_some() {
        b.define("LIFEOS_ACCEPTANCE", None);
        b.file("qa/coverage.cpp");
    }
    b.cpp(true)
        .flag("/std:c++20")
        .flag("/EHsc")
        .flag("/utf-8")
        .flag("/Zc:__cplusplus")
        .define("NOMINMAX", None)
        .define("WIN32_LEAN_AND_MEAN", None);
    for f in ["platform", "convert", "encode", "decode", "desktop"] {
        b.file(format!("../tools/bench/native/{f}.cpp"));
    }
    b.define("LIFEOS_PLAYBACK", None)
        .include(std::env::var("OUT_DIR").unwrap())
        .file("native/playback.cpp")
        .file("native/shell.cpp")
        .file("native/bridge.cpp")
        .file("native/consent.cpp")
        .file("native/settings.cpp")
        .file("native/protection.cpp")
        .file("native/vision.cpp")
        .file("qa/border.cpp")
        .file("qa/dda.cpp")
        .file("qa/tray.cpp")
        .compile("engine");
    println!("cargo:rerun-if-changed=../tools/bench/native");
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
