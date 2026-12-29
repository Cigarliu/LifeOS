# LifeOS · Windows 回溯 0.4.4

当前分支的客户端位于 [app](app/README.md)。[Windows 构建与界面截图](https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml) · [验收门禁](app/GATES.md)

首次确认记录方式后自动记录本机一或两台活动显示器。推荐单文件 DDA。硬件诊断提供 WGC 原速、WGC 限频和 DDA 三组真机对比。时间轴空档可查看已知原因并跳至相邻画面。右键托盘进入设置，调整登录自启、文字索引、黄边、历史位置和保留范围。Ctrl + K 支持按应用筛选。按 Ctrl + Alt + Space 打开时间轴，按 Ctrl + Alt + P 暂停或恢复。请先关闭敏感内容。打包时仅包含新版客户端。

---

<details>
<summary>保留的旧版 0.1 单窗口原型与实验说明</summary>

# LifeOS · 时光回溯

[![Windows x64](https://github.com/Cigarliu/LifeOS/actions/workflows/windows.yml/badge.svg)](https://github.com/Cigarliu/LifeOS/actions/workflows/windows.yml)

Windows 11 x64 技术预览版，Rust + GPUI。把一个授权窗口的关键画面保存在本机，用滚轮回看、按文字找回片段。无需账号、外部模型或常驻网络服务。默认关闭记录，每次启动都须重新选择。

## 快速体验

1. 打开 [Windows 构建](https://github.com/Cigarliu/LifeOS/actions/workflows/windows.yml) 中成功且包含打包步骤的一次运行，下载 Artifacts 下的 LifeOS 压缩包。解压内层 Portable.zip，运行 LifeOS.exe。预览件未签名，请先核对来源与 SHA256SUMS。
2. 打开含虚构文字的记事本，保持窗口可见。在 LifeOS 点「选择窗口」，选中记事本即授权。回到记事本，输入几行中文和编号，每次修改后停留 2–3 秒。初次测试请避免浏览器和任何敏感内容。
3. 按 Ctrl + Alt + P 暂停，按 Ctrl + Alt + Space 呼出。滚轮浏览、拖动底部刻度或点击缩略图。按日期（例如 2026-12-28）、应用名、标题或已识别文字查找。多个词按空格分隔，大小写不敏感。
4. 「画面文字」复制 OCR 全文，先核对再使用。若 OCR 不可用，窗口标题、应用、日期和画面回看仍可用。Windows.Media.Ocr 依赖包标识与语言包，便携版不能保证可用。需要包标识的开发测试可用随附的未签名测试 MSIX（如果构建提供）。
5. 进入「硬件诊断」查看渲染器、最近一次采集路径、编码能力、实际 OCR 状态、进程资源和历史用量。可复制不含窗口标题的诊断信息。

| 快捷键 | 功能 |
| --- | --- |
| Ctrl + Alt + Space | 呼出或收起，冲突时可用托盘 |
| Ctrl + Alt + P | 仅暂停，恢复需重新选择 |
| Ctrl + F | 搜索，Enter 回到浏览 |
| ← / →，Home / End | 逐帧或跳至首尾 |
| 空格 | 收藏，收藏不参与自动清理 |
| F11，Esc | 时间轴全屏，退出全屏或收起 |

收起与最小化允许继续采集。关闭主窗口或托盘退出会结束进程。时间轴按记录顺序等距显示，间隔不代表真实时长。画面下方时间为本地时间。

## 数据边界

- 只采集明确选定、属于当前交互会话且处于前台的单个窗口。系统采集边框保留。窗口切到后台时等待，锁屏和会话断开时暂停。无自动整屏、麦克风、键盘输入或剪贴板采集。程序没有上传、云同步和 AI 调用。
- **窗口授权覆盖该窗口后续出现的内容**，包括切换标签、通知、弹层。标题与进程过滤只提供有限保护，无法可靠识别隐私标签或所有密码框。处理机密前请先暂停。仅在获得授权的设备和内容上使用。
- 数据存放于当前用户 %LOCALAPPDATA% 下的 LifeOS/frames，MSIX 的路径可能被重定向。画面和文字分别用 Windows 当前用户 DPAPI 加密。时间戳文件名、文件长度可见。同一登录用户权限下的进程仍可能解密。复制到系统剪贴板后由系统管理。
- 启动及保存时按 7 天、2048 MiB 清理非收藏记录。收藏本身超限会阻止继续写入。硬件诊断支持删除最近 15 分钟或全部可读历史，包括范围内的收藏。删除是文件级删除，不承诺物理擦除或清理系统备份。不可读文件请退出程序后检查数据目录。
- 首版采用低频关键画面，短暂弹窗可能漏记。Windows Graphics Capture → D3D11 计算着色器分块比较 → 变化帧回读 → 本地 OCR 与 CPU JPEG 4:4:4。未使用 H.264 连续录制、DXVA 解码或 NPU。诊断中的硬编枚举结果只说明注册情况。
- 历史索引在内存中，缩略图按可见范围解码。未实现向量搜索、Agent、逐字框选或多屏同步。未引入 Argus 的定制代码。

## 构建与检查

使用稳定版 Rust MSVC、Visual Studio C++ Build Tools、Windows SDK（含 fxc.exe）和 PowerShell 7。在仓库根目录执行

```powershell
cargo test --locked --no-default-features
cargo build --release --locked
./scripts/package.ps1
```

打包先执行离线合成图自检，验证当前用户加密、保存、读回、收藏、清理和删除，再生成 dist 及校验清单。直接运行自检可使用下列命令，输出指定到新的报告路径。

```powershell
Start-Process .\LifeOS.exe -ArgumentList '--self-test selftest.txt' -Wait -PassThru
Get-Content .\selftest.txt
```

CI 中的 WARP 是软件参考设备。实际独显与核显、混合 DPI、多显示器、热键冲突、OCR 语言包、空闲功耗及高刷新率需另行实测。请使用包内 Manual-Testing.md。请勿将自己的屏幕画面、历史文件或识别文字提交到公开 Issue。

可额外运行 `./scripts/check-ui.ps1` 进行 GPUI 冒烟检查。该模式使用独立临时目录和四条合成记录，测试缩略图、切帧、中文搜索、收藏、诊断、文字与删除。它不启动采集或托盘。CI 中窗口测试单独报告，非交互式 Windows Server 上不能打开窗口时仍提供打包产物，请单独核对该步骤。

</details>
