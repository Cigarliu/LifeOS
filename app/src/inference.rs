//! The very same executable hosts a temporary, lower-priority inference
//! process. Only anonymous, inherited pipes. No history handles or RPC service.
use crate::ocr::load;
use lifeos::Res;
use qppocr::Engine;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};

type Predictions = Vec<([[f32; 2]; 4], String, f32)>;
fn infer(engine: &Engine, w: u32, h: u32, rgb: Vec<u8>) -> Res<Predictions> {
    let image = qppocr::rgb_from_bytes(w, h, rgb).map_err(|e| e.to_string())?;
    let result = engine
        .run(&image)
        .map_err(|e| format!("本地识别失败 · {e}"))?;
    Ok(result
        .lines
        .into_iter()
        .filter(|l| !l.text.trim().is_empty() && l.confidence.is_finite())
        .map(|l| (l.pts, l.text, l.confidence))
        .collect())
}
pub fn child() -> std::io::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut header = [0; 8];
    let mut model = None;
    while input.read_exact(&mut header).is_ok() {
        let w = u32::from_le_bytes(header[..4].try_into().unwrap());
        let h = u32::from_le_bytes(header[4..].try_into().unwrap());
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || w * h > 36_000_000 {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut rgb = vec![0; (w * h * 3) as usize];
        input.read_exact(&mut rgb)?;
        if model.is_none() {
            model = Some(load().map_err(std::io::Error::other)?)
        }
        let response = serde_json::to_vec(
            &infer(model.as_ref().unwrap(), w, h, rgb).map_err(std::io::Error::other)?,
        )?;
        output.write_all(&(response.len() as u32).to_le_bytes())?;
        output.write_all(&response)?;
        output.flush()?;
    }
    Ok(())
}
#[cfg_attr(test, allow(dead_code))]
pub struct Session(Child);
#[cfg_attr(test, allow(dead_code))]
impl Session {
    pub fn open() -> Res<Self> {
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00004000); // BELOW_NORMAL_PRIORITY_CLASS
        }
        cmd.arg("--lifeos-ocr-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
            .map_err(|e| format!("无法启动本机识别 · {e}"))
    }
    fn exchange(&mut self, w: u32, h: u32, rgb: Vec<u8>) -> std::io::Result<Predictions> {
        let input = self.0.stdin.as_mut().unwrap();
        input.write_all(&w.to_le_bytes())?;
        input.write_all(&h.to_le_bytes())?;
        input.write_all(&rgb)?;
        drop(rgb);
        let output = self.0.stdout.as_mut().unwrap();
        let mut n = [0; 4];
        output.read_exact(&mut n)?;
        let n = u32::from_le_bytes(n) as usize;
        if n > 8 * 1024 * 1024 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut data = vec![0; n];
        output.read_exact(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    }
    pub fn run(&mut self, w: u32, h: u32, rgb: Vec<u8>) -> Res<Predictions> {
        self.exchange(w, h, rgb)
            .map_err(|e| format!("本机文字识别中断 · {e}"))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
// libtest owns the entry point. The actual release EXEs test both pipes.
#[cfg(test)]
pub struct Tested(Engine);
#[cfg(test)]
impl Tested {
    pub fn open() -> Res<Self> {
        load().map(Self)
    }
    pub fn run(&mut self, w: u32, h: u32, rgb: Vec<u8>) -> Res<Predictions> {
        infer(&self.0, w, h, rgb)
    }
}
