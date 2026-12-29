fn main() {
    if std::env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let app = "../../app";
    for f in [
        "native.cpp",
        "canvas.h",
        "web.h",
        "bench.h",
        "media.h",
        "generated",
        "../bench/native/decode.cpp",
        "../../app/src/native.rs",
    ] {
        println!("cargo:rerun-if-changed={f}");
    }
    let sdk = std::env::current_dir()
        .unwrap()
        .join(app)
        .join("sdk/build/native");
    cc::Build::new()
        .cpp(true)
        .flag("/std:c++20")
        .flag("/EHsc")
        .flag("/utf-8")
        .flag("/bigobj")
        .define("NOMINMAX", None)
        .define("WIN32_LEAN_AND_MEAN", None)
        .include(sdk.join("include"))
        .include("../bench/native")
        .include("../../app/native")
        .file("native.cpp")
        .compile("lab");
    println!(
        "cargo:rustc-link-search=native={}",
        sdk.join("x64").display()
    );
    println!("cargo:rustc-link-lib=static=WebView2LoaderStatic");
    for name in [
        "user32",
        "kernel32",
        "gdi32",
        "ole32",
        "oleaut32",
        "dwmapi",
        "d3d11",
        "dxgi",
        "dxguid",
        "dcomp",
        "d2d1",
        "dwrite",
        "shlwapi",
        "shell32",
        "version",
        "advapi32",
        "pdh",
        "windowscodecs",
        "mfplat",
        "mf",
        "mfuuid",
        "wmcodecdspuuid",
        "windowsapp",
        "strmiids",
        "propsys",
        "d3dcompiler",
        "psapi",
        "runtimeobject",
        "uuid",
    ] {
        println!("cargo:rustc-link-lib={name}");
    }
}
