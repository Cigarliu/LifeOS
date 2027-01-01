<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/cover.webp">
    <img src="docs/assets/lifeos.svg" width="100%" alt="LifeOS 1.2 · 回到你看到它的那一秒">
  </picture>
</p>

<p align="center">
  <strong>把桌面变成可搜索的时间轴。让你正在用的 AI 也能接着上次的工作。</strong><br>
  <sub>Windows 11 24H2+　 ·　 x64　 ·　 原生 Rust　 ·　 单文件约 5 MiB　 ·　 离线中英文 OCR</sub>
</p>

<p align="center">
  <a href="https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Windows-x64.zip"><strong>↓ 下载便携版</strong></a>
  &emsp; <a href="https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Setup-x64.exe"><strong>↓ 安装到 Windows</strong></a>
  &emsp; <a href="https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Demo.html"><strong>▶ 交互演示</strong></a>
  &emsp; <a href="app/README.md">使用指南</a>
  &emsp; <a href="https://github.com/Cigarliu/LifeOS/releases/tag/v1.3.0">更新说明</a>
</p>

> [!IMPORTANT]
> **从 1.0.0、1.1.0 或 1.2.0 升级**，请在「设置 → 关于 LifeOS」检查更新。1.3 沿用正式版更新公钥。从 0.9.9 或 1.0 RC 升级，请先在「本地历史」备份并校验，再从托盘退出旧版，手动安装同类型的包。

### 1.3 · 回看一次操作的前后

停在报错附近，问 Ask「前面在哪个应用？后来发生了什么？哪些动作能确认？」。Ask 和已授权的 MCP 助手能一次取回同屏前、中、后最多三个来源，再按权限看原文或图片。遇到暂停和删段时会保留缺口。每屏仍按两秒一次采样。

在回溯里选中单屏，在 Ask 试试 `/经过 刚才报错前后切换了哪些应用？`。程序会先核对相邻记录，再把前后顺序和来源交给模型。

