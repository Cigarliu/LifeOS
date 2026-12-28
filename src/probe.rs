//! Synthetic GPU UI test session. It never opens a real history directory,
//! enumerates real windows, registers shortcuts or starts a capture.
use crate::{
    model::now,
    store::{Entry, Store},
};
use std::path::PathBuf;

pub fn enabled() -> bool {
    static MODE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        std::env::args_os()
            .nth(1)
            .is_some_and(|s| s == "--ui-check")
    })
}
pub fn seed() -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("LifeOS-probe-{}-{}", std::process::id(), now()));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let mut store = Store::open(root.clone())?;
    let mut image = crate::qa::synthetic();
    let t = now() - 30000;
    for i in 0..4 {
        let y = 585 + i * 14;
        for p in image[y * 1280 * 4 + 1200..y * 1280 * 4 + 4000].chunks_exact_mut(4) {
            p.copy_from_slice(&[81, 171, 39, 255]);
        }
        store.save(
            Entry {
                id: t + i as u64 * 1000,
                app: "Synthetic.exe".into(),
                title: format!("测试窗口 {}", i + 1),
                text: format!("视 觉 检 索 test_{i}"),
                star: false,
                w: 1280,
                h: 720,
            },
            &image,
        )?;
    }
    Ok(root)
}
pub fn write(s: &str) {
    use std::io::Write;
    if let Some(path) = std::env::args_os().nth(2) {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
        {
            let _ = writeln!(f, "{s}");
        }
    }
}
