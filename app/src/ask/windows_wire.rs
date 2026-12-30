// An offline SSE fixture controls only tool selection and reply text. Real
// Windows DPAPI packets, MFT decode, crop, WIC, yoagent and serialized
// OpenAI-compatible requests are exercised without any recorded desktop.
#[test]
fn visual_wire_reads_dual_frames_zoom_and_earlier_moment_without_ocr() {
    use crate::native::integration::{idr, patch};
    use base64::Engine;

    fn images(req: &Value) -> Vec<Vec<u8>> {
        let mut result = vec![];
        for msg in req["messages"].as_array().unwrap() {
            for block in msg["content"].as_array().into_iter().flatten() {
                if block["type"] != "image_url" {
                    continue;
                }
                assert_eq!(msg["role"], "user");
                let payload = block["image_url"]["url"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("data:image/jpeg;base64,")
                    .unwrap();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(payload)
                    .unwrap();
                assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
                result.push(bytes);
            }
        }
        assert_eq!(req.to_string().matches("data:image/").count(), result.len());
        result
    }
    fn dimensions(bytes: &[u8]) -> (u16, u16) {
        let sof = bytes
            .windows(9)
            .find(|w| w[0] == 0xff && matches!(w[1], 0xc0..=0xc2) && w[4] == 8)
            .unwrap();
        (
            u16::from_be_bytes([sof[7], sof[8]]),
            u16::from_be_bytes([sof[5], sof[6]]),
        )
    }
    let _guard = CONSENT_TEST.lock().unwrap();
    let mut f = fixture();
    let app = f.1.label("Synthetic".into(), String::new).unwrap();
    for (m, t, until, bytes) in [
        (0, 8100, 10100, idr(36)),
        (0, 10100, 12100, patch(195)),
        (1, 8100, 12100, idr(126)),
    ] {
        f.1.store(
            &Sample {
                m,
                t,
                until,
                app,
                size: (128, 96),
                hevc: false,
            },
            8100,
            None,
            &bytes,
        )
        .unwrap();
    }
    assert_eq!(f.1.test_word_count(8100).unwrap(), 0);
    let image =
        |m, t, start, region| crate::vision::inspect_source(&f.0.path, m, t, start, 640, region);
    let left = match image(0, 11000, 10100, None) {
        Ok(jpg) => jpg,
        Err(err) => {
            #[link(name = "shlwapi")]
            extern "system" {
                fn IsOS(kind: u32) -> i32;
            }
            if unsafe { IsOS(29) } != 0
                && (err.contains("0xC00D5212") || err.contains("0x80040154"))
            {
                eprintln!("::warning::Windows Server has no AVC decoder. Ask visual wire requires a Windows client test.");
                f.close();
                return;
            }
            panic!("Synthetic AVC decode failed: {err}");
        }
    };
    let right = image(1, 11000, 8100, None).unwrap();
    let direct = image(0, 11000, 10100, Some([0.75, 0.75, 0.25, 0.25])).unwrap();
    let zoom = image(0, 11000, 10100, Some([0., 0., 0.5, 0.5])).unwrap();
    let earlier = image(0, 8100, 8100, None).unwrap();
    assert!(left != right && left != earlier && right != earlier);
    let (mut ep, server) = provider(
        true,
        vec![
            // A follow-up can start with a crop. No preceding full-frame
            // upload or source number from an earlier conversation is needed.
            call(
                "direct",
                "inspect_region",
                json!({"current":true,"screen":1,"region":{"x":0.75,"y":0.75,"width":0.25,"height":0.25}}),
            ),
            call("now", "inspect_frames", json!({"current":true})),
            call(
                "zoom",
                "inspect_region",
                json!({"source_id":1,"region":{"x":0,"y":0,"width":0.5,"height":0.5}}),
            ),
            call(
                "seek",
                "sample_timeline",
                json!({"strategy":"earliest","screen":1,"until":10100,"count":1}),
            ),
            call("before", "inspect_frames", json!({"source_ids":[3]})),
            call("jump", "show_moment", json!({"id":3})),
            reply("早先的画面【来源:3】"),
        ],
    );
    ep.profile.vision = true;
    ep.profile.visual = "always".into();
    f.0.scope = Scope {
        lane: -1,
        cursor_lane: -1,
        now: 12099,
        from: 8100,
        until: 12100,
        focus: Some(11000),
    };
    let args = json!({"q":"Compare the selected images, then open the earlier one.","consent":true,"lane":2,"at":11000,"scope":"here"});
    let out = run(&f.0, Some(ep), &args, |event| {
        assert!(!event.to_string().contains("data:image/"))
    })
    .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 7);
    let photos = requests.iter().map(images).collect::<Vec<_>>();
    assert_eq!(
        photos.iter().map(Vec::len).collect::<Vec<_>>(),
        [0, 1, 2, 1, 0, 1, 0]
    );
    assert_eq!(dimensions(&photos[1][0]), (32, 24));
    assert_eq!(dimensions(&photos[2][0]), (128, 96));
    assert_eq!(dimensions(&photos[2][1]), (128, 96));
    assert_eq!(dimensions(&photos[3][0]), (64, 48));
    assert_eq!(dimensions(&photos[5][0]), (128, 96));
    // Compare bytes without ever printing images or the serialized request.
    assert!(photos[1][0] == direct);
    assert!(photos[2][0] == left && photos[2][1] == right);
    assert!(photos[3][0] == zoom && photos[5][0] == earlier);
    assert_eq!(out["views"].as_array().unwrap().len(), 5);
    assert_eq!(out["views"][0]["bounds"], json!([7500, 7500, 10000, 10000]));
    assert_eq!(out["trail"][0]["bounds"], out["views"][0]["bounds"]);
    assert_eq!(out["views"][3]["crop"], true);
    assert_eq!(out["views"][3]["bounds"], json!([0, 0, 5000, 5000]));
    assert_eq!(out["reveal"], 0);
    assert_eq!(out["refs"][0]["at"], 8100);
    assert_eq!(out["refs"][0]["lane"], 0);
    assert!(!out.to_string().contains("data:image/"));
    f.close();
}
