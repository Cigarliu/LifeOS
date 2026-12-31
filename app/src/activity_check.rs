//! Opt-in hardware QA. Only aggregate durations, counts and timings cross the
//! snapshot boundary. No application catalog, OCR payloads or video are opened.
use crate::archive::Archive;
use lifeos::Res;
use std::{
    fs,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

const WINDOW_MS: i64 = 8 * 60 * 60 * 1_000;
const PAGES: usize = 48;
const TIME: Duration = Duration::from_secs(5);
const REPORT: &str = "LifeOS-100-rc2-Activity.html";

#[derive(Default)]
struct Summary {
    covered: [i64; 2],
    overlap: i64,
    fragments: [usize; 2],
    pieces: usize,
    with_ocr: usize,
    changes: usize,
    repeats: usize,
    unknown: usize,
    scanned: usize,
    page_ms: Vec<f64>,
    elapsed_ms: f64,
    partial: bool,
}

impl Summary {
    fn state(&self) -> (i32, &'static str) {
        if self.partial {
            (3, "仅完成部分扫描")
        } else if self.pieces == 0 {
            (5, "没有可用记录")
        } else {
            (0, "扫描完成")
        }
    }

    fn html(&self) -> String {
        let (_, status) = self.state();
        let note = if self.partial {
            "已达到页数或用时上限。下列数据仅包含完整读出的页面，未读区域不能视作空白。"
        } else if self.pieces == 0 {
            "此范围内没有可用片段。请先确认录制状态，积累记录后再检查。"
        } else if self.covered.contains(&0) {
            "仅一个屏幕有记录，可检查另一屏幕的录制状态。"
        } else {
            "已检查指定范围。时间长短反映画面记录的覆盖范围，不能据此判断使用时长。"
        };
        let [first, second] = self.covered;
        let [a, b] = self.fragments;
        let overlap = self.overlap;
        let unique = first + second - overlap;
        let seconds = |ms: i64| format!("{:.3} s", ms as f64 / 1_000.);
        let latency = |p: usize| {
            let rank = (self.page_ms.len() * p).div_ceil(100);
            match rank.checked_sub(1).and_then(|i| self.page_ms.get(i)) {
                Some(ms) => format!("{ms:.3} ms"),
                None => "无样本".into(),
            }
        };
        let mut table = String::new();
        for (title, rows) in [
            (
                "屏幕覆盖",
                vec![
                    ("至少一屏有记录", seconds(unique)),
                    ("双屏同时有记录", seconds(overlap)),
                    ("主屏覆盖", seconds(first)),
                    ("副屏覆盖", seconds(second)),
                    ("主屏片段", format!("{a} 段")),
                    ("副屏片段", format!("{b} 段")),
                ],
            ),
            (
                "文字索引",
                vec![
                    ("画面片段内的采样", format!("{} 次", self.pieces)),
                    ("带文字索引的采样", format!("{} 次", self.with_ocr)),
                    ("相邻索引变化", format!("{} 次", self.changes)),
                    ("相邻索引重复", format!("{} 次", self.repeats)),
                    ("相邻索引不可比较", format!("{} 次", self.unknown)),
                ],
            ),
            (
                "只读查询",
                vec![
                    ("已读页数", format!("{} 页", self.page_ms.len())),
                    ("扫描记录数", format!("{} 条", self.scanned)),
                    ("单页耗时 P50", latency(50)),
                    ("单页耗时 P95", latency(95)),
                    ("快照查询总耗时", format!("{:.3} ms", self.elapsed_ms)),
                ],
            ),
        ] {
            table.push_str(&format!("<section><h2>{title}</h2><table>"));
            for (label, value) in rows {
                table.push_str(&format!("<tr><td>{label}</td><td>{value}</td></tr>"));
            }
            table.push_str("</table></section>");
        }
        format!(
            r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>LifeOS 活动记录检查</title>
<style>
body{{margin:3rem auto;padding:0 1.25rem;max-width:68rem;font:16px/1.65 system-ui,sans-serif;color:#193238;background:#f5f8f7}}
h1,h2,p{{margin:0 0 .75rem}}h1{{font-size:1.8rem}}h2{{font-size:1rem;color:#156c60}}
small,strong{{color:#156c60}}main{{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,19rem),1fr));gap:1rem;margin:2rem 0}}
section{{background:white;padding:1.25rem;border:1px solid #d5e3df;border-radius:.8rem}}
table{{border-collapse:collapse;width:100%;font-size:.92rem}}td{{border-top:1px solid #e7eeee;padding:.6rem 0}}
td+td{{text-align:right;font-variant-numeric:tabular-nums;font-weight:600}}footer{{font-size:.9rem;color:#466369}}
</style></head><body><small>LifeOS {} · 本机只读检查</small>
<h1>活动记录检查</h1><p><strong>{status}</strong>　{note}</p>
<p>以最新一帧的记录终点为界，向前检查最多 8 小时。双屏重叠时长只计一次。</p>
<main>{table}</main><footer>
<p>片段按屏幕和前台应用连续性划分。跨页的静止画面可能在两页分别计为采样或片段。扫描记录数包含为分页而重读的记录。</p>
<p>只在同一片段内比较相邻文字索引。索引相同不保证文字完全相同，缺失或无效的索引单列为不可比较。</p>
<p>每页最多扫描 1024 条记录、返回 256 个片段。最多 {PAGES} 页，查询预算 5 秒。仅读取本机快照，不解密文字和画面，不发送数据。</p>
</footer></body></html>"#,
            env!("CARGO_PKG_VERSION")
        )
    }
}

fn inspect(path: &Path, max_pages: usize, budget: Duration) -> Res<Summary> {
    let start = Instant::now();
    let db = Archive::cursor_snapshot(path)?;
    let mut upper = db.last_coverage()?;
    let lower = (upper - WINDOW_MS).max(0);
    let mut stats = Summary::default();
    while upper > lower {
        if stats.page_ms.len() >= max_pages.min(PAGES) {
            stats.partial = true;
            break;
        }
        let page_start = Instant::now();
        let mut expired = false;
        let page = db.activity_page(-1, lower..upper, 1024, 256, || {
            expired = start.elapsed() >= budget;
            expired
        });
        if expired {
            stats.partial = true;
            break;
        }
        let page = page?;
        stats
            .page_ms
            .push(page_start.elapsed().as_secs_f64() * 1_000.);
        stats.scanned += page.scanned;
        for segment in page.segments {
            let screen = segment.screen as usize;
            stats.covered[screen] += segment.stop - segment.start;
            stats.fragments[screen] += 1;
            // Each side has the same total overlap. Count only one.
            if screen == 0 {
                stats.overlap += segment.overlap_ms;
            }
            stats.pieces += segment.frames;
            stats.with_ocr += segment.ocr_frames;
            stats.changes += segment.changes;
            stats.repeats += segment.repeats;
            stats.unknown += segment.unknown_comparisons();
        }
        let Some(next) = page.before else { break };
        if next <= lower || next >= upper {
            return Err("活动分页未推进".into());
        }
        upper = next;
    }
    db.end_snapshot()?;
    stats.elapsed_ms = start.elapsed().as_secs_f64() * 1_000.;
    stats.page_ms.sort_unstable_by(f64::total_cmp);
    Ok(stats)
}

// Stage in the same directory and replace the directory entry rather than
// following a pre-existing output link to an unrelated file.
pub(crate) fn publish(output: &Path, html: &str) -> std::io::Result<()> {
    let temp = output.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(html.as_bytes());
    drop(file);
    result
        .and_then(|()| fs::rename(&temp, output))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
}

#[cfg(all(windows, feature = "acceptance"))]
pub fn run() -> i32 {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return 2;
    };
    let root = Path::new(&local).join("LifeOS").join("Rewind");
    if !root.is_absolute() {
        return 2;
    }
    let Ok(stats) =
        crate::storage::locate_readonly(&root).and_then(|path| inspect(&path, PAGES, TIME))
    else {
        return 2;
    };
    let Ok(exe) = std::env::current_exe() else {
        return 9;
    };
    if publish(&exe.with_file_name(REPORT), &stats.html()).is_err() {
        return 9;
    }
    stats.state().0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Sample;
    use std::path::PathBuf;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("lifeos-ledger-{tag}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    const BASE: i64 = 1_710_000_000_000;

    fn still(a: &Archive, start: i64, end: i64, app: i64) {
        let s = Sample {
            m: 1,
            t: start,
            until: end,
            app,
            size: (128, 96),
            hevc: false,
        };
        a.store(&s, start, None, b"private_fixture_pixels").unwrap();
    }

    #[test]
    fn absence_empty_snapshot_timeout_and_single_display_are_distinct() {
        let fixture = Fixture::new("states");
        let path = fixture.0.join("history.db");
        assert!(inspect(&path, PAGES, TIME).is_err());
        assert!(!path.exists());
        let a = Archive::open(&path).unwrap();
        let empty = inspect(&path, PAGES, TIME).unwrap();
        assert_eq!(empty.state().0, 5);
        assert!(empty.html().contains("无样本"));
        still(&a, BASE, BASE + WINDOW_MS + 120_000, 1);
        let partial = inspect(&path, PAGES, Duration::ZERO).unwrap();
        assert_eq!(partial.state().0, 3);
        assert!(partial.page_ms.is_empty());
        let full = inspect(&path, PAGES, TIME).unwrap();
        assert_eq!(full.state().0, 0);
        assert_eq!(full.covered, [0, WINDOW_MS]);
        assert_eq!(full.overlap, 0);
        assert!(full.html().contains("仅一个屏幕有记录"));
    }

    #[test]
    fn tiled_overlap_is_counted_once_and_archive_bytes_stay_unchanged() {
        let fixture = Fixture::new("pages");
        let path = fixture.0.join("history.db");
        {
            let mut a = Archive::open(&path).unwrap();
            let app = a.label("private_fixture_app".into(), String::new).unwrap();
            a.test_dense_frames(BASE, BASE + 2198, app).unwrap();
            still(&a, BASE, BASE + 2200, app);
            for (offset, text) in [
                (0, "private_fixture_alpha"),
                (2, "private_fixture_alpha"),
                (4, "private_fixture_beta"),
            ] {
                a.annotate(0, BASE + offset, text).unwrap();
            }
        }
        let bytes = fs::read(&path).unwrap();
        let partial = inspect(&path, 1, TIME).unwrap();
        assert_eq!(partial.state().0, 3);
        assert_eq!(partial.page_ms.len(), 1);
        assert_eq!(partial.covered, [1024; 2]);
        let full = inspect(&path, PAGES, TIME).unwrap();
        assert_eq!(full.state().0, 0);
        assert_eq!(full.page_ms.len(), 3);
        assert_eq!(full.fragments, [3, 3]);
        assert_eq!(full.covered, [2200, 2200]);
        assert_eq!(full.overlap, 2200);
        assert_eq!((full.with_ocr, full.changes, full.repeats), (3, 1, 1));
        assert_eq!(full.unknown, 1095);
        assert!(full.page_ms[2] <= full.elapsed_ms);
        let report = fixture.0.join(REPORT);
        publish(&report, &partial.html()).unwrap();
        publish(&report, &full.html()).unwrap();
        let html = fs::read_to_string(report).unwrap();
        assert!(html.contains("至少一屏有记录</td><td>2.200 s"));
        for private in [
            "private_fixture",
            "history.db",
            "1710000000000",
            "<script",
            "https://",
        ] {
            assert!(!html.contains(private));
        }
        assert!(fs::read(&path).unwrap() == bytes);
        assert!(!fs::metadata(path.with_extension("db-wal")).is_ok_and(|m| m.len() != 0));
    }
}
