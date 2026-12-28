fn main() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    if std::env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let mut b = cc::Build::new();
    b.cpp(true)
        .flag("/std:c++20")
        .flag("/EHsc")
        .flag("/utf-8")
        .flag("/Zc:__cplusplus")
        .define("NOMINMAX", None)
        .define("WIN32_LEAN_AND_MEAN", None);
    for f in [
        "platform", "scene", "capture", "convert", "encode", "decode", "desktop", "roi",
    ] {
        b.file(format!("native/{f}.cpp"));
    }
    b.compile("lab");
    for lib in [
        "d3d11",
        "dwmapi",
        "dxgi",
        "d3dcompiler",
        "user32",
        "gdi32",
        "windowsapp",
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
        "shlwapi",
        "uuid",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
