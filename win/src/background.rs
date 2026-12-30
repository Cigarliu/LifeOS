//! QA-only background sampler. Keep one handle to the same-session LifeOS.exe
//! next to this executable. No archive, capture or IPC is needed.
use std::fmt::Write;

#[derive(Clone, Copy)]
struct Row {
    end: f64,
    wall: f64,
    cpu_ms: f64,
    percent: f64,
    ws: f64,
    commit: f64,
}
struct Stats {
    mean: f64,
    p95: f64,
    peak: f64,
}
struct Run {
    cores: u32,
    rows: Vec<Row>,
}
impl Run {
    fn new(cores: u32) -> Self {
        Self {
            cores,
            rows: Vec::with_capacity(120),
        }
    }
    fn total(&self) -> f64 {
        self.rows.last().map_or(0., |r| r.end)
    }
    fn append(&mut self, end: f64, cpu_ms: f64, ws: f64, commit: f64) -> bool {
        let wall = end - self.total();
        if self.cores == 0
            || !(500.0..=1500.0).contains(&wall)
            || cpu_ms < 0.
            || ws < 0.
            || commit < 0.
        {
            return false;
        }
        self.rows.push(Row {
            end,
            wall,
            cpu_ms,
            percent: 100. * cpu_ms / self.cores as f64 / wall,
            ws,
            commit,
        });
        true
    }
    fn summarize(&self, field: fn(&Row) -> f64) -> Stats {
        let mut values: Vec<_> = self.rows.iter().map(field).collect();
        values.sort_unstable_by(f64::total_cmp);
        let sum = self.rows.iter().map(|r| r.wall * field(r)).sum::<f64>();
        Stats {
            mean: sum / self.total(),
            p95: values[(values.len() * 95).div_ceil(100) - 1],
            peak: values[values.len() - 1],
        }
    }
    // Piecewise constant rates attain their worst integral at a boundary.
    fn worst(&self, width: f64) -> f64 {
        let boundaries = self.rows.iter().flat_map(|r| [r.end, r.end - width]);
        std::iter::once(0.)
            .chain(boundaries)
            .filter(|&start| start >= 0. && start + width <= self.total())
            .map(|start| {
                self.rows
                    .iter()
                    .map(|r| {
                        let overlap = r.end.min(start + width) - (r.end - r.wall).max(start);
                        overlap.max(0.) * r.percent
                    })
                    .sum::<f64>()
                    / width
            })
            .fold(0., f64::max)
    }
    fn html(&self, round: i32) -> String {
        if self.rows.len() != 120 || self.total() < 120000. {
            return String::new();
        }
        let cpu = self.summarize(|r| r.percent);
        let ws = self.summarize(|r| r.ws);
        let commit = self.summarize(|r| r.commit);
        let (ten, minute) = (self.worst(10000.), self.worst(60000.));
        let mut ranked = self.rows.clone();
        ranked.sort_by(|a, b| b.percent.total_cmp(&a.percent));
        let all = ranked.iter().map(|r| r.cpu_ms).sum::<f64>();
        let top_ms = ranked[..6].iter().map(|r| r.cpu_ms).sum::<f64>();
        let above = ranked.iter().take_while(|r| r.percent > 2.).count();
        let over_ms = ranked[..above].iter().map(|r| r.cpu_ms).sum::<f64>();
        let share = |part: f64| if all > 0. { part * 100. / all } else { 0. };
        let mut out = String::new();
        if round <= 1 {
            out.push_str(r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<title>LifeOS · 后台占用实测</title>
<style>body{max-width:940px;margin:32px auto;padding:0 18px;font:15px/1.7 system-ui,'Microsoft YaHei';color:#182940;background:#f6f8fc;font-variant-numeric:tabular-nums}
h1{font-size:25px}h2,summary{font-weight:600;font-size:18px}small,p{color:#53667c}table{border-collapse:collapse;width:100%;background:white}th,td{padding:8px;border-bottom:1px solid #e3eaf2;text-align:right}th:first-child,td:first-child{text-align:left}th{background:#eaf0f7;position:sticky;top:0}svg{width:100%;background:white}text{fill:#53667c;font-size:12px}details{overflow:auto}summary{cursor:pointer}strong{color:#086f63}em,.over td:nth-child(4){color:#b14423;font-style:normal;font-weight:bold}</style>
<h1>LifeOS 0.7.1 · 后台占用实测</h1>
<p>这里只测同目录进程的资源占用。请核实每轮双屏都在记录、文字索引开启、回溯关闭。暂停或中断时的低占用不能作为验收结果。</p>"#);
        }
        if round > 0 {
            let _ = write!(out, "<h2>第 {round} 轮　/　3</h2>");
        }
        out.push_str(if cpu.mean <= 2. && minute <= 2. && cpu.p95 <= 2. {
            "<strong>CPU 达标</strong>"
        } else {
            "<em>CPU 未达标</em>"
        });
        out.push_str("　平均、最差连续 60 秒和逐秒 P95 均须 ≤ 2%。<br>");
        out.push_str(if ws.mean <= 120. {
            "<strong>工作集达标</strong>"
        } else {
            "<em>工作集未达标</em>"
        });
        let _=write!(out,"　平均工作集须 ≤ 120 MiB。<p>采样 {:.3} 秒 · {} 个逻辑处理器 · 120 次采样。仅统计同目录运行的 LifeOS.exe 本进程。</p><table><tr><th>指标<th>时间加权均值<th>P95<th>峰值",self.total()/1000.,self.cores);
        for (name, v) in [
            ("CPU (%)", cpu),
            ("工作集 (MiB)", ws),
            ("私有提交 (MiB)", commit),
        ] {
            let _ = write!(
                out,
                "<tr><td>{name}<td>{:.3}<td>{:.3}<td>{:.3}",
                v.mean, v.p95, v.peak
            );
        }
        let _=write!(out,"</table><p>最差连续 10 秒 {ten:.3}%　最差连续 60 秒 {minute:.3}%　单次超过 2% 的样本 {above} / 120（{:.3}%）</p><p>CPU 占用最高的 6 个样本消耗了进程 CPU 时间的 {:.3}%，超过 2% 的样本消耗了 {:.3}%。两组样本可能重叠。</p>",above as f64*100./120.,share(top_ms),share(over_ms));
        let top = 3f64.max(
            self.rows
                .iter()
                .map(|r| r.percent)
                .fold(0., f64::max)
                .ceil(),
        );
        let y = |p: f64| 177. - 153. * p / top;
        let _ = write!(
            out,
            r#"<svg viewBox="0 0 860 211" role="img" aria-label="每秒 CPU 占用，橙色虚线为百分之二">
<text x="8" y="25">{top:.0}%</text><text x='8' y='181'>0%</text><path stroke='#dae4f1' d='M50 18 V177 H830' fill='none'/><path stroke='#c86531' stroke-dasharray='5,4' d='M50 {:.3} H830'/><text x='8' y='{:.3}'>2%</text><polyline fill='none' stroke='#205fc0' stroke-width='2' points='"#,
            y(2.),
            y(2.) + 4.
        );
        for r in &self.rows {
            let _ = write!(
                out,
                "{:.3},{:.3} ",
                50. + 780. * r.end / self.total(),
                y(r.percent)
            );
        }
        out.push_str("'/>");
        for i in 0..=4 {
            let _ = write!(
                out,
                "<text text-anchor='middle' x='{}' y='201'>{} s</text>",
                50 + i * 195,
                30 * i
            );
        }
        out.push_str("</svg><p>每秒读取累计内核及用户 CPU 时间，按实际墙钟间隔和全部逻辑处理器归一化。滚动窗口按各段重叠时长加权，P95 按样本排序取值。橙线为 2%，单次峰值不单独决定达标与否。</p><p>请保持正常记录，不要打开回溯。此工具无法判断录制状态，未截图、未打开历史库、不联网。私有提交与工作集不能相加。</p><details><summary>逐秒数据（120 个样本）</summary><table><tr><th>累计秒<th>间隔 ms<th>CPU ms<th>CPU %<th>工作集 MiB<th>私有提交 MiB");
        for r in &self.rows {
            out.push_str(if r.percent > 2. {
                "<tr class=over>"
            } else {
                "<tr>"
            });
            let _ = write!(
                out,
                "<td>{:.3}<td>{:.3}<td>{:.3}<td>{:.3}<td>{:.3}<td>{:.3}",
                r.end / 1000.,
                r.wall,
                r.cpu_ms,
                r.percent,
                r.ws,
                r.commit
            );
        }
        out.push_str("</table></details>");
        if round == 0 || round == 3 {
            out.push_str("</html>");
        }
        out
    }
}

#[cfg(windows)]
pub(crate) mod native {
    use super::Run;
    use std::{
        ffi::OsString,
        fs::{self, OpenOptions},
        io::Write,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
        },
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };
    use windows::{
        core::{Owned, PCWSTR, PWSTR},
        Win32::{
            Foundation::*,
            Globalization::{CompareStringOrdinal, CSTR_EQUAL},
            Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
            System::{
                Diagnostics::ToolHelp::*, LibraryLoader::GetModuleFileNameW, ProcessStatus::*,
                RemoteDesktop::ProcessIdToSessionId, Threading::*,
            },
        },
    };
    pub fn folder() -> Option<PathBuf> {
        let mut image = vec![0; 32768];
        let n = unsafe { GetModuleFileNameW(None, &mut image) } as usize;
        if n == 0 || n >= image.len() {
            return None;
        }
        Path::new(&OsString::from_wide(&image[..n]))
            .parent()
            .map(Path::to_path_buf)
    }
    pub fn same_file(a: &Path, b: &Path) -> bool {
        let wide = |p: &Path| p.as_os_str().encode_wide().collect::<Vec<_>>();
        unsafe { CompareStringOrdinal(&wide(a), &wide(b), true) == CSTR_EQUAL }
    }
    pub fn processes(mut visit: impl FnMut(&PROCESSENTRY32W) -> bool) -> bool {
        unsafe {
            let Ok(handle) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return false;
            };
            let snap = Owned::new(handle);
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(*snap, &mut entry).is_err() {
                return false;
            }
            while visit(&entry) && Process32NextW(*snap, &mut entry).is_ok() {}
            true
        }
    }
    unsafe fn locate(file: &Path) -> Result<Owned<HANDLE>, i32> {
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session).map_err(|_| 12)?;
        let mut found = None;
        let mut duplicate = false;
        let ok = processes(|e| {
            let end = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            let mut s = 0;
            let id = e.th32ProcessID;
            if !same_file(
                Path::new(&OsString::from_wide(&e.szExeFile[..end])),
                Path::new("LifeOS.exe"),
            ) || ProcessIdToSessionId(id, &mut s).is_err()
                || s != session
            {
                return true;
            }
            let Ok(h) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                id,
            ) else {
                return true;
            };
            let h = Owned::new(h);
            if GetProcessId(*h) != id {
                return true;
            }
            let mut path = vec![0; 32768];
            let mut n = path.len() as u32;
            if QueryFullProcessImageNameW(
                *h,
                PROCESS_NAME_FORMAT(0),
                PWSTR(path.as_mut_ptr()),
                &mut n,
            )
            .is_err()
            {
                return true;
            }
            if !same_file(file, Path::new(&OsString::from_wide(&path[..n as usize])))
                || WaitForSingleObject(*h, 0) != WAIT_TIMEOUT
            {
                return true;
            }
            if found.is_some() {
                duplicate = true;
                return false;
            }
            found = Some(h);
            true
        });
        if !ok {
            return Err(12);
        }
        if duplicate {
            return Err(11);
        }
        found.ok_or(10)
    }
    pub fn ticks(h: HANDLE) -> Option<u64> {
        let mut t = [FILETIME::default(); 4];
        unsafe {
            GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]).ok()?;
        }
        let raw = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        Some(raw(t[2]) + raw(t[3]))
    }
    pub fn memory(h: HANDLE) -> Option<PROCESS_MEMORY_COUNTERS_EX> {
        let mut m = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        unsafe {
            GetProcessMemoryInfo(h, std::ptr::from_mut(&mut m).cast(), m.cb).ok()?;
        }
        Some(m)
    }
    fn save(folder: &Path, report: &str, office: bool) -> bool {
        if report.is_empty() {
            return false;
        }
        let name = if office {
            "LifeOS-071-office.html"
        } else {
            "LifeOS-071-background.html"
        };
        let target = folder.join(name);
        let temp = folder.join(format!("{name}.tmp-{}", std::process::id()));
        let Ok(mut file) = OpenOptions::new()
            .write(true)
            .share_mode(0)
            .create_new(true)
            .open(&temp)
        else {
            return false;
        };
        let ok = file.write_all(report.as_bytes()).is_ok();
        drop(file);
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if ok
            && unsafe {
                MoveFileExW(
                    PCWSTR(wide(&temp).as_ptr()),
                    PCWSTR(wide(&target).as_ptr()),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            }
            .is_ok()
        {
            return true;
        }
        let _ = fs::remove_file(temp);
        false
    }
    pub unsafe fn measure(office: bool) -> Result<(), i32> {
        let folder = folder().ok_or(12)?;
        let h = locate(&folder.join("LifeOS.exe"))?;
        let mut report = String::new();
        for round in 1..=if office { 3 } else { 1 } {
            let mut data = Run::new(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS));
            if data.cores == 0 {
                return Err(12);
            }
            let mut prior = ticks(*h).ok_or(12)?;
            let start = Instant::now();
            for i in 1..=120 {
                let due = start + Duration::from_secs(i);
                while Instant::now() < due {
                    let ms = due.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.;
                    match WaitForSingleObject(*h, ms.ceil().max(1.) as u32) {
                        WAIT_TIMEOUT => (),
                        WAIT_OBJECT_0 => return Err(13),
                        _ => return Err(12),
                    }
                }
                let now = ticks(*h).ok_or(12)?;
                if now < prior {
                    return Err(12);
                }
                let end = start.elapsed().as_secs_f64() * 1000.;
                let mem = memory(*h).ok_or(12)?;
                if WaitForSingleObject(*h, 0) != WAIT_TIMEOUT {
                    return Err(13);
                }
                if GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) != data.cores
                    || !data.append(
                        end,
                        (now - prior) as f64 / 10000.,
                        mem.WorkingSetSize as f64 / 1048576.,
                        mem.PrivateUsage as f64 / 1048576.,
                    )
                {
                    return Err(14);
                }
                prior = now;
            }
            let html = data.html(if office { round } else { 0 });
            if html.is_empty() {
                return Err(14);
            }
            report.push_str(&html);
        }
        if save(&folder, &report, office) {
            Ok(())
        } else {
            Err(15)
        }
    }
}
#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn benchmark_office() -> i32 {
    std::panic::catch_unwind(|| native::measure(true).err().unwrap_or(0)).unwrap_or(16)
}
#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn benchmark_background() -> i32 {
    std::panic::catch_unwind(|| native::measure(false).err().unwrap_or(0)).unwrap_or(16)
}

