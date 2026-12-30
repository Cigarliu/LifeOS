use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
struct Recorder(Vec<Value>);
impl Provider for Recorder {
    fn decide(&mut self, input: &Value) -> Result<Value, Failure> {
        self.0.push(input.clone());
        Ok(encode([None; 3]))
    }
}

#[test]
fn identical_blind_replay_with_bounded_inputs_and_no_text_in_output() {
    let (mut first, mut second) = (Recorder::default(), Recorder::default());
    let report = run(Some(&mut first), Some(&mut second));
    assert_eq!(first.0, second.0);
    assert_eq!(first.0.len(), 40);
    assert_eq!(report["planned"], first.0.len());
    let mut distinct = BTreeSet::new();
    let rendered = report.to_string();
    for input in &first.0 {
        assert_eq!(input.as_object().unwrap().len(), 3);
        assert!(input.to_string().len() <= 1024);
        assert!(distinct.insert(input.to_string()));
        assert!(["before", "after", "other"]
            .iter()
            .all(|k| input.get(*k).is_some()));
        for key in ["before", "after", "other"] {
            let window = &input[key];
            if window.is_null() {
                assert_eq!(key, "other");
                continue;
            }
            let ocr = window["ocr"].as_str().unwrap();
            assert_eq!(ocr.is_empty(), window["ocr_frames"] == 0);
            if !ocr.is_empty() {
                assert!(!rendered.contains(ocr));
            }
            for hidden in ["id", "expected", "group", "boundary", "memory", "wake"] {
                assert!(window.get(hidden).is_none());
            }
        }
        assert_eq!(input["other"].is_null(), input["after"]["overlap_ms"] == 0);
    }
    for key in TASKS {
        let task = &report["arms"]["local"]["summary"]["tasks"][key];
        assert_eq!(task["abstained"], 40);
        assert_eq!(task["coverage"], 0.0);
        assert!(task["precision"].is_null());
        let uncertain = task["uncertain"].as_u64().unwrap();
        let positives = task["positives"].as_u64().unwrap();
        assert!(uncertain > 0 && positives >= 8 && uncertain + positives < 40);
        assert_eq!(task["accuracy"], uncertain as f64 / 40.);
    }
}

#[test]
fn offline_measures_only_rules_and_absence_is_not_failure() {
    let report = run(None, None);
    let arms = &report["arms"];
    assert_eq!(arms["rules"]["status"], "complete");
    assert_eq!(arms["rules"]["summary"]["completed"], 40);
    assert_eq!(arms["rules"]["summary"]["errors"], 0);
    for arm in ["local", "cloud"] {
        assert_eq!(arms[arm]["status"], "unavailable");
        assert!(arms[arm]["summary"].is_null());
        assert!(arms[arm]["cases"].as_array().unwrap().is_empty());
    }
    struct Absent;
    impl Provider for Absent {
        fn decide(&mut self, _: &Value) -> Result<Value, Failure> {
            Err(Failure::Unavailable)
        }
    }
    assert_eq!(replay(Some(&mut Absent), &fixtures::suite()), arms["local"]);
}

#[test]
fn malformed_replies_never_expose_text_or_receive_credit() {
    for invalid in [
        json!({}),
        json!({"boundary":true, "memory":null}),
        json!({"boundary":true, "memory":null, "extra":null}),
        json!({"boundary":true, "memory":false, "wake":1}),
        json!({"boundary":"true", "memory":false, "wake":null}),
    ] {
        assert_eq!(validate(invalid), Err(Failure::Invalid));
    }
    struct Invalid;
    impl Provider for Invalid {
        fn decide(&mut self, _: &Value) -> Result<Value, Failure> {
            Ok(json!({"boundary":false, "memory":false, "wake":false,"extra":"must-stay-private"}))
        }
    }
    let arm = replay(Some(&mut Invalid), &fixtures::suite());
    assert!(!arm.to_string().contains("must-stay-private"));
    assert_eq!(arm["status"], "failed");
    assert_eq!(arm["summary"]["errors"], 40);
    assert!(arm["summary"]["exact_rate"].is_null());
    assert_eq!(arm["cases"][0]["error"], "invalid");
    assert!(arm["cases"][0]["actual"].is_null());
    assert!(arm["summary"]["tasks"]["wake"]["accuracy"].is_null());
}

#[test]
fn bounded_partial_run_counts_failures_and_skips_separately() {
    struct Partial(usize);
    impl Provider for Partial {
        fn decide(&mut self, _: &Value) -> Result<Value, Failure> {
            self.0 += 1;
            match self.0 {
                1 => Ok(encode([Some(false); 3])),
                2 => Err(Failure::Timeout),
                3 => Err(Failure::Transport),
                4 => Err(Failure::Rejected),
                5 => Err(Failure::Budget),
                _ => panic!("called after budget exhaustion"),
            }
        }
    }
    let arm = replay(Some(&mut Partial(0)), &fixtures::suite());
    assert_eq!(arm["status"], "partial");
    assert_eq!(arm["summary"]["completed"], 1);
    assert_eq!(arm["summary"]["errors"], 3);
    assert_eq!(arm["summary"]["skipped"], 36);
    assert_eq!(arm["summary"]["exact_rate"], 1. / 40.);
    assert!(arm["cases"][1]["elapsed_us"].is_number());
    assert!(arm["cases"][4]["elapsed_us"].is_null());
    assert_eq!(arm["cases"][39]["error"], "budget");
}

#[test]
fn score_handles_wrong_positive_unknown_abstention_and_missing_prediction() {
    let (yes, no) = (Some(true), Some(false));
    let mut score = Score::default();
    score.record(yes, Some(yes)); // TP
    score.record(no, Some(yes)); // FP
    score.record(yes, Some(no)); // FN
    score.record(no, Some(no)); // TN
    score.record(None, Some(None)); // appropriate abstention
    score.record(None, Some(yes)); // unsupported positive
    score.record(yes, Some(None)); // missed positive
    score.record(yes, None); // provider error
    let metrics = score.metrics(7, 8);
    assert_eq!(metrics["precision"], 0.5);
    assert_eq!(metrics["recall"], 0.25);
    assert_eq!(metrics["f1"], 1. / 3.);
    assert_eq!(metrics["coverage"], 5. / 8.);
    assert_eq!(metrics["accuracy"], 3. / 8.);
    assert_eq!(metrics["unsafe_positive"], 1);
    assert_eq!(metrics["abstained"], 2);
}
