# LifeOS Windows A–F Lab 0.2.0

解压后双击 **LifeOS-Bench.exe**。保持桌面解锁，短暂出现的测试窗口请勿最小化或拖动。无需管理员权限、联网、厂商 SDK、FFmpeg 或 Python。结束后会打开 results 里的单文件 HTML。可只分享该 HTML，其中包含系统版本、显卡和驱动信息、测量数据以及合成测试画面的局部 PNG。它不读取 LifeOS 历史，也不会上传数据。每次运行使用新的文件名。

Windows x64。建议 Windows 11 24H2 或更新版本。缺少 Windows 媒体组件时请先安装系统媒体功能。硬件编码依赖驱动注册的 Media Foundation Hardware MFT，HEVC 回放可能需要系统解码组件。无可用硬件时记录失败原因，继续其他测试。

| 组 | 路径 |
|---|---|
| A | 当前客户端 JPEG Q88 4:4:4，逐帧保存 |
| B / C | H.264 / HEVC，逐帧送入 Windows Hardware MFT |
| D / E | 变化信号过滤后送入 H.264 / HEVC |
| F | 变化信号过滤，D3D11 Compute Shader 对比上次接收画面的全部 RGB，HEVC |

## 如何解读

- 三轮各六组。每路 72 个采样点，每点代表 2 秒，依次模拟静止、输入代码、网页滚动、聊天、应用切换、合成动态画面。双路 1080p 交替提交到两个并存的编码会话，第二路前半程静止。无需两台物理显示器。分辨率为输入像素，包含固定像素尺寸的细节卡。
- 1280×720 用本进程的 GDI 测试窗单独预采集 Windows Graphics Capture ReportOnly 变化标志，按像素核验后在 D/E/F 重放。无法可靠取得时标为 scripted。4K 与双路固定使用脚本的呈现事件，包含无变化的重复绘制。编码输入始终来自同一个合成源。任何漏掉的像素变化都会使该项失败。
- 硬件编码经系统高性能适配器偏好、D3D11 视频处理器和 Media Foundation 完成。请求质量 82、无 B 帧、每 30 个有效样本请求 IDR，报告记录实际码流边界和协商路径。为兼容驱动以标称 30 FPS 送入，逻辑时间独立。输出原始 JPEG / Annex B 码流到临时文件，计入真实压缩字节，排除容器、OCR 数据库、加密和索引。正常退出后清理。
- 测试为加速回放。CPU 和内存含合成画面、上传、计数器和文件写入，不代表静默驻留。GPU 为当前进程 Windows PDH 引擎利用率采样峰值，显存为 DXGI 本地段使用量。计数器不可用或阶段太短时显示空值。没有可比的 Windows 通用整机功耗读数，不估算瓦数。
- 回放从实际 IDR 定位，1 次预热加 20 次固定顺序随机访问。计时含缓存文件读取、解码及目标帧回读，截止于可读 RGB 或 NV12，排除后续画质计算和 UI。硬件编码成功与解码路径分开记录。六个场景各抽一帧计算 RGB PSNR 和亮度 SSIM。OCR 用 Windows OCR 识别同一行已知文字，显示字符错误率。优先对比同一配置和相同采集来源。
- 单组独立进程，超时或异常会保留诊断并继续。中途停止可能在系统临时目录留下仅含合成内容的 LifeOS-AF-* 目录。请勿用 CI 虚拟机结果推断本机硬件性能。

## 从源码构建

安装 Rust stable MSVC x64、Visual Studio C++ Build Tools、Windows SDK 10.0.26100 或更新版本。在本目录执行以下命令。

```powershell
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo test --locked --release -- --test-threads=1
cargo build --locked --release
./target/release/lifeos-bench.exe
```

CI 另执行 `--smoke`，只运行 JPEG 合成测试和报告验证，不需要真实显卡。
