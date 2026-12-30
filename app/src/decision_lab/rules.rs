//! Transparent, deliberately simple baseline. No scenario, application or
//! fixture lookup. The cue lists only express general modality and status.
use super::{encode, Failure, Provider};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) struct Rules;

fn bigrams(text: &str) -> BTreeSet<(char, char)> {
    let chars = text.chars().filter(|c| c.is_alphanumeric());
    chars.clone().zip(chars.skip(1)).collect()
}

// Compare shared character pairs, normalized to the shorter reading. A
// weak match is inconclusive without an independent context change.
fn boundary(input: &Value, old: &str, new: &str) -> Option<bool> {
    let (a, b) = (bigrams(old), bigrams(new));
    let shorter = a.len().min(b.len());
    if shorter < 3 {
        return None;
    }
    let common = a.intersection(&b).count();
    if common * 3 >= shorter {
        return Some(false);
    }
    let (prior, current) = (&input["before"], &input["after"]);
    let switched = prior["app"] != 0 && current["app"] != 0 && prior["app"] != current["app"];
    let gap = current["start_ms"].as_i64()? - prior["stop_ms"].as_i64()?;
    (common == 0 || switched || gap >= 60_000).then_some(true)
}

impl Provider for Rules {
    fn decide(&mut self, input: &Value) -> Result<Value, Failure> {
        let old = input["before"]["ocr"].as_str().ok_or(Failure::Invalid)?;
        let new = input["after"]["ocr"].as_str().ok_or(Failure::Invalid)?;
        let boundary = boundary(input, old, new);
        if new.is_empty() || new.contains('…') {
            return Ok(encode([boundary, None, None]));
        }

        let has = |cues: &[&str]| cues.iter().any(|cue| new.contains(cue));
        let durable = has(&["默认", "今后", "以后", "长期", "固定", "永久", "偏好"]);
        let tentative = has(&["临时", "本次", "草案", "考虑", "待定"]);
        let blocked = has(&["失败", "中止", "无法", "阻塞", "冲突", "矛盾"]);
        let resolved = has(&["已恢复", "已解决", "成功", "示例"]);
        Ok(encode([
            boundary,
            Some(new != old && durable && !tentative),
            Some(blocked && !resolved),
        ]))
    }
}
