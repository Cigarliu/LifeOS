fn main() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!(
        "cargo:rustc-env=STAMP={}",
        std::env::var("GITHUB_SHA").unwrap_or_else(|_| "local".into())
    );
    for path in ["native", "../bench/native", "../../app/model"] {
        println!("cargo:rerun-if-changed={path}");
    }
    if std::env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let root = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for f in ["det.bin", "rec.bin"] {
        let raw = std::fs::read(format!("../../app/model/{f}")).unwrap();
        std::fs::write(root.join(f), pack(&raw, 2)).unwrap();
    }
    let mut b = cc::Build::new();
    b.cpp(true)
        .flag("/std:c++20")
        .flag("/EHsc")
        .flag("/utf-8")
        .flag("/Zc:__cplusplus")
        .define("NOMINMAX", None)
        .define("WIN32_LEAN_AND_MEAN", None)
        .files([
            "native/mf.cpp",
            "native/scene.cpp",
            "native/av12.cpp",
            "native/trace.cpp",
            "native/meter.cpp",
        ])
        .compile("cold");
    for lib in [
        "crypt32",
        "d3d12",
        "d3d11",
        "dxgi",
        "dxguid",
        "user32",
        "gdi32",
        "windowscodecs",
        "runtimeobject",
        "ole32",
        "psapi",
        "pdh",
        "mf",
        "mfplat",
        "mfuuid",
        "wmcodecdspuuid",
        "strmiids",
        "propsys",
        "oleaut32",
        "uuid",
        "windowsapp",
        "shlwapi",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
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
