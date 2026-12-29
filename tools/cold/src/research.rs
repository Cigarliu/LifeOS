//! Optional out-of-process research only. The caller must supply synthetic frames.
//! No PATH search, shell, downloads, original archives or fallback codecs.
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Measurement = (Vec<Vec<u8>>, u64, f64, f64, String);

struct Temp(PathBuf);

impl Temp {
    fn new() -> Result<Self, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = env::temp_dir().join(format!("LifeOS-lab-{}-{stamp}", std::process::id()));
        // Never take ownership of, or remove, a pre-existing directory.
        fs::create_dir(&dir).map_err(disk)?;
        Ok(Self(dir))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn disk(e: io::Error) -> String {
    format!("研究组临时文件读写失败 ({e})")
}

fn configured(key: &str, executable: bool) -> Result<PathBuf, String> {
    let path = env::var_os(key).map(PathBuf::from).unwrap_or_default();
    if path.as_os_str().is_empty() {
        return Err(format!("SKIP: 未通过 {key} 启用研究组，详见 research.md"));
    }
    if !path.is_absolute() || path.to_string_lossy().starts_with(['\\', '/']) && cfg!(windows) {
        return Err(format!("{key} 需要本地绝对路径"));
    }
    if executable {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(format!("{key} 需要指定 .exe 文件"));
        }
        if !path.is_file() {
            return Err(format!("SKIP: 缺少 {key} 指定的程序"));
        }
    } else if !path.is_dir() {
        return Err(format!("SKIP: 缺少 {key} 指定的模型目录"));
    }
    Ok(path)
}

// Do not relay paths, model logs or machine-specific diagnostics to shareable HTML.
// The tool output stays in the local console. Limit each process independently.
fn timed(mut cmd: Command, dir: &Path, stage: &str, limit: Duration) -> Result<f64, String> {
    let begin = Instant::now();
    let mut child = cmd
        .current_dir(dir)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("{stage} 启动失败 ({e})"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return Ok(begin.elapsed().as_secs_f64() * 1000.)
            }
            Ok(Some(status)) => return Err(format!("{stage} 失败 ({status})，请查看本地控制台")),
            Ok(None) if begin.elapsed() < limit => thread::sleep(Duration::from_millis(10)),
            state => {
                let reason = match state {
                    Ok(_) => format!("超时 ({} s)", limit.as_secs()),
                    Err(e) => format!("进程状态读取失败 ({e})"),
                };
                child
                    .kill()
                    .map_err(|e| format!("{stage} {reason}，停止进程失败 ({e})"))?;
                // TerminateProcess is asynchronous on Windows. Bound cleanup too.
                let stop = Instant::now();
                while matches!(child.try_wait(), Ok(None))
                    && stop.elapsed() < Duration::from_secs(3)
                {
                    thread::sleep(Duration::from_millis(10));
                }
                return Err(format!("{stage} {reason}"));
            }
        }
    }
}

fn write_source(
    mut file: impl Write,
    frames: &[Vec<u8>],
    y: usize,
    planar: bool,
) -> io::Result<()> {
    if !planar {
        for f in frames {
            file.write_all(f)?;
        }
        return file.flush();
    }
    let mut chroma = vec![0; y / 2];
    let (u, v) = chroma.split_at_mut(y / 4);
    for f in frames {
        file.write_all(&f[..y])?;
        for (i, p) in f[y..].chunks_exact(2).enumerate() {
            u[i] = p[0];
            v[i] = p[1];
        }
        file.write_all(u)?;
        file.write_all(v)?;
    }
    file.flush()
}

// vvdecapp writes planar 10-bit little-endian when VVenC uses internal depth 10.
// Preserve video-range levels. Round to the nearest 8-bit code and saturate.
fn nv12(raw: &[u8], y: usize) -> Result<Vec<u8>, String> {
    let mut frame = vec![0; y + y / 2];
    for (i, p) in raw.chunks_exact(2).enumerate() {
        let sample = u16::from_le_bytes([p[0], p[1]]);
        if sample > 1023 {
            return Err("VVdeC 返回了非 10 位样本".into());
        }
        let j = if i < y {
            i
        } else if i < y + y / 4 {
            y + 2 * (i - y)
        } else {
            y + 2 * (i - y - y / 4) + 1
        };
        frame[j] = ((sample + 2) >> 2).min(255) as u8;
    }
    Ok(frame)
}

