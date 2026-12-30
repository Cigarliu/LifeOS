//! Standalone synthetic lab. It has no link to the recorder, database, settings,
//! Ask session, model profile, user files or desktop. Explicit opt-in per arm.
mod decision_lab;
#[path = "decision_io/network.rs"]
mod network;
#[path = "decision_io/report.rs"]
mod report;
#[path = "decision_io/wizard.rs"]
mod wizard;
use decision_lab::Provider;
use network::{Config, Remote};
use std::process::ExitCode;

fn execute() -> Result<bool, &'static str> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode] = args.as_slice() else {
        return Err("请使用 --wizard、--offline、--small、--jev 或 --all");
    };
    let (b, c) = match mode.as_str() {
        "--offline" => (None, None),
        "--wizard" => wizard::choose()?,
        "--small" => (Some(Config::small_env()?), None),
        "--jev" => (None, Some(Config::jev_env()?)),
        "--all" => (Some(Config::small_env()?), Some(Config::jev_env()?)),
        _ => return Err("无效的测试参数"),
    };
    let mut small = b.map(Remote::new).transpose()?;
    let mut jev = c.map(Remote::new).transpose()?;
    let mut data = decision_lab::run(
        small.as_mut().map(|p| p as &mut dyn Provider),
        jev.as_mut().map(|p| p as &mut dyn Provider),
    );
    let mut complete = true;
    for (id, remote) in [("local", small), ("cloud", jev)] {
        if let Some(remote) = remote {
            let arm = &mut data["arms"][id];
            arm["transport"] = remote.stats();
            if arm["status"] != "complete" {
                complete = false;
            }
        }
    }
    report::save(&data)?;
    Ok(complete)
}

fn main() -> ExitCode {
    match execute() {
        Ok(true) => {
            println!("测试完成。");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            eprintln!("部分请求未完成。已生成报告，可展开查看错误类别。");
            ExitCode::from(3)
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}
