//! Periodic resident diagnostics and the opt-in lab report. Observation
//! formatting is kept off the per-packet path.
use super::{pct, Capture, Session, Telemetry};
use serde_json::{json, Value};

impl<M: Capture + Telemetry> Session<M> {
    pub(super) fn measure(&self, diag: &mut Value) {
        let report = |m: Option<[f64; 2]>| {
            m.map(|[ws, private]| format!("{ws:.1}/{private:.1}"))
                .unwrap_or_else(|| "未采样".into())
        };
        diag["采集内存"] = json!(format!(
            "进程工作集/私有提交 MiB · 采集前 {} · 初始化后 {} · 末次采样 {}",
            report(self.memory[0]),
            report(self.memory[1]),
            report(M::footprint())
        ));
        // Encoder requests and confirmed readback can change during a live
        // adaptive switch or a device restart. Report the current session.
        for (index, lane) in self.streams.iter().enumerate() {
            diag[format!("屏幕 {}", index + 1)] = json!(format!(
                "{} × {} · {}",
                lane.size.0,
                lane.size.1,
                M::encoder_name(&lane.codec)
            ));
        }
        diag["HEVC 自适应"] = json!(self
            .streams
            .iter()
            .enumerate()
            .map(|(index, s)| {
                let a = &s.adaptive;
                let state = if a.blocked {
                    "已回退"
                } else if !a.enabled {
                    "关闭"
                } else {
                    "在线"
                };
                format!(
                    "屏 {} {} · 目标 Q{} / 切换 {} 次 / 目标 Q70 提交 {} 帧",
                    index + 1,
                    state,
                    a.quality,
                    a.switches,
                    a.at_motion
                )
            })
            .collect::<Vec<_>>()
            .join("　"));
        let (stored, pending) = self.counts();
        diag["采集核对"] = json!(format!(
            "{} 轮 × {} 屏 · 提交 {} · 入库 {stored} · 待写 {pending} · 复用 {} · 最大晚到 {:.0} ms",
            self.samples, self.displays(), self.submitted, self.reused, self.lag
        ));
        let secs = M::instant()
            .saturating_duration_since(self.start)
            .as_secs_f64();
        let cpu = (M::cpu() - self.cpu) / secs.max(0.01) / 10. / self.processors as f64;
        let mb = self
            .streams
            .iter()
            .map(|s| s.stored.video_bytes)
            .sum::<u64>() as f64
            / 1048576.;
        diag["本段视频净量"] = json!(if secs >= 60.0 {
            format!("{mb:.2} MiB · 折算 {:.1} MiB/h", mb * 3600. / secs)
        } else {
            format!("{mb:.2} MiB")
        });
        diag["本段时长"] = json!(format!("{secs:.0} s"));
        if let (Some(short), Some(long), Some(p95)) = (
            self.budget.mean(10),
            self.budget.mean(60),
            self.budget.p95(),
        ) {
            let peak = self.budget.peak;
            let deferred = self.budget.deferred;
            diag["后台 CPU"]=json!(format!("近 10 / 60 秒 {short:.2}% / {long:.2}% · 秒样本 P95 {p95:.2}% · 本段峰值 {peak:.2}% · OCR 延后 {deferred} 次"));
            let [tick, read, diag_ms] = self.stages;
            diag["采集线程累计 CPU"] = json!(format!(
                "取帧与提交 {tick} ms · 文字回读 {read} ms · 诊断 {diag_ms} ms"
            ));
        }
        if secs >= 2. && self.cpu >= 0. && cpu >= 0. {
            diag["本段平均 CPU"] = json!(format!("{cpu:.3}%"))
        }
        let mib = |value: f64| {
            if value >= 0. {
                format!("{value:.1} MiB")
            } else {
                "未采样".to_owned()
            }
        };
        diag["工作集 / 显存峰值"] = json!(format!("{} / {}", mib(self.peak[0]), mib(self.peak[1])));
        diag["编码引擎采样峰值"] = if self.peak[4] >= 0. {
            json!(format!("{:.2}%", self.peak[4]))
        } else {
            json!("仅在「双屏采集对比」中采样")
        };
        diag["提交 / 复用"] = json!(format!("{} / {} 帧", self.submitted, self.reused));
        diag["采样提交 P95"] = json!(if self.latencies.is_empty() {
            "尚无完整采样".to_owned()
        } else {
            format!(
                "{:.2} ms · {} 次",
                pct(&self.latencies),
                self.latencies.len()
            )
        });
    }
    pub fn metrics(&self) -> Value {
        let millis = M::instant()
            .saturating_duration_since(self.start)
            .as_secs_f64()
            * 1000.;
        let cpu = (M::cpu() - self.cpu) * 100. / millis.max(1.) / self.processors as f64;
        let lanes = (0..self.streams.len())
            .map(|i| M::stats(&self.desktop, i))
            .collect::<Vec<_>>();
        let bytes = self
            .streams
            .iter()
            .map(|s| s.stored.video_bytes)
            .sum::<u64>();
        let (watts, n) = self.battery;
        let [signals, timers] = M::waits(&self.desktop);
        let paths = self
            .streams
            .iter()
            .map(|s| M::encoder_name(&s.codec))
            .collect::<Vec<_>>();
        json!({"path":M::path(&self.desktop),"size":M::sizes(&self.desktop),"hevc":self.streams[0].hevc,
            "ms":millis,"cpu":(self.cpu>=0.&&cpu>=0.).then_some(cpu),"loops":self.cycles,
            "signals":signals-self.warm[0],"timers":timers-self.warm[1],"encoders":paths,"encoderDetails":self.streams.iter().map(|s|M::encoder_details(&s.codec)).collect::<Vec<_>>(),"samples":self.samples,"sent":self.submitted,"reuse":self.reused,
            "committed":self.counts().0,"peakCpu":self.budget.p95().map(|_|self.budget.peak),
            "bytes":bytes,"peaks":self.peak,"copy":M::copy_peak(&self.device),"lanes":lanes,
            "p95":pct(&self.latencies),"age":(!self.ages.is_empty()).then(||pct(&self.ages)),
            "pairExtensions":self.pair_extensions,"lag":self.lag,"skew":self.skew,"watts":(n>0).then(||watts/n as f64)})
    }
}
