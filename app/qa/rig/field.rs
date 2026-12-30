// Only linked into the temporary Linux test binary. No endpoint is inferred
// from the user's LifeOS profile. An explicit opt-in supplies a test model.
#[test]
#[ignore = "model requests may incur costs"]
fn external_synthetic_comparison() {
    fn read() -> Res<Option<Endpoint>> {
        let base = std::env::var("LIFEOS_BASE_URL").map_err(|_| "missing base")?;
        let model = std::env::var("LIFEOS_MODEL").map_err(|_| "missing model")?;
        let key = std::env::var("LIFEOS_API_KEY").unwrap_or_default();
        let mut ep = Endpoint::new(base, model, key)?;
        ep.profile.vision = false;
        Ok(Some(ep))
    }
    let runtime = std::env::var("RUNTIME_UNDER_TEST").unwrap();
    let output = std::env::var("SYNTHETIC_OUTPUT").unwrap();
    let save = |report: &Value| -> Res<()> {
        let mut report = report.clone();
        report["runtime"] = json!(runtime);
        let bytes = serde_json::to_vec_pretty(&report).map_err(|_| "report")?;
        fs::write(&output, bytes).map_err(|_| "write".into())
    };
    match std::env::var("SYNTHETIC_RUN").unwrap().as_str() {
        "quick" => {
            let mut rows = Vec::new();
            let result = exercise(read, now_ms(), &mut rows);
            let passed = rows.iter().filter(|row| row["pass"] == true).count();
            let status = if result.is_err() {
                "incomplete"
            } else if passed == QUICK_CASES {
                "pass"
            } else {
                "review"
            };
            save(&json!({"version":env!("CARGO_PKG_VERSION"),"status":status,
                "synthetic":true,"realModel":true,"planned":QUICK_CASES,"completed":rows.len(),
                "passed":passed,"cases":rows}))
            .unwrap();
            assert!(result.is_ok(), "incomplete external run");
        }
        "evaluate" => {
            let result = suite(read, 1..=200, save).unwrap();
            assert_eq!(result["cases"].as_array().map(Vec::len), Some(200));
        }
        _ => panic!("missing test selection"),
    }
}
