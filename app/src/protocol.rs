//! Owned messages across the STA/recorder boundary. Large and frequent
//! requests never make a round trip through JSON. Low-rate settings and
//! model payloads are validated in their respective services.
use lifeos_core::search::{Frame, Page, Query};
use serde_json::Value;

macro_rules! actions {
    ($($name:ident => $label:literal),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum Action { $($name,)+ OcrReady, Consent, Folder }
        impl Action {
            pub fn from_ui(name:&str)->Option<Self>{
                match name { $($label=> Some(Self::$name),)+ _=>None }
            }
        }
    };
}
actions! {
    Start=>"start", Show=>"show", Hide=>"hide", Lock=>"lock", Unlock=>"unlock",
    Pause=>"pause", Notice=>"notice", DisplayChanged=>"displayChanged", Exit=>"exit", Ready=>"ready",
    Privacy=>"privacy", Backend=>"backend", RequestBorder=>"requestBorder",
    KeepBorder=>"keepBorder", Continuity=>"continuity", Ocr=>"ocr", Startup=>"startup", Transparency=>"transparency",
    HistoryTools=>"historyTools", StorageEstimate=>"storageEstimate", Retention=>"retention", MoveCancel=>"moveCancel", MoveApproved=>"moveApproved", Erase=>"erase",
    LabRun=>"labRun", LabOpen=>"labOpen", Clip=>"clip", Star=>"star", Text=>"text",
    Window=>"window", CancelFind=>"cancelFind", Ask=>"ask", ChatStore=>"chatStore",
    AskInput=>"askInput", VisualDecision=>"visualDecision", CancelAsk=>"cancelAsk",
    Mcp=>"mcp",Update=>"update", Watch=>"watch", ModelConfig=>"modelConfig", ModelSave=>"modelSave", ModelList=>"modelList", ModelTest=>"modelTest"
}
#[derive(Debug)]
pub enum AppCommand {
    LockDraft(Box<crate::events::background::LockDraft>),
    Propose(crate::events::background::Proposal),
    Control(Action, Value),
    Frame(Frame, u64),
    Find(Query, u64),
}
impl AppCommand {
    pub fn ui(payload: Value) -> Option<Self> {
        Some(Self::Control(
            Action::from_ui(payload["cmd"].as_str()?)?,
            payload,
        ))
    }
}
pub enum AppEvent {
    McpSeek {
        lane: i64,
        at: i64,
        start: i64,
        ticket: u64,
    },
    Notice(crate::notice::Status, Option<crate::notice::Alert>),
    Background(crate::events::background::Reply),
    AskSignals(crate::events::Subscription),
    Restore {
        epoch: std::sync::Arc<std::sync::atomic::AtomicU64>,
        ticket: u64,
        value: Value,
    },
    Hits(i64, Result<Page, String>),
    Update(Value),
    FinishUpgrade,
    IdleUpgrade(Box<dyn FnOnce() -> bool + Send>),
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_native_callbacks_may_signal_privileged_events() {
        for cmd in [
            "_wgc",
            "_ocrReady",
            "_folder",
            "frame",
            "find",
            "proposed",
            "watchDraft",
            "lockDraft",
            "unknown",
        ] {
            assert!(AppCommand::ui(serde_json::json!({"cmd":cmd})).is_none())
        }
        assert!(matches!(
            AppCommand::ui(serde_json::json!({"cmd":"pause"})),
            Some(AppCommand::Control(Action::Pause, _))
        ));
    }
}
