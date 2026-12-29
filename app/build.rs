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
    println!("cargo:rerun-if-changed=qa/border.cpp");
    println!("cargo:rerun-if-changed=qa/dda.cpp");
    println!("cargo:rerun-if-changed=qa/tray.cpp");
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
    for f in ["platform", "convert", "encode", "decode", "desktop"] {
        b.file(format!("../tools/bench/native/{f}.cpp"));
    }
    b.include("sdk/build/native/include")
        .file("native/shell.cpp")
        .file("native/bridge.cpp")
        .file("native/consent.cpp")
        .file("native/settings.cpp")
        .file("qa/border.cpp")
        .file("qa/dda.cpp")
        .file("qa/tray.cpp")
        .compile("engine");
    println!("cargo:rerun-if-changed=../tools/bench/native");
    println!(
        "cargo:rustc-link-search=native={}/sdk/build/native/x64",
        std::env::var("CARGO_MANIFEST_DIR").unwrap()
    );
    println!("cargo:rustc-link-lib=static=WebView2LoaderStatic");
    for lib in [
        "d3d11",
        "dwmapi",
        "dxgi",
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