fn self_test() -> i32 {
    let [mut a, mut b, mut c, mut spikes, mut idle, mut boundary] =
        std::array::from_fn(|_| Run::new(8));
    if a.append(0., 0., 0., 0.) || a.append(2000., 100., 0., 0.) || !a.html(0).is_empty() {
        return 1;
    }
    for i in 1..=120 {
        let t = i as f64 * 1000.;
        if !a.append(t, if i > 70 && i <= 80 { 960. } else { 40. }, 122., 304.)
            || !b.append(t, 160., 120., 220.)
            || !spikes.append(t, if i <= 7 { 240. } else { 0. }, 100., 200.)
            || !boundary.append(t, if i <= 6 { 240. } else { 0. }, 100., 200.)
            || !idle.append(t, 0., 120.1, 200.)
        {
            return 2;
        }
        let end = t + if i % 2 != 0 { 100. } else { 0. };
        if !c.append(end, (end - c.total()) * 0.08, 12., 30.) {
            return 3;
        }
    }
    let v = a.summarize(|r| r.percent);
    let near = |x: f64, y: f64| (x - y).abs() < 1e-7;
    if !near(v.mean, 175. / 120.)
        || v.peak != 12.
        || v.p95 != 12.
        || !near(a.worst(10000.), 12.)
        || !near(a.worst(60000.), 145. / 60.)
        || !near(c.worst(10000.), 1.)
        || !near(c.worst(60000.), 1.)
    {
        return 4;
    }
    let triple = b.html(1) + &a.html(2) + &c.html(3);
    if !triple.contains("第 3 轮")
        || !triple.contains("CPU 未达标")
        || triple.find("</html>") != Some(triple.len() - 7)
        || triple.matches("<!doctype").count() != 1
    {
        return 8;
    }
    let result = a.html(0);
    if !result.contains("CPU 未达标")
        || !result.contains("10 / 120")
        || !b.html(0).contains("CPU 达标")
        || !result.contains("<polyline")
    {
        return 5;
    }
    if spikes.worst(60000.) > 2.
        || !spikes.html(0).contains("CPU 未达标")
        || !spikes.html(0).contains("工作集达标")
        || !spikes.html(0).contains("85.714%")
        || !spikes.html(0).contains("消耗了 100.000%")
        || !boundary.html(0).contains("CPU 达标")
        || !b.html(0).contains("工作集达标")
        || !idle.html(0).contains("工作集未达标")
        || !idle.html(0).contains("CPU 达标")
        || !idle.html(0).contains("CPU 时间的 0.000%")
    {
        return 7;
    }
    #[cfg(windows)]
    {
        let file = std::path::Path::new(r"C:\apps\LifeOS.exe");
        if !native::same_file(file, std::path::Path::new(r"c:\APPS\lifeos.exe"))
            || native::same_file(file, std::path::Path::new(r"C:\other\LifeOS.exe"))
        {
            return 6;
        }
    }
    0
}
#[no_mangle]
pub extern "C" fn benchmark_background_test() -> i32 {
    std::panic::catch_unwind(self_test).unwrap_or(16)
}
#[test]
fn background_acceptance_boundaries() {
    assert_eq!(benchmark_background_test(), 0);
}
