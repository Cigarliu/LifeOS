<p align="center">
  <img src="docs/assets/lifeos.svg" alt="LifeOS" width="212">
</p>

<p align="center">
  <strong>给 Windows 桌面加一条可以搜索的时间轴。</strong><br>
  记得屏幕上出现过的几个字，就能从本机历史里找回当时的画面。
</p>

<p align="center">
  <a href="https://github.com/Cigarliu/LifeOS/releases/download/v0.5.3/LifeOS-0.5.3-Windows-x64.zip"><strong>下载 Windows x64 便携版 ↓</strong></a>
  &nbsp; · &nbsp; <a href="https://github.com/Cigarliu/LifeOS/releases/tag/v0.5.3">0.5.3 更新说明</a>
  &nbsp; · &nbsp; <a href="app/README.md">使用指南</a>
  &nbsp; · &nbsp; <a href="https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml?query=branch%3Amain">构建记录</a>
</p>

<p align="center">
  <img src="docs/assets/rewind.webp" width="100%" alt="LifeOS 交互原型。拖动时间轴，从山景网页切到双屏工作现场，再搜索「山脊」回到 15:42:52 的原网页。"><br>
  <sub>交互原型 · 拖动时间轴，切换双屏，搜索「山脊」回到 15:42:52</sub>
</p>

## 1.0.0-rc.1 · Windows 候选版

本分支用于测试，尚未发布正式版。托盘支持定时暂停和可选的命中提醒。回溯可复制或导出画面、编辑收藏备注、按时段清理历史和补建文字索引。Ask 提供记忆中心和工作回顾 Markdown 导出。

回溯中可以跟随 Ask 查看画面、放大局部和核对多个时刻，手动操作可暂停。聊天保留模型在调用工具前公开给用户的说明。模型配置里可单独测试和授权 Jev 或兼容判断服务。跨会话记忆默认关闭，启用后在本机异步整理，可检查、拒绝、修改或清除。详见[使用指南](app/README.md)。

上方下载链接保留 0.5.3 稳定版。[分支构建与测试包](https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml?query=branch%3Afeature%2Flifeos-v1-rc) · [配置与升级](app/README.md) · [验收清单](app/GATES.md)

**这一版可以先试三件事。** 在双屏分别显示一段文字，按 Ctrl + Alt + Space 回看两边，再按 Ctrl + K 找到文字。打开 Ask 选择时间范围，从加号菜单选择「工作回顾」，核对范围再发送。右上角「本地历史」可以备份，退出后用绿色版的 RESTORE.cmd 或安装版的 LifeOS Restore 恢复至独立副本。

**沿着证据追问。** 在相关时刻选择「从这里追问」，核对屏幕、时刻与草稿再发送。长检索可以展开查看细节，也可以中途补充条件。项目记忆和回顾关注命中均由你确认。

**选择安装方式。** [分支构建](https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml?query=branch%3Afeature%2Flifeos-v1-rc) 提供 Windows x64 绿色包和当前用户安装包。进入「设置 → 关于 LifeOS」可核对版本和提交、查看更新内容和切换下载线路。默认检查并下载正式版，安装前请确认，也可单独开启空闲安装。模型设置分为连接、能力与上下文、隐私与偏好。

**后台关注，先静默试用。** 告诉 Ask 想持续关注什么，它可以起草规则。在「设置 → 后台关注 → d1 / Jev 设置」单独授权并启用规则后，后台才会检查新记录。逐条选择仅文字、按需附图或每次附图，命中可人工核对。每次附图另需服务授权，旧规则不会自动启用。本版不会主动打扰你。正常聊天始终直接使用完整 Agent。[了解数据发送范围](app/README.md)

**从一帧回到一段经历。** 可以问「这半小时切换过哪些应用，哪些时段两块屏幕都有画面？」Ask 可按需查看授权范围内的活动时段、应用和文字索引变化，再从原始时刻取证。只在查询时生成片段。硬件包里的 **ACTIVITY.cmd** 可离线测历史，**DECISIONS.cmd** 则用虚构片段对照 Rust 规则、小模型和 Jev。

把回溯停在关心的那一秒，Ask 可以从此处核对前台应用，再按需调阅相邻画面。工具启用后，直接发送文字会包含授权范围内的光标时间和前台应用，首次升级会重新确认。查看[架构和平台边界](app/ARCHITECTURE.md)。双屏快测可运行硬件包中的 **QUICK.cmd**。

**Ctrl + J** 在回溯旁打开 Ask。在设置里启用 OpenAI 兼容模型后可直接对话。选择「以后直接发送」可记住当前模型的文字授权。开启工具调用后，模型可以按需检索历史、查看指定时刻的文字。视觉权限可设为禁止、每轮询问或始终允许当前模型。获准后模型可自主查看历史画面与局部放大图。点引用回到原画面。离线搜索用 **Ctrl + K**。测试版请使用历史副本。

## 刚才那条报错，在哪个窗口？

终端已经滚过好几屏，浏览器也关了。你只记得报错里有个 `timeout`。

1. 按 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>空格</kbd> 呼出回溯，按 <kbd>Ctrl</kbd> + <kbd>K</kbd> 搜索 `timeout`。
2. 选中终端应用，打开匹配画面。有文字坐标时，LifeOS 会在图上标出命中位置。
3. 按 <kbd>Tab</kbd> 看同一时刻的另一块屏幕，核对当时打开的文档。按 <kbd>F</kbd> 收藏，按 <kbd>Esc</kbd> 返回。

| 在画面里找文字 | 在同一时刻看两块屏幕 |
| :---: | :---: |
| [![原生搜索界面](docs/assets/search.webp)](docs/assets/search.webp) | [![原生双屏回溯界面](docs/assets/dual.webp)](docs/assets/dual.webp) |

