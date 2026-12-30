use crate::network::Config;
use std::io::{self, IsTerminal, Write};

fn line(label: &str) -> Result<String, &'static str> {
    print!("{label}  ");
    io::stdout().flush().map_err(|_| "终端不可写")?;
    let mut s = String::new();
    if io::stdin().read_line(&mut s).map_err(|_| "读取输入失败")? == 0 {
        return Err("已退出");
    }
    Ok(s.trim().to_string())
}

#[cfg(windows)]
fn secret(label: &str) -> Result<String, &'static str> {
    // Restore the original console mode even on an early return/unwind.
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleMode(h: RawHandle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: RawHandle, mode: u32) -> i32;
    }
    struct Restore(RawHandle, u32);
    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: stdin remains open during the complete prompt.
            unsafe {
                SetConsoleMode(self.0, self.1);
            }
        }
    }
    let stdin = io::stdin();
    let h = stdin.as_raw_handle();
    let mut m = 0;
    // SAFETY: h is borrowed for the lifetime of stdin and m is writable.
    if unsafe { GetConsoleMode(h, &mut m) == 0 || SetConsoleMode(h, m & !4) == 0 } {
        return Err("当前终端不支持隐藏输入。请使用环境变量。");
    }
    let _guard = Restore(h, m);
    let value = line(label);
    println!();
    value
}
#[cfg(not(windows))]
fn secret(_: &str) -> Result<String, &'static str> {
    Err("请在本机通过环境变量配置后使用 --small、--jev 或 --all")
}

fn key(name: &str, prompt: &str) -> Result<String, &'static str> {
    match std::env::var(name).ok().filter(|s| !s.trim().is_empty()) {
        Some(value) => {
            println!("本次将使用 {name}。");
            Ok(value)
        }
        None => secret(prompt),
    }
}
pub fn choose() -> Result<(Option<Config>, Option<Config>), &'static str> {
    if !io::stdin().is_terminal() {
        return Err("请在交互终端中运行向导");
    }
    println!("\nLifeOS   /   活动判断实验\n\n40 组虚构片段 · 每组判断事件边界、记忆候选和是否需要复核。\n不会读取桌面、历史库或 Ask 配置。没有实际写入记忆或唤醒助手的权限。");
    println!("\n  1   A  仅 Rust，本地离线\n  2   A+B  加测 OpenAI 兼容小模型\n  3   A+C  加测 TypeSafe Jev\n  4   A+B+C  同批对照\n");
    let pick = line("选择 1–4，直接回车仅测 A")?;
    if pick.is_empty() || pick == "1" {
        return Ok((None, None));
    }
    if !matches!(pick.as_str(), "2" | "3" | "4") {
        return Err("已取消");
    }
    let b = if pick != "3" {
        let url = std::env::var("LIFEOS_LAB_URL")
            .ok()
            .filter(|v| !v.is_empty())
            .map_or_else(|| line("小模型根地址，如 http://127.0.0.1:8000/v1"), Ok)?;
        let model = std::env::var("LIFEOS_LAB_MODEL")
            .ok()
            .filter(|v| !v.is_empty())
            .map_or_else(|| line("模型 ID"), Ok)?;
        let b = Config::small(
            url,
            model,
            key("LIFEOS_LAB_KEY", "小模型密钥（隐藏输入，无需密钥请回车）")?,
        )?;
        println!("B 将访问 {}。内网 HTTP 为明文。", b.origin());
        Some(b)
    } else {
        None
    };
    let c = if pick != "2" {
        println!("C 将访问 TypeSafe 官方 https://api.typesafe.ai/v1/systemone。");
        Some(Config::jev(key(
            "TYPESAFE_API_KEY",
            "Jev 密钥（隐藏输入）",
        )?)?)
    } else {
        None
    };
    println!("每个所选模型最多接收 40 次合成请求，可能产生费用。报告仅含数字、测试标签和判定。");
    if !line("确认发送请键入 Y，其他输入取消")?.eq_ignore_ascii_case("y") {
        return Err("已取消");
    }
    Ok((b, c))
}
