//! A separate read-only projection for one specifically approved chat query.
//! Never serialize Book, Rule, Settings or Hit into a model-facing response.
use super::*;

// The archive snapshot supplies an immutable, filtered projection. The
// caller never acquires a Watch handle or a background service capability.
impl Archive {
    pub(crate) fn review_hits(
        &self,
        now: i64,
        range: std::ops::Range<i64>,
        lane: i64,
        title: &str,
        stopped: impl Fn() -> bool,
    ) -> Res<Value> {
        let db = self;
        if range.start < 0
            || range.is_empty()
            || range.end > now.saturating_add(1)
            || !(-1..=1).contains(&lane)
            || stopped()
        {
            return Err("关注查询已停止".into());
        }
        // Don't use Watch::open here. Reading cannot prune or re-save the book.
        let mut book = Book::load(db)?;
        book.clean(now);
        let mut rows = Vec::new();
        let mut confirmed = 0;
        let mut rejected = 0;
        let mut groups = Vec::new();
        for h in &book.hits {
            if stopped() {
                return Err("关注查询已停止".into());
            }
            if !range.contains(&h.at) || (lane >= 0 && h.lane != lane) {
                continue;
            }
            let Some(rule) = book.policies.iter().find(|p| p.id == h.policy_id) else {
                continue;
            };
            if !title.is_empty() && !rule.draft.title.to_lowercase().contains(title) {
                continue;
            }
            // A hit records the exact start of the sample it judged. Losing it
            // must never silently move the result to another nearby picture.
            let mut live = false;
            db.ask_frames(h.lane, h.at..h.at.saturating_add(1), false, 1, |frame| {
                live = frame.start == h.at
                    && frame.stop > h.at
                    && db.ask_app(frame.app) == Some(h.app.as_str());
                Ok(())
            })?;
            if !live || db.interrupted(h.at, h.at)? {
                continue;
            }
            let feedback = match h.feedback.as_str() {
                "correct" => {
                    confirmed += 1;
                    "user_confirmed"
                }
                "incorrect" => {
                    rejected += 1;
                    "user_rejected"
                }
                "" => "unreviewed",
                _ => continue,
            };
            // A local ordinal distinguishes rules without leaking global IDs,
            // unselected rule counts, rule instructions or identifiers.
            let group = match groups.iter().position(|id| *id == h.policy_id) {
                Some(i) => i + 1,
                None => {
                    groups.push(h.policy_id);
                    groups.len()
                }
            };
            rows.push(json!({"group":group,"at":h.at,"screen":h.lane+1,"feedback":feedback}));
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r["at"].as_i64()));
        Ok(
            json!({"items":rows,"total":rows.len(),"user_confirmed":confirmed,
            "user_rejected":rejected,"unreviewed":rows.len()-confirmed-rejected,
            "matched_groups":groups.len(),"retention_days":7,"max_kept":MAX_HITS}),
        )
    }
}
