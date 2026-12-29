//! The database stores a preference or a refusal, never a grant. Only the result
//! of a current Windows request can turn off a WGC session's border requirement.
use serde_json::{json, Value};
pub const SYSTEM_DENIED: i32 = 0;
pub const NOT_DECLARED: i32 = 1;
pub const USER_DENIED: i32 = 2;
pub const PROMPT: i32 = 3;
pub const ALLOWED: i32 = 4;
pub const KEEP: i32 = -1;
const UNSUPPORTED: i32 = -2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    First,
    Revalidate,
    Waiting,
    Resolved(i32),
}

pub struct Border {
    pub packaged: bool,
    phase: Phase,
    serial: u32,
    pub screens: [i32; 2],
}
impl Border {
    pub fn key(packaged: bool) -> i64 {
        if packaged {
            4
        } else {
            3
        }
    }
    pub fn new(packaged: bool, saved: i64) -> Self {
        // Shift by 2^32 to distinguish zero (no preference) from DeniedBySystem (0).
        let phase = if saved == 0 {
            Phase::First
        } else {
            match saved
                .checked_sub(1 << 32)
                .and_then(|x| i32::try_from(x).ok())
            {
                Some(ALLOWED) => Phase::Revalidate,
                Some(s) => Phase::Resolved(s),
                None => Phase::First,
            }
        };
        Self {
            packaged,
            phase,
            serial: 0,
            screens: [0; 2],
        }
    }
    pub fn needs_choice(&self) -> bool {
        self.phase == Phase::First
    }
    pub fn awaiting(&self) -> bool {
        self.phase == Phase::Waiting
    }
    pub fn granted(&self) -> bool {
        self.phase == Phase::Resolved(ALLOWED)
    }
    pub fn begin(&mut self, manual: bool) -> Option<(u32, bool)> {
        if self.awaiting() || (!manual && matches!(self.phase, Phase::Resolved(_))) {
            return None;
        }
        let ask = manual || self.phase == Phase::First;
        self.serial = self.serial.wrapping_add(1);
        self.phase = Phase::Waiting;
        self.screens = [0; 2];
        Some((self.serial, ask))
    }
    pub fn finish(&mut self, serial: u32, status: i32) -> bool {
        if !self.awaiting() || serial != self.serial {
            return false;
        }
        self.phase = Phase::Resolved(status);
        true
    }
    pub fn keep(&mut self) {
        self.phase = Phase::Resolved(KEEP);
        self.screens = [0; 2]
    }
    pub fn saved(&self) -> i64 {
        match self.phase {
            Phase::Resolved(v) => (1i64 << 32) + i64::from(v),
            _ => 0,
        }
    }
    pub fn recheck(&mut self, check: impl FnOnce() -> i32) {
        if self.packaged && self.granted() && self.screens != [0; 2] {
            let current = check();
            if current != ALLOWED {
                self.phase = Phase::Resolved(current)
            }
        }
        self.screens = [0; 2];
    }
    fn description(&self) -> String {
        match self.phase {
            Phase::First => "首次记录时询问".into(),
            Phase::Revalidate => "等待 Windows 重新确认".into(),
            Phase::Waiting => "等待授权，尚未启动采集".into(),
            Phase::Resolved(ALLOWED) => "Windows 已允许".into(),
            Phase::Resolved(KEEP) => "保留系统边框".into(),
            Phase::Resolved(SYSTEM_DENIED) => "系统或策略未允许".into(),
            Phase::Resolved(USER_DENIED) => "Windows 用户已拒绝".into(),
            Phase::Resolved(PROMPT) => "需重新授权".into(),
            Phase::Resolved(NOT_DECLARED) => "未识别到无边框能力声明".into(),
            Phase::Resolved(UNSUPPORTED) => "系统缺少无边框 API".into(),
            Phase::Resolved(code) => format!("权限调用失败 · 0x{:08X}", code as u32),
        }
    }
    pub fn report(&self, diag: &mut Value) {
        diag["应用身份"] = json!(if self.packaged {
            "Windows 包身份"
        } else {
            "单文件便携版"
        });
        diag["无边框授权"] = json!(self.description());
        for (i, title) in ["主屏边框", "副屏边框"].iter().enumerate() {
            let status = match self.screens[i] {
                0 => {
                    diag.as_object_mut().unwrap().remove(*title);
                    continue;
                }
                1 if self.granted() => "仍要求黄边 · true",
                1 => "保留黄边 · true",
                2 if self.granted() => "已请求无黄边 · false",
                2 => "未申请 · API 回读 false",
                _ => "设置或回读失败",
            };
            diag[*title] = json!(status);
        }
    }
    pub fn ui(&self) -> Value {
        json!({"pending":self.awaiting(),"allowed":self.granted(),"package":self.packaged,
               "hint":matches!(self.phase,Phase::Resolved(v) if v!=KEEP&&v!=ALLOWED&&v!=USER_DENIED&&v!=UNSUPPORTED)&&!self.packaged,
               "partial":self.granted()&&self.screens.iter().any(|&v|v!=0&&v!=2)})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grants_are_live_not_cached() {
        for packaged in [true, false] {
            let mut p = Border::new(packaged, 0);
            let (serial, ask) = p.begin(false).unwrap();
            assert!(ask);
            assert!(p.begin(true).is_none());
            assert!(!p.granted());
            assert!(p.finish(serial, ALLOWED));
            assert!(p.granted());
            for _ in 0..10 {
                assert!(p.begin(false).is_none())
            }
            let mut restart = Border::new(packaged, p.saved());
            assert!(!restart.granted());
            let (id, ask) = restart.begin(false).unwrap();
            assert!(!ask);
            assert!(restart.finish(id, USER_DENIED));
            assert!(!restart.granted())
        }
    }
    #[test]
    fn denied_unsupported_and_failed_do_not_reprompt() {
        for v in [
            SYSTEM_DENIED,
            USER_DENIED,
            NOT_DECLARED,
            PROMPT,
            KEEP,
            UNSUPPORTED,
            0x80070005u32 as i32,
            98,
        ] {
            let mut p = Border::new(false, 0);
            let (id, _) = p.begin(false).unwrap();
            assert!(p.finish(id, v));
            assert!(!p.granted());
            let mut again = Border::new(false, p.saved());
            assert!(again.begin(false).is_none());
            let (id, ask) = again.begin(true).unwrap();
            assert!(ask);
            again.keep();
            assert!(!again.finish(id, ALLOWED));
            assert!(!again.granted())
        }
        assert_ne!(Border::key(true), Border::key(false));
    }
    #[test]
    fn recheck_and_mixed_readbacks() {
        let mut p = Border::new(true, 0);
        let (id, _) = p.begin(false).unwrap();
        assert!(p.finish(id, ALLOWED));
        assert!(!p.finish(id, USER_DENIED));
        p.screens = [2, 1];
        assert_eq!(p.ui()["partial"], true);
        let mut diag = json!({});
        p.report(&mut diag);
        assert!(diag["主屏边框"].as_str().unwrap().contains("false"));
        assert!(diag["副屏边框"].as_str().unwrap().contains("true"));
        p.recheck(|| USER_DENIED);
        assert!(!p.granted());
        p.screens = [1, 0];
        p.report(&mut diag);
        assert!(diag.get("副屏边框").is_none())
    }
    #[cfg(windows)]
    #[test]
    fn both_screens_set_before_start_and_failure_is_local() {
        extern "C" {
            fn check_session_policy() -> i32;
        }
        assert_eq!(unsafe { check_session_policy() }, 0)
    }
}
