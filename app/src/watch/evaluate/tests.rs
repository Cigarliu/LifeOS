use super::*;
use std::sync::Mutex;
#[derive(Default)]
struct Probe {
    calls: Mutex<Vec<(Vec<String>, usize)>>,
}
impl DecisionProvider for Probe {
    fn decide(
        &self,
        q: &[provider::Question<'_>],
        _e: &provider::Observation<'_>,
        images: &[String],
        _: &AtomicBool,
    ) -> Res<Vec<Option<bool>>> {
        self.calls
            .lock()
            .unwrap()
            .push((q.iter().map(|s| s.text.to_owned()).collect(), images.len()));
        Ok(q.iter()
            .enumerate()
            .map(|(i, _)| {
                if images.is_empty() && i < 2 {
                    None
                } else {
                    Some(true)
                }
            })
            .collect())
    }
}
fn job() -> Job {
    Job {
        lane: 0,
        app: "Editor".into(),
        times: vec![1100, 3100],
        previous: None,
        rules: (1..4)
            .map(|i| Rule {
                id: i,
                state: Status::Enabled,
                since: 1000,
                images: i != 1,
                direct: false,
                last_hit: [0; 2],
                draft: Draft {
                    question: format!("question {i}"),
                    ..super::super::tests::draft()
                },
            })
            .collect(),
    }
}
#[test]
fn only_unresolved_permitted_rules_receive_images() {
    let probe = Probe::default();
    let review = job()
        .evaluate(
            &probe,
            &[Some("a".into()), Some("b".into())],
            &AtomicBool::new(false),
            || 5000,
            |ts| {
                assert_eq!(ts, [1100, 3100]);
                Ok(vec!["frame1".into(), "frame2".into()])
            },
        )
        .unwrap();
    let calls = probe.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0.len(), 3);
    assert_eq!(calls[0].1, 0);
    assert_eq!(calls[1].0, ["question 2"]);
    assert_eq!(calls[1].1, 2);
    assert_eq!(
        review.answers,
        [
            (1, None, false),
            (2, Some(true), true),
            (3, Some(true), false)
        ]
    );
}
#[test]
fn cancellation_missing_pixels_and_dedup_fail_quietly() {
    let probe = Probe::default();
    let text = [Some("a".into()), Some("b".into())];
    let cancel = AtomicBool::new(true);
    assert!(job()
        .evaluate(&probe, &text, &cancel, || 5000, |_| panic!())
        .is_err());
    assert!(probe.calls.lock().unwrap().is_empty());
    cancel.store(false, Ordering::Release);
    let a = job()
        .evaluate(&probe, &text, &cancel, || 5000, |_| Err("missing".into()))
        .unwrap();
    assert!(a.image_failed && a.answers[1].1.is_none());
    let mut j = job();
    for r in &mut j.rules {
        r.images = false;
    }
    j.previous = Some(a.digest);
    assert!(j
        .evaluate(&probe, &text, &cancel, || 5000, |_| panic!())
        .unwrap()
        .answers
        .is_empty());
    assert_eq!(probe.calls.lock().unwrap().len(), 1);
}

#[test]
fn lease_is_checked_again_before_read_and_after_image_decode() {
    let probe = Probe::default();
    let text = [Some("a".into()), Some("b".into())];
    let stop = AtomicBool::new(false);
    let expires = 1000 + LEASE;
    let now = std::cell::Cell::new(expires - 1);
    assert!(job()
        .evaluate(
            &probe,
            &text,
            &stop,
            || now.get(),
            |_| {
                now.set(expires);
                Ok(vec!["one".into(), "two".into()])
            }
        )
        .is_err());
    assert_eq!(probe.calls.lock().unwrap().len(), 1);
    assert!(job()
        .evaluate(&probe, &text, &stop, || expires, |_| panic!())
        .is_err());
    assert_eq!(probe.calls.lock().unwrap().len(), 1);
}

#[test]
fn direct_only_skips_the_text_call_and_fails_closed_without_pixels() {
    let probe = Probe::default();
    let text = [Some("one".into()), Some("two".into())];
    for success in [false, true] {
        let mut j = job();
        j.rules.retain(|r| r.images);
        for r in &mut j.rules {
            r.direct = true
        }
        let report = j
            .evaluate(
                &probe,
                &text,
                &AtomicBool::new(false),
                || 5000,
                |_| {
                    if success {
                        Ok(vec!["A".into(), "B".into()])
                    } else {
                        Err("missing".into())
                    }
                },
            )
            .unwrap();
        assert_eq!(report.image_failed, !success);
        assert_eq!(
            report.answers,
            [
                (2, success.then_some(true), success),
                (3, success.then_some(true), success)
            ]
        );
    }
    assert_eq!(
        *probe.calls.lock().unwrap(),
        [(vec!["question 2".to_owned(), "question 3".to_owned()], 2)]
    );
}

#[test]
fn mixed_grants_preserve_order_and_keep_text_only_rules_out_of_visual_requests() {
    let mut j = job();
    j.rules[2].direct = true;
    let probe = Probe::default();
    let report = j
        .evaluate(
            &probe,
            &[Some("A".into()), Some("B".into())],
            &AtomicBool::new(false),
            || 5000,
            |_| Ok(vec!["A".into(), "B".into()]),
        )
        .unwrap();
    let calls = probe.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, ["question 1", "question 2"]);
    assert_eq!(calls[0].1, 0);
    assert_eq!(calls[1].0, ["question 2", "question 3"]);
    assert_eq!(calls[1].1, 2);
    assert_eq!(
        report.answers,
        [
            (1, None, false),
            (2, Some(true), true),
            (3, Some(true), true)
        ]
    );
}

#[test]
fn invalid_direct_grant_or_cancellation_never_reaches_transport() {
    let probe = Probe::default();
    let stop = AtomicBool::new(false);
    let mut j = job();
    j.rules[0].direct = true;
    let text = [Some("one".into()), Some("two".into())];
    assert!(j
        .evaluate(&probe, &text, &stop, || 5000, |_| panic!())
        .is_err());
    let mut j = job();
    j.rules.retain(|r| r.images);
    for r in &mut j.rules {
        r.direct = true
    }
    assert!(j
        .evaluate(
            &probe,
            &text,
            &stop,
            || 5000,
            |_| {
                stop.store(true, Ordering::Release);
                Ok(vec!["one".into(), "two".into()])
            }
        )
        .is_err());
    assert!(probe.calls.lock().unwrap().is_empty());
}
