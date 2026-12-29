use crate::{metrics as m, Res, N};
use serde_json::{json, Value};
pub fn html(data: &Value) -> String {
    include_str!("report.html").replace("__REPORT__", &data.to_string().replace('<', "\\u003c"))
}

pub fn summarize(r: &mut Value, prev: &[Value]) -> Res<()> {
    let id = r["id"].as_str().ok_or("缺少组号")?.to_owned();
    let ref_row = prev.first().filter(|v| v["status"] == "ok");
    let a = prev.get(1).filter(|v| v["status"] == "ok");
    let cold = matches!(id.as_str(), "D" | "G" | "H");
    let external = matches!(id.as_str(), "G" | "H");
    let parent = if cold {
        Some(a.ok_or("缺少 HEVC 基准")?)
    } else {
        ref_row
    };
    if r["frames"] != 2 * N || r["images"].as_array().map(Vec::len) != Some(6) {
        return Err("帧数或图像证据不足".into());
    }
    let mut quality = [0.; 4];
    let mut seeks = vec![];
    let mut decode = 0.;
    let mut p = vec![];
    let mut bytes = 0;
    for (i, lane) in r["lanes"]
        .as_array()
        .filter(|l| l.len() == 2)
        .ok_or("轨道数错误")?
        .iter()
        .enumerate()
    {
        if let Some(reference) = ref_row {
            if reference["lanes"][i]["fixture"] != lane["fixture"] {
                return Err("源图不一致，拒绝比较".into());
            }
        }
        if let Some(orig) = parent {
            if lane["input"] != orig["lanes"][i]["output"] {
                return Err("转码输入与基准解码结果不一致".into());
            }
        }
        for f in lane["quality"]
            .as_array()
            .filter(|v| v.len() == N)
            .ok_or("画质数据不全")?
        {
            for (j, x) in quality.iter_mut().enumerate() {
                *x += f[j].as_f64().ok_or("缺少画质值")? / (2 * N) as f64;
            }
        }
        if id == "R" {
            continue;
        }
        bytes += lane["bytes"].as_u64().filter(|n| *n > 0).ok_or("空码流")?;
        decode += lane["dec"]
            .as_f64()
            .filter(|v| *v > 0.)
            .ok_or("解码时长无效")?;
        if !external {
            if !r["seekError"].is_string() {
                for v in lane["seeks"]
                    .as_array()
                    .filter(|s| s.len() == 10)
                    .ok_or("定位未完成")?
                {
                    seeks.push(v.as_f64().ok_or("缺少定位值")?)
                }
            }
            let times = lane["times"]
                .as_array()
                .filter(|t| t.len() == N)
                .ok_or("解码时间不完整")?;
            let mut last = 0.;
            for t in times {
                let stamp = t.as_f64().filter(|x| *x >= last).ok_or("时间逆序")?;
                p.push(stamp - last);
                last = stamp;
            }
        }
    }
    if r["bytes"] != bytes {
        return Err("视频载荷不一致".into());
    }
    let scores = m::scores(
        r["samples"].as_array().ok_or("无 OCR")?,
        parent.and_then(|v| v["samples"].as_array().map(Vec::as_slice)),
    )?;
    r["ocr"] = scores;
    r["quality"] = json!(quality);
    if id == "R" {
        return Ok(());
    }
    let mut gates = vec![];
    if r["compat"] == true {
        gates.push("兼容模式，性能不可直接比较")
    }
    if r["shutdownError"].is_string() {
        gates.push("退出异常，保留已校验数据")
    }
    if cold
        && a.is_some_and(|a| {
            a["compat"] == true || a["shutdownError"].is_string() || a["seekError"].is_string()
        })
    {
        gates.push("A 组存在异常，须复测")
    }
    if cold {
        if let Some(base) = ref_row {
            let overall = m::scores(
                r["samples"].as_array().unwrap(),
                base["samples"].as_array().map(Vec::as_slice),
            )?;
            r["totalLost"] = overall["lost"].clone();
            let delta = overall["cer"].as_f64().unwrap() - base["ocr"]["cer"].as_f64().unwrap();
            r["totalDelta"] = json!(delta);
            if overall["lost"] != 0 || delta > 0.2 + 1e-9 {
                gates.push("从源图到归档的累计文字损失超标")
            }
        }
    }
    if let Some(b) = a {
        let base = b["samples"].as_array().ok_or("无 A 组 OCR")?;
        let trial = r["samples"].as_array().ok_or("无对照 OCR")?;
        let comparable = m::scores(trial, Some(base))?;
        let lost = comparable["lost"].as_u64().unwrap();
        let gained =
            comparable["keys"].as_u64().unwrap() + lost - b["ocr"]["keys"].as_u64().unwrap();
        let same_rows = trial
            .iter()
            .zip(base)
            .map(|(left, right)| (0..6).filter(|&j| left[j] == right[j]).count())
            .sum::<usize>();
        let mut gains = vec![];
        for (lane, orig) in r["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .zip(b["lanes"].as_array().unwrap())
        {
            gains.push(
                100. * (1. - lane["bytes"].as_f64().unwrap() / orig["bytes"].as_f64().unwrap()),
            );
        }
        r["againstA"] =
            json!({"lost":lost,"restored":gained,"sameRows":same_rows,"gainByTrack":gains});
        let gain = 100. * (1. - bytes as f64 / b["bytes"].as_f64().unwrap());
        r["gain"] = json!(gain);
        if cold && gain < 30. {
            gates.push("冷转码节省不足 30%")
        }
        if r["gpu"] != b["gpu"] {
            gates.push("设备变化")
        }
    }
    if let Some(orig) = parent {
        let delta = r["ocr"]["cer"].as_f64().unwrap() - orig["ocr"]["cer"].as_f64().unwrap();
        r["delta"] = json!(delta);
        if delta > 0.2 + 1e-9 {
            gates.push("中文 CER 增幅超过 0.2 个百分点")
        }
        if r["ocr"]["lost"] != 0 {
            gates.push("新增关键字段错误")
        }
        if orig["ocr"]["chars"].as_u64().unwrap() <= orig["ocr"]["errors"].as_u64().unwrap()
            || orig["ocr"]["keys"] == 0
        {
            gates.push("基准 OCR 无有效识别")
        }
    } else {
        gates.push("缺少文字基准")
    }
    if ref_row.is_none() {
        gates.push("缺少原图基准")
    }
    if id != "A" && a.is_none() {
        gates.push("缺少 A 组")
    }
    if !external {
        let fps = (N * 2) as f64 * 1000. / decode;

        r["fps"] = json!(fps);

        r["gap"] = json!(m::p95(&p));
        if r["seekError"].is_string() {
            gates.push("独立定位未完成")
        } else {
            let seek = m::p95(&seeks);
            r["seek"] = json!(seek);
            if seek > 200. {
                gates.push("定位 P95 超过 200 ms")
            }
        }
        if fps < 60. {
            gates.push("解码吞吐低于双屏 60× 所需的 60 帧/秒")
        }
    }
    r["gates"] = json!(gates);
    Ok(())
}
#[test]
fn escape_data() {
    let h = html(&json!({"error":"</script><script>alert(1)"}));
    assert_eq!(h.matches("</script>").count(), 2);
    assert!(!h.contains("__REPORT__"));
    assert!(!h.contains("<script>alert"));
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(id: char, kb: u64) -> Value {
        let mut lane = json!({"fixture":"src","input":"src","output":"src","quality":vec![[43.,0.999,42.,0.998];N]});
        if id != 'R' {
            lane["bytes"] = json!(kb * 1024);
            lane["dec"] = json!(200.);
            lane["times"] = json!((1..=N).map(|i| i * 6).collect::<Vec<_>>());
            lane["seeks"] = json!(vec![70; 10]);
        }
        json!({"id":id,"status":"ok","lanes":[lane,lane],"frames":60,"bytes":kb*2048,"samples":(0..60).map(|i|m::truth(i/N,i%N)).collect::<Vec<_>>(),"images":vec!["";6]})
    }
    #[test]
    fn lost_seek_not_lost_baseline() {
        let mut a = sample('A', 100);
        a["seekError"] = json!("crash");
        a["compat"] = json!(true);
        for lane in a["lanes"].as_array_mut().unwrap() {
            lane.as_object_mut().unwrap().remove("seeks");
        }
        let mut prev = vec![sample('R', 0)];
        summarize(&mut prev[0], &[]).unwrap();
        summarize(&mut a, &prev).unwrap();
        assert!(a["seek"].is_null());
        assert_eq!(a["gates"].as_array().unwrap().len(), 2);
        prev.push(a);
        let mut d = sample('D', 65);
        summarize(&mut d, &prev).unwrap();
        assert_eq!(d["gain"], 35.0);
        assert_eq!(d["gates"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn net_accuracy_does_not_hide_regressions_against_a() {
        let mut r = sample('R', 0);
        summarize(&mut r, &[]).unwrap();
        let mut prev = vec![r];
        let mut a = sample('A', 100);
        a["samples"][1][3] = json!("A1titude=128.65");
        summarize(&mut a, &prev).unwrap();
        prev.push(a);
        let mut f = sample('F', 75);
        f["lanes"][0]["bytes"] = json!(102400);
        f["lanes"][1]["bytes"] = json!(51200);
        f["samples"] = prev[1]["samples"].clone();
        summarize(&mut f, &prev).unwrap();
        assert_eq!(f["ocr"]["lost"], 1);
        assert_eq!(
            f["againstA"],
            json!({"lost":0,"restored":0,"sameRows":360,"gainByTrack":[0.,50.]})
        );
        let mut c = sample('C', 70);
        c["samples"][3][1] = json!("wrong");
        summarize(&mut c, &prev).unwrap();
        assert_eq!(c["ocr"]["keys"], prev[1]["ocr"]["keys"]);
        assert_eq!(c["againstA"]["sameRows"], 358);
        assert_eq!(c["againstA"]["restored"], 1);
        assert_eq!(c["againstA"]["lost"], 1);
    }
    #[test]
    fn no_passing_missing_evidence_or_hiding_prior_loss() {
        let mut prev = vec![];
        let mut r = sample('R', 0);
        summarize(&mut r, &prev).unwrap();
        prev.push(r);
        let mut a = sample('A', 100);
        a["samples"][1][1] = json!("DXGI_ERROR_ACCESS_L0ST");
        summarize(&mut a, &prev).unwrap();
        assert_eq!(a["ocr"]["lost"], 1);
        prev.push(a);
        let mut d = sample('D', 69);
        d["samples"][1][1] = prev[1]["samples"][1][1].clone();
        summarize(&mut d, &prev).unwrap();
        assert_eq!(d["ocr"]["lost"], 0);
        assert_eq!(d["totalLost"], 1);
        assert_eq!(d["gates"].as_array().unwrap().len(), 1);
        let mut good = sample('D', 70);
        summarize(&mut good, &prev).unwrap();
        assert_eq!(good["gates"], json!([]));
        good["lanes"][1]["input"] = json!("wrong");
        assert!(summarize(&mut good, &prev).is_err());
        let mut bad = sample('D', 71);
        bad["lanes"][0]["seeks"] = json!(vec![250; 10]);
        summarize(&mut bad, &prev).unwrap();
        assert_eq!(bad["gates"].as_array().unwrap().len(), 2);
        bad["lanes"][0]["seeks"] = json!([]);
        assert!(summarize(&mut bad, &prev).is_err());
    }
}
