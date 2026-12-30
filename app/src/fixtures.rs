use lifeos::Res;
pub(crate) fn stress_packets(lane: usize) -> Res<Vec<&'static [u8]>> {
    let (bytes, count): (&[u8], usize) = match lane {
        0 => (include_bytes!("../qa/samples/left.avc"), 13),
        1 => (include_bytes!("../qa/samples/right.avc"), 11),
        _ => return Err("无效测试屏幕".into()),
    };
    let mut offsets = bytes
        .windows(5)
        .enumerate()
        .filter_map(|(i, n)| (n == [0, 0, 0, 1, 9]).then_some(i))
        .collect::<Vec<_>>();
    if offsets.len() != count || offsets[0] != 0 {
        return Err("测试视频分帧失败".into());
    }
    offsets.push(bytes.len());
    let packets: Vec<_> = offsets.windows(2).map(|p| &bytes[p[0]..p[1]]).collect();
    if packets
        .iter()
        .enumerate()
        .any(|(i, p)| lifeos::is_idr(p, false) != (i == 0))
    {
        return Err("测试视频关键帧位置错误".into());
    }
    Ok(packets)
}

// Old visual QA fixtures use the former positional wire format. They enter
// the same typed reducer as real searches but are absent from production.
pub fn search_page(j: &serde_json::Value) -> lifeos_core::search::Page {
    use lifeos_core::search::*;
    Page {
        next: serde_json::from_value(j["next"].clone()).ok(),
        rows: j["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| Hit {
                lane: v[0].as_i64().unwrap_or(-1),
                at: v[1].as_i64().unwrap_or(-1),
                thumbnail: v[3].as_i64().unwrap_or(-1),
                text: v[2].as_str().unwrap_or_default().into(),
                boxes: serde_json::from_value(v[4].clone()).unwrap_or_default(),
                line: v[5].as_str().unwrap_or_default().into(),
                count: v[6].as_u64().unwrap_or(1) as usize,
                oldest: v[7].as_i64().unwrap_or_default(),
                app: v[8].as_str().unwrap_or_default().into(),
            })
            .collect(),
    }
}
