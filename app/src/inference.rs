//! The recognition queue owns the model, independent of UI and capture.
//! Keep at most one engine and no auxiliary worker process.
use crate::ocr::load;
use lifeos::Res;
use qppocr::Engine;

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
pub struct Session(Engine);
impl Session {
    pub fn open() -> Res<Self> {
        load().map(Self)
    }
    pub fn run(&mut self, w: u32, h: u32, rgb: Vec<u8>) -> Res<Predictions> {
        let len = u64::from(w) * u64::from(h);
        if !(1..=16384).contains(&w)
            || !(1..=16384).contains(&h)
            || len > 36_000_000
            || len * 3 != rgb.len() as u64
        {
            return Err("无效的识别区域".to_owned());
        }
        infer(&self.0, w, h, rgb)
    }
}
