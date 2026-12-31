## LifeOS 1.3.0 · 回看一次操作的前后

定位报错时刻，Ask、Codex 或 WorkBuddy 可以一次查询同一屏幕上的前后画面，遇到暂停或删除就保留缺口。原有录像和 OCR 直接可用，仍按每屏两秒一次采集。

在「本地历史」可选择开启本次操作线索，补充短暂前台切换和 DDA 变化区域。线索最多在内存中保留 30 分钟。Ask 可能将其发送给当前模型，外部助手每次读取需要确认。暂停和锁屏清空缓存，恢复后继续。此功能默认关闭。

### 从「设置 → 连接 AI 助手」开始

1. 打开访问开关，选择 Codex、WorkBuddy、Claude Code 或 Cursor。助手用自己的账号和模型，无需在 LifeOS 里再填 API Key。
2. 选择时间、屏幕和前台应用。默认最近两小时、双屏，文字和收藏需单独授权。想查报错，记得打开画面文字。
3. 点「授权并一键连接」，在助手中重新加载 MCP 或重启。试着问「请查最近 15 分钟主屏的错误，把原文和时间列出来」。

其他支持 stdio 的助手可以使用「授权并复制指令」。指令不携带凭据，未验证身份的连接需要在本机确认，每次有效十分钟。

### 你决定它能看到什么

八个工具支持核对授权、查时间轴、应用、文字、收藏、具体时刻、取图和打开本机回放。默认不开启 MCP，不开放网络端口。截图与回放定位每次都要确认。暂停或锁屏后不能查询。在「最近访问」查看调用记录，随时单独撤销或全部断开。

前台应用筛选无法遮住其他窗口。外部助手可能把文字或图片发送给自己的模型服务。撤销授权无法收回已经发送的内容。请保护好助手配置文件中的配对令牌。

### 安装与升级

- **已安装 1.0.0、1.1.0 或 1.2.0**　打开「设置 → 关于 LifeOS」检查更新。沿用原更新公钥。
- **首次使用**　下载 [安装版](https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Setup-x64.exe) 或 [便携版](https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Windows-x64.zip)。需要 Windows 11 24H2 或更高版本，x64。
- **命令行**　安装时可选添加到当前用户 PATH，便于从新终端启动。四个内置助手的接入使用完整路径，无需勾选。
- **从 0.9.9 或 1.0 RC 升级**　先备份历史并校验，再从托盘退出旧版，手动安装同类型的包。

更新清单使用 Ed25519 签名。Windows Authenticode 代码签名尚未配置。

[使用指南](https://github.com/Cigarliu/LifeOS/blob/v1.3.0/app/README.md) · [离线演示](https://github.com/Cigarliu/LifeOS/releases/download/v1.3.0/LifeOS-1.3.0-Demo.html) · [反馈问题](https://github.com/Cigarliu/LifeOS/issues)

© 2026 Cigarliu and LifeOS contributors
