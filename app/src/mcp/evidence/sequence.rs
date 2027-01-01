//! A sequence grants the same frame references as ordinary metadata. No OCR
//! or pixels. Optional between-frame observations require a separate native
//! confirmation, even on a previously paired client.
use super::*;
use crate::archive::sequence::{missing, NOTE};

impl Session {
    pub(in crate::mcp) fn sequence(
        &mut self,
        path: &Path,
        scope: &Scope,
        args: &Value,
        confirm: impl FnOnce(i64, i64, i64) -> Res<()>,
        refresh: impl FnOnce() -> Res<Scope>,
    ) -> Res<Value> {
        fields(
            args,
            &[
                "from",
                "until",
                "screen",
                "app",
                "limit",
                "strategy",
                "at",
                "include_clues",
            ],
        )?;
        let view = View::new(scope)?.range(args)?;
        let at = int(args, "at", -1)?;
        if args["strategy"] != "sequence"
            || args.get("screen").is_none()
            || !(view.from..view.until).contains(&at)
            || int(args, "limit", 3)? != 3
            || args.get("include_clues").is_some_and(|v| !v.is_boolean())
        {
            return Err(BAD.into());
        }
        let include = args["include_clues"] == true;
        if include
            && (scope.lane != -1
                || !scope.app.is_empty()
                || !view.filter.is_empty()
                || !view.excluded.is_empty())
        {
            return Err(DENIED.into());
        }
        let generation = crate::continuity::generation();
        let lane = view.lane;
        let db = Archive::cursor_snapshot(path).map_err(|_| BUSY)?;
        let steps = db
            .operation_sequence(lane, view.from..view.until, at, |app| {
                let (name, _) = db.activity_app(app).map_err(|_| BUSY)?;
                Ok(view.allows(&name))
            })
            .map_err(|_| BUSY)?;
        let mut sources = Vec::with_capacity(steps.len());
        for step in &steps {
            let point = if step.role == "center" {
                at
            } else {
                view.anchor(step.from, step.until)
            };
            let source = view.source(&db, lane, point, None)?;
            if source.start != step.key {
                return Err(GONE.into());
            }
            sources.push(source);
        }
        db.end_snapshot().map_err(|_| BUSY)?;
        view.check()?;
        let clues = if include && !steps.is_empty() {
            let from = steps[0].from;
            let until = steps[steps.len() - 1].until;
            // Freeze the returned interval before prompting. A new event must
            // never be added to this batch while a dialog is on screen.
            let value = crate::continuity::clues(lane, from, until, true).filter(|v| {
                ["foreground", "regions"].iter().any(|&key| {
                    v[key]
                        .as_array()
                        .is_some_and(|observations| !observations.is_empty())
                })
            });
            if value.is_some() {
                confirm(lane, from, until)?;
            }
            value
        } else {
            None
        };
        // Resolve in a fresh transaction. A clip, cut, pause, changed stamp,
        // or replaced archive invalidates the batch before any ID is issued.
        if !steps.is_empty() {
            let db = Archive::cursor_snapshot(path).map_err(|_| BUSY)?;
            let fresh = db
                .operation_sequence(lane, view.from..view.until, at, |app| {
                    Ok(view.allows(&db.activity_app(app).map_err(|_| BUSY)?.0))
                })
                .map_err(|_| BUSY)?;
            if fresh != steps {
                return Err(GONE.into());
            }
            for source in &sources {
                if view.source(&db, lane, source.at, None)? != *source {
                    return Err(GONE.into());
                }
            }
            db.end_snapshot().map_err(|_| BUSY)?;
        }
        view.check()?;
        if let Some(frozen) = &clues {
            let from = steps[0].from;
            let until = steps[steps.len() - 1].until;
            // Aged or capacity-evicted ticks do not advance the generation.
            // Re-read the exact approved projection, never a replacement.
            if crate::continuity::clues(lane, from, until, true).as_ref() != Some(frozen)
                || generation != crate::continuity::generation()
            {
                return Err(GONE.into());
            }
            // A prompt can outlive either edge of the rolling grant. Only
            // disclosed clues require this extra check, before issuing IDs.
            let live = refresh()?;
            if live.from > from || live.until < until || live.lane != -1 || !live.app.is_empty() {
                return Err(DENIED.into());
            }
        }
        let mut items = Vec::with_capacity(steps.len());
        for (step, source) in steps.iter().zip(sources) {
            let mut item = self.issue(source);
            item["from"] = step.from.into();
            item["until"] = step.until.into();
            item["role"] = step.role.into();
            items.push(item);
        }
        let mut page = json!({"strategy":"sequence","items":items,"missing":missing(&items),
            "note":NOTE,"partial":false});
        if include {
            page["clues"] = clues.unwrap_or(Value::Null);
        }
        page["sequence_summary"] = crate::archive::sequence::digest(&items, &page["clues"]);
        Ok(page)
    }
}