<sub>两图取自 0.5.3 原生渲染测试。桌面为合成素材，底部黑白条用来核对屏幕和帧位置。</sub>

## 开始记录

**Windows 11 24H2 或更高版本 · x64 · 一块屏幕或两块扩展屏幕**。需要系统媒体组件和支持 D3D11 视频处理的 GPU，当前面向 SDR 桌面。

从 [Releases](https://github.com/Cigarliu/LifeOS/releases/tag/v0.5.3) 下载 `LifeOS-0.5.3-Windows-x64.zip`，解压后运行 **LifeOS.exe**。单文件约 5.15 MiB，内含中英文识别模型。无需安装、登录或另行下载模型。程序尚未签名，下载后可核对 [SHA256SUMS](https://github.com/Cigarliu/LifeOS/releases/download/v0.5.3/SHA256SUMS)。

> [!IMPORTANT]
> 只在有权记录的桌面上使用。首次确认「开始记录」后，LifeOS 会在托盘记录所有活动屏幕。**应用筛选只影响搜索**，0.5.3 没有排除敏感应用的功能。处理敏感内容前请先暂停，确认托盘状态后再继续。

| 默认按键 | 用途 |
| --- | --- |
| <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>P</kbd> | 暂停或恢复记录 |
| <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>空格</kbd> | 呼出或收起回溯，回溯时暂停采集 |
| <kbd>Ctrl</kbd> + <kbd>K</kbd> | 搜文字、应用或日期，也可以筛选屏幕与收藏 |
| <kbd>←</kbd>　<kbd>→</kbd>　<kbd>空格</kbd> | 往前、往后、播放或暂停，最高支持 60× 回放 |
| <kbd>Tab</kbd>　<kbd>F</kbd>　<kbd>F1</kbd> | 切换屏幕、收藏当前时刻、查看快捷键 |

右键托盘进入设置，可更换全局快捷键、开启登录自启、调整桌面透出比例或迁移历史。升级时先在托盘退出旧版，保留原来的历史目录。

## 哪些内容会留下来？

**画面和文字的采样频率不同。** 每块屏幕约两秒采样一次，静止时延长上一帧的有效时间。文字识别在后台以较低频率运行，短暂闪过的内容可能漏录或搜不到。有画面但搜不到文字时，可以回到原图右键重新识别。0.6 搜索每次读取最多 60 条，向下滚动继续查看。

**历史保存在本机。** 默认目录为 `%LOCALAPPDATA%\LifeOS\Rewind`。视频、应用名与图标、识别文字与坐标由当前 Windows 用户的 DPAPI 保护。时间、屏号、尺寸与收藏位置等元数据仍可见。0.5.3 没有云同步或在线问答。

**默认保留目标为 7 天、2 GiB。** 达到任一限制时开始清理，自动保留最近视频段与收藏所在段，实际占用可能超过目标。手动删除可移除对应收藏，操作不可撤销。

## 接近原生桌面的速度

Rust 负责采集调度、离线识别、SQLite 历史和异步回放，界面由 Direct2D、DirectWrite 与 DirectComposition 绘制。无需 WebView2。

- **记录**　优先使用 DXGI Desktop Duplication，也可选择 Windows.Graphics.Capture。通过 D3D11 和 Media Foundation 尝试硬件 HEVC，条件不满足时尝试硬件 H.264。
- **快放**　按两屏实际变化时间预取下一组画面，静止屏复用旧帧。解码后优先直接显示 D3D11 纹理。切屏或重新定位时取消旧请求。
- **验证**　一次 RTX 4060 Ti 双路 1080p 合成 AVC 测试中，60× 连续播放 30 秒完成 **900 / 900 组**同步换画，进程工作集峰值 **141 MiB**。该结果仅反映这组固定素材的回放，后台记录和个人历史需分别测量。

<details>
<summary><strong>复现实测与反馈问题</strong></summary>

下载 [硬件验证包](https://github.com/Cigarliu/LifeOS/releases/download/v0.5.3/LifeOS-0.5.3-Hardware-QA.zip)，解压到可写目录。日常使用只需上面的便携版。

| 想验证什么 | 操作 |
| --- | --- |
| 双屏快放与回放内存 | 退出托盘后运行 `STRESS.cmd`，使用固定合成素材 |
| 后台开销 | 启动同目录程序并确认正在记录，运行 `BACKGROUND.cmd`，正常工作 120 秒 |
| 采集与检索覆盖 | 先关闭敏感内容和屏幕共享，退出托盘后运行 `COVERAGE.cmd`，按提示确认 |

[验收标准](app/GATES.md) · [详细测试说明](app/README.md) · [反馈问题](https://github.com/Cigarliu/LifeOS/issues)

反馈时请附系统版本、显示器布局、采集方式与复现步骤。请勿上传个人历史库、密钥或含敏感内容的截图。

</details>

<details>
<summary><strong>从源码构建</strong></summary>

当前客户端在 [app/](app/)。根目录的 Cargo 工程保留早期 GPUI 实验。安装 MSVC 链接器与运行库、Windows SDK 26100 和 Rust stable MSVC 后，在仓库根目录打开 PowerShell。

```powershell
Set-Location app
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo test --release --locked
cargo build --release --locked
```

产物位于 `app/target/release/lifeos.exe`。完整验证流程见 [Windows 构建](.github/workflows/rewind.yml)。感谢 [qppocr](https://github.com/qinwenhui/qppocr) 与 [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) 提供离线识别能力。详见 [第三方声明](app/model/NOTICE.txt) 与 [模型和相关组件许可](app/model/LICENSE.txt)。

</details>
