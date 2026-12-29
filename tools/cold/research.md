# G 与 H · 可选的离线转码实验

这两组使用合成画面经 A 组 HEVC 解码得到的 NV12，逐组启动外部命令行工具。程序通过本次会话设置的绝对路径调用工具，不搜索 PATH，不自动下载编解码器或模型。只设置需要测试的组，未配置的组会跳过。请只使用可信的本地程序。

每次试验在系统临时目录新建独立文件夹。1080p 30 帧的 VVC 实验会写约 267 MiB 的原始图像和一份压缩码流，请留出至少 500 MiB 空闲空间。结束时尝试删除临时文件。强制结束后，可能留下名称以 `LifeOS-lab-` 开头的目录。

## G · VVC 软件转码

已有 [VVenC](https://github.com/fraunhoferhhi/vvenc/wiki/Usage) 和 [VVdeC](https://github.com/fraunhoferhhi/vvdec/wiki/How-to-use-VVdeC) 时，在测试包目录打开 PowerShell，把两条路径改为实际位置。

```powershell
$env:LIFEOS_VVENC = 'D:\VVC\vvencapp.exe'
$env:LIFEOS_VVDEC = 'D:\VVC\vvdecapp.exe'
.\RUN.cmd
```

若选择从源码构建，请在 Windows x64 上备好 PowerShell 7、Git、CMake 和 Visual Studio 2022 或更新版本的 C++ 桌面工作负载。仅此构建步骤需要访问 GitHub。运行下列命令后在同一个 PowerShell 会话中启动测试。

```powershell
.\build-vvc.ps1
.\RUN.cmd
```

构建脚本核对 VVenC 1.14.0、VVdeC 3.3.0 的提交号，仅编译两个工具的 Release 目标。结果保存在脚本旁的 `target\vvc`，包含源提交说明、上游许可和 SHA256 清单。已有输出时脚本拒绝覆盖。后续新会话可直接把上述环境变量设为这两个程序的绝对路径。两项上游项目均使用 Clear BSD 许可，许可不授予专利权。

G 将 NV12 转换成 I420，以 fast、QP 27、4 线程、10 位内部精度、名义 30 fps 编码。VVdeC 以 4 线程解码。解码输出按 I420 10 位小端整数读取，四舍五入回 8 位并重新交错为 NV12。名义帧率用于编码器参数，不改变原采样顺序。

## H · Microsoft MLVC

请参照 [libmlvc](https://github.com/microsoft/libmlvc) 准备 Windows x64 CLI、匹配其默认模型版本的 model bundles 目录以及上游支持的 NPU 和运行时。RTX 独显本身无法满足 NPU 要求。用同一套 CLI 和模型编解码，模型主次版本必须匹配。建议使用英文短路径。

```powershell
$env:LIFEOS_MLVC = 'D:\MLVC\bin\mlvc.exe'
$env:LIBMLVC_MODEL_BUNDLES_DIR = 'D:\MLVC\data\model_bundles'
.\RUN.cmd
```

H 传入原尺寸 NV12，固定 QP 22，显式请求 NPU 并关闭模型缓存。CLI 成功只表明编解码完成，实际 NPU 利用率需要单独测量。建议随结果保存 CLI 版本、模型版本和驱动版本，便于复现。

## 如何阅读结果

- 两组均使用码流文件的实测字节数。耗时包括子进程启动、模型加载、工具内部文件读写。不含输入准备、解码文件回读和像素转换，主进程的资源统计无法代表外部进程。
- 仅检验整段往返，未测外部解码器的随机定位或原生 60× 回放。固定 QP 结果不能用作等画质码率曲线。
- 编码限时 120 秒，解码限时 45 秒。超时、进程失败、空码流、解码长度异常或非法 10 位样本均按失败处理，原始工具输出请看本地控制台。
