use super::*;
use std::sync::Mutex;
#[derive(Default)]
struct Probe {
    calls: Mutex<Vec<(Vec<String>, usize)>>,
}
impl DecisionProvider for Probe {
    fn decide(
        &self,
        q: &[String],
        _e: &str,
        images: &[String],
        _: &AtomicBool,
    ) -> Res<Vec<Option<bool>>> {
        self.calls.lock().unwrap().push((q.to_vec(), images.len()));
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