「本地历史 → 操作线索」可在本次运行里补充前台切换和 DDA 重绘区域，默认关闭。开启后仅用有上限的短期内存，不留按键、鼠标轨迹、剪贴板或窗口标题。外部助手每次读取这类线索都要单独确认。[了解使用范围](app/README.md#查询操作经过)

## 新的对话，也能接着干 · MCP

> “刚才构建失败了。我关掉了终端，帮我找回最后一条报错，告诉我几点、在哪块屏幕看到的。”

在 Codex 或 WorkBuddy 里直接问。LifeOS 只提供你授权的本机记录，助手沿用自己的模型和账号。想自己核对，允许它把时间轴带回出错那一秒。**无需再给 LifeOS 填 API Key。**

<p align="center">
  <a href="docs/assets/mcp.svg"><img width="100%" src="docs/assets/mcp.svg" alt="连接 Codex，在主屏中限定最近一小时与 code.exe，查看本机访问记录"></a><br>
  <sub>Windows 原生界面 · 1.2 开发版截图轮播 · 合成访问记录</sub>
</p>

1. **选助手**　打开「设置 → 连接 AI 助手」，开启访问，选择 Codex、WorkBuddy、Claude Code 或 Cursor。
2. **划范围**　例如只给主屏最近 15 分钟，打开画面文字权限，点「授权并一键连接」。在助手里重新加载 MCP 或重启助手。
3. **看结果**　先查文字。要看原图或在本机打开回放，每一次都要你确认。到「最近访问」核对调用，随时断开。

<details>
<summary><strong>会给助手看到什么？能接其他 Agent 吗？</strong></summary>

默认关闭。开启后，每个助手分别授权。起始范围为最近两小时、双屏，屏幕文字和收藏默认关闭。应用筛选依据前台程序，画面和文字可能包含其他窗口。助手拿到的内容可能发往它的模型服务。

支持 stdio 的其他助手可用「授权并复制指令」。指令不带密钥，每个新连接都需要在本机确认，十分钟后再次确认。LifeOS 不开放网络端口，安装器的用户 PATH 选项仅方便命令行调用。已支持的四个助手直接使用程序完整路径。

[查看八个工具、授权说明与常见问题](app/README.md#连接-ai-助手)

</details>

## “刚才主屏那篇文章写的是哪里？副屏又说了什么？”

按 <kbd>Ctrl</kbd> + <kbd>J</kbd> 打开 Ask。它会在你授权的范围内查找记录，切换到引用的屏幕，放大要核对的几行字。你也可以随时拖动时间轴接管。

<p align="center">
  <a href="docs/assets/ask.webp"><picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/ask-still.webp">
    <img src="docs/assets/ask.webp" width="100%" alt="Ask 跟随证据切换主副屏，在山脊之上网页和副屏聊天之间定位，放大文字并展示引用">
  </picture></a><br>
  <sub>Windows 原生交互回放 · 合成双屏桌面与脚本回答 · 点图看大图</sub>
</p>

**试着自己拖一拖。** 下载 [8 秒交互演示](https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Demo.html)，用浏览器打开，拖动播放头或点选证据。演示使用内置样本，不读取你的屏幕或历史。已下载仓库的用户也可以直接打开 [docs/demo.html](docs/demo.html)。

<details>
<summary><strong>01　只记得「山脊」两个字？点开看如何找回原网页</strong></summary>

按 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>空格</kbd> 呼出回溯，按 <kbd>Ctrl</kbd> + <kbd>K</kbd> 搜索屏幕上出现过的字。还记得大概时间，可以输入「昨天下午 山脊」，再按应用筛选。点中结果回到原画面。

<p align="center"><picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/search.webp">
  <img src="docs/assets/rewind.webp" width="100%" alt="交互原型演示时间轴拖动、双屏切换和山脊文字检索">
</picture><br><sub>搜索和回放操作示意 · 交互原型</sub></p>

| 在历史里搜索 | 查看同一时刻的双屏 |
| :---: | :---: |
| [![按应用筛选搜索结果](docs/assets/search.webp)](docs/assets/search.webp) | [![双屏并排回看](docs/assets/dual.webp)](docs/assets/dual.webp) |

</details>

<details>
<summary><strong>02　两块屏幕，同一个时刻。点开看如何提取画面</strong></summary>

按 <kbd>Tab</kbd> 在主屏、副屏和双屏间切换。点「导出画面」，选一块屏幕，拖出矩形后松开复制。也可以复制整帧或保存 PNG。导出使用历史原图。

| 选定要提取的屏幕 | 只复制需要的区域 |
| :---: | :---: |
| [![主副屏分别提供整帧复制、框选和保存](docs/assets/export.webp)](docs/assets/export.webp) | [![双屏历史上的框选操作](docs/assets/region.webp)](docs/assets/region.webp) |

</details>

<details>
<summary><strong>03　把今天的工作整理成一份有出处的回顾</strong></summary>

在 Ask 里选「今天」，点「＋ → 工作回顾」。补一句「只整理青松计划，列出已完成、待确认和证据时刻」。核对草稿再发送，逐个点击正文的来源编号，最后导出 Markdown。

| 从回答回到证据 | 管理跨对话记忆 |
| :---: | :---: |
| [![Ask 核对网页与聊天中的证据](docs/assets/ask-still.webp)](docs/assets/ask-still.webp) | [![记忆中心的筛选和编辑界面](docs/assets/memory.webp)](docs/assets/memory.webp) |

如需持续关注特定事件，可以让 Ask 起草规则。例如「只在最新一次构建明确失败时提醒我」。启用前请核对服务、发送内容和触发范围。命中后可从托盘回看原画面，再决定要不要追问。
</details>

## 第一次使用

1. **选择一种安装方式。** 便携版完整解压到本机可写目录，运行 `LifeOS.exe`。安装版安装到当前 Windows 账户，完成页默认勾选启动 LifeOS。需要系统媒体组件、支持 D3D11 视频处理的显卡、一块屏幕或两块扩展屏幕。当前面向 SDR。
2. **先看示例。** 首次启动会展示搜索、回放和 Ask 示例，也可选择接入外部助手。引导可跳过。引导期间不会录屏。确认有权记录桌面、设置好排除应用后，再点「开始记录」。
3. **试一次离线搜索。** 在记事本用大字写下「青松计划周五验收」，停留十几秒。呼出回溯，搜索「青松计划」。找到后按 <kbd>F</kbd> 收藏，可以补一条备注。

> [!IMPORTANT]
> 两种版本共用本机历史。原先已授权且未暂停时，启动后会继续记录。只运行一个版本。
>
> 处理敏感信息前按 <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>P</kbd> 暂停，核对托盘状态。临时离开可选 5、15、30 或 60 分钟。应用筛选只改变搜索结果，隐私排除才会暂停两屏采集。

## 哪些数据会离开电脑？

| 你做的事 | 数据去向 |
| --- | --- |
| 记录、回放、搜索 | 本机处理，不需要账号或模型。默认历史目录为 `%LOCALAPPDATA%\LifeOS\Rewind`。当前用户的 DPAPI 保护画面、文字等内容，部分索引元数据仍可见。 |
| 连接外部 AI 助手 | 默认关闭。本机只读接口按授权返回结果，外部助手的联网与留存取决于其设置。撤销权限无法收回已经交付的数据。 |
| 使用 Ask | 自行配置兼容 OpenAI 的模型服务。发送的内容取决于提问、授权范围和工具权限。看图需要单独授权，外部服务可能计费。 |
| 开启后台关注 | 默认关闭。配置判断服务、授权并启用规则后才会发送相关内容。可选仅文字或附图，命中弹窗默认关闭。 |
| 导出、清理 | 剪贴板可被其他软件读取，PNG 和 Markdown 为明文。按时段删除前先逐屏预览，视频依赖可能延长实际范围。外部副本、已有对话和记忆需单独管理。 |

每屏约两秒采样一次，画面静止时复用旧帧。文字识别异步进行，短暂出现的内容可能漏掉。默认保留目标是 7 天、2 GiB，收藏所在的视频段可能使空间超出目标。[核对证据](app/EVIDENCE.md) · [备份与恢复](app/README.md)

## 开发与验证

[GitHub Actions](https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml?query=branch%3Amain) 也提供 main 分支构建。打开对应提交的运行记录，在 Artifacts 中可下载便携版、安装器、交互演示和硬件验证包。请核对提交号和包内校验文件。

原生客户端位于 [app](app/)。DDA 或 WGC 负责桌面采集，Media Foundation 优先尝试硬件 HEVC，也可回退到硬件 H.264。Direct2D、DirectWrite 和 DirectComposition 绘制界面，无需 WebView2。主程序内置离线文字识别模型。

<details>
<summary><strong>从源码构建与复核下载文件</strong></summary>

在 Windows x64 安装 Rust stable MSVC、MSVC 链接器与运行库、Windows SDK 26100 或更高版本。在仓库根目录打开 PowerShell。

```powershell
Set-Location app
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo test --release --locked
cargo build --release --locked
```

未压缩程序位于 `app/target/release/lifeos.exe`。根目录的 GPUI 原型及 `tools/bench` 的独立实验工具不参与正式客户端构建。

在下载目录运行 `Get-FileHash -Algorithm SHA256 .\LifeOS-1.3.0-Windows-x64.zip`，对照 [SHA256SUMS](https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/SHA256SUMS)。应用内更新使用独立的签名清单校验。Windows Authenticode 代码签名尚未配置。
</details>

[构建记录](https://github.com/Cigarliu/LifeOS/actions/workflows/rewind.yml?query=branch%3Amain) · [架构](app/ARCHITECTURE.md) · [平台边界](app/PLATFORM.md) · [更新机制](app/installer/UPDATES.md) · [验收与已知表现](app/GATES.md) · [反馈问题](https://github.com/Cigarliu/LifeOS/issues)

报告问题时请附系统版本、屏幕布局和复现步骤。请勿上传私人历史、模型密钥或敏感截图。

---

LifeOS 1.3.0 · [Copyright © 2026 Cigarliu and LifeOS contributors](COPYRIGHT.md) · [第三方声明](app/model/NOTICE.txt) · [相关许可](app/model/LICENSE.txt)