fn read_frames(path: &Path, y: usize, n: usize, vvc: bool) -> Result<Vec<Vec<u8>>, String> {
    let bytes = (y + y / 2) * if vvc { 2 } else { 1 };
    let mut file = File::open(path).map_err(disk)?;
    let len = file.metadata().map_err(disk)?.len();
    if len != (bytes * n) as u64 {
        return Err(format!("解码长度不符，期望 {n} × {bytes}，实得 {len} 字节"));
    }
    let mut out = Vec::with_capacity(n);
    let mut raw = vec![0; bytes];
    for _ in 0..n {
        file.read_exact(&mut raw).map_err(disk)?;
        out.push(if vvc { nv12(&raw, y)? } else { raw.clone() });
    }
    Ok(out)
}

pub fn run(group: char, frames: &[Vec<u8>], w: usize, h: usize) -> Result<Measurement, String> {
    if !matches!(group, 'G' | 'H') {
        return Err("未知研究组".into());
    }
    let vvc = group == 'G';
    let (encoder, decoder, src, bitstream, dst, info) = if vvc {
        let mut enc = Command::new(configured("LIFEOS_VVENC", true)?);
        let mut dec = Command::new(configured("LIFEOS_VVDEC", true)?);
        enc.args([
            "--preset",
            "fast",
            "-i",
            "input.yuv",
            "-s",
            &format!("{w}x{h}"),
            "-c",
            "yuv420",
            "--internal-bitdepth",
            "10",
            "-r",
            "30",
            "-q",
            "27",
            "-t",
            "4",
            "-o",
            "out.266",
        ]);
        dec.args(["-b", "out.266", "-t", "4", "-o", "decoded.yuv"]);
        (
            enc,
            dec,
            "input.yuv",
            "out.266",
            "decoded.yuv",
            "VVenC fast · QP27 · 4 threads / VVdeC · 10-bit → NV12",
        )
    } else {
        let cli = configured("LIFEOS_MLVC", true)?;
        let models = configured("LIBMLVC_MODEL_BUNDLES_DIR", false)?;
        if fs::read_dir(&models)
            .map_err(disk)?
            .next()
            .transpose()
            .map_err(disk)?
            .is_none()
        {
            return Err("SKIP: MLVC 模型目录为空".into());
        }
        let command = |action: &str| {
            let mut c = Command::new(&cli);
            c.args([
                action,
                "--compute-unit",
                "npu",
                "--enable-model-cache",
                "0",
                "--model-bundles-dir",
            ])
            .arg(&models);
            c
        };
        let mut enc = command("encode");
        let mut dec = command("decode");
        enc.args([
            "--input",
            "input.nv12",
            "--input-width",
            &w.to_string(),
            "--input-height",
            &h.to_string(),
            "--qp",
            "22",
            "--output",
            "out.mlvc",
        ]);
        dec.args(["--input", "out.mlvc", "--output", "decoded.nv12"]);
        (
            enc,
            dec,
            "input.nv12",
            "out.mlvc",
            "decoded.nv12",
            "Microsoft MLVC · QP22 · 请求 NPU，未独立验证执行单元",
        )
    };
    if !(2..=8192).contains(&w)
        || !(2..=8192).contains(&h)
        || (w | h) & 1 != 0
        || frames.is_empty()
        || frames.len() > 30
        || frames.iter().any(|f| f.len() != w * h * 3 / 2)
    {
        return Err("研究组 NV12 输入尺寸或帧数无效".into());
    }
    let tmp = Temp::new()?;
    let dir = &tmp.0;
    write_source(
        File::create_new(dir.join(src)).map_err(disk)?,
        frames,
        w * h,
        vvc,
    )
    .map_err(disk)?;
    let ms_enc = timed(encoder, dir, "编码", Duration::from_secs(120))?;
    let bytes = fs::metadata(dir.join(bitstream)).map_err(disk)?.len();
    if bytes == 0 {
        return Err("外部编码器返回了空码流".into());
    }
    let ms_dec = timed(decoder, dir, "解码", Duration::from_secs(45))?;
    let decoded = read_frames(&dir.join(dst), w * h, frames.len(), vvc)?;
    Ok((
        decoded,
        bytes,
        ms_enc,
        ms_dec,
        format!("{info} · 含进程启动与文件 I/O"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_roundtrip_preserves_uv_order_and_frames() {
        let frames = vec![
            vec![16, 17, 18, 19, 20, 21, 22, 23, 50, 180, 60, 170],
            vec![210, 211, 212, 213, 214, 215, 216, 217, 125, 99, 112, 140],
        ];
        let mut bytes = vec![];
        write_source(&mut bytes, &frames, 8, true).unwrap();
        assert_eq!(&bytes[8..12], &[50, 60, 180, 170]);
        let ten_bits = bytes
            .iter()
            .flat_map(|&b| (u16::from(b) * 4).to_le_bytes())
            .collect::<Vec<_>>();
        let tmp = Temp::new().unwrap();
        let path = tmp.0.join("test.yuv");
        fs::write(&path, &ten_bits).unwrap();
        assert_eq!(read_frames(&path, 8, 2, true).unwrap(), frames);
        for n in [1, 3] {
            assert!(read_frames(&path, 8, n, true).is_err());
        }
        bytes.clear();
        write_source(&mut bytes, &frames, 8, false).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(read_frames(&path, 8, 2, false).unwrap(), frames);
        let dir = tmp.0.clone();
        drop(tmp);
        assert!(!dir.exists());
    }
    #[test]
    fn rejects_bad_depth_and_rounds_without_overflow() {
        let mut raw = [0; 12];
        raw[..4].copy_from_slice(&[255, 3, 2, 0]);
        assert_eq!(&nv12(&raw, 4).unwrap()[..2], &[255, 1]);
        raw[1] = 4;
        assert!(nv12(&raw, 4).is_err());
    }
    #[test]
    fn process_timeout_probe() {
        if env::var_os("COLDLAB_TEST_CHILD").is_some() {
            thread::sleep(Duration::from_secs(30));
        }
    }
    #[test]
    fn child_deadline_is_enforced() {
        let tmp = Temp::new().unwrap();
        let mut cmd = Command::new(env::current_exe().unwrap());
        cmd.arg("process_timeout_probe")
            .env("COLDLAB_TEST_CHILD", "1")
            .stdout(Stdio::null());
        let error = timed(cmd, &tmp.0, "test", Duration::from_millis(80)).unwrap_err();
        assert!(error.contains("超时"), "{error}");
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    // Opt-in for the dedicated toolchain job. Use eight different bright lanes
    // to check actual reconstruction and ordering through the external codec.
    #[test]
    #[ignore = "requires the optional VVenC / VVdeC binaries"]
    fn real_vvc() {
        let (w, h) = (960, 540);
        let frames = (0..8)
            .map(|i| {
                let mut f = vec![128; w * h * 3 / 2];
                f[..w * h].fill(24);
                for line in f[..w * h].chunks_exact_mut(w) {
                    line[i * 120..(i + 1) * 120].fill(220);
                }
                f
            })
            .collect::<Vec<_>>();
        let (out, bytes, enc, dec, detail) = run('G', &frames, w, h).unwrap();
        println!("{detail} · {bytes} bytes, {enc:.1} ms + {dec:.1} ms");
        assert_eq!(out.len(), frames.len());
        for (i, f) in out.iter().enumerate() {
            for lane in 0..8 {
                let offset = w * (h / 2) + lane * 120 + 60;
                assert!(
                    f[offset].abs_diff(frames[i][offset]) < 30,
                    "frame {i} lane {lane}"
                );
            }
        }
    }
}
