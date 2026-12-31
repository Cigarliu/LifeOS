## LifeOS 1.2.0 · Windows x64

这次更新集中在引用追问、长回答阅读和首次使用。

### Ask LifeOS

- **同一秒，两块屏幕。** 正文中的小编号对应下方来源卡。悬停查看时间和屏幕，点击回看原画面。完全相同的来源只显示一张卡。
- **从这里追问。** 修复一条来源过期导致其他有效引用无法使用的问题。发送前会重新核实所选画面，仍会拒绝已删除、越权或身份不符的来源。追问成功后自动解除本次引用，失败时可保留原引用重试。
- **长回答排版。** 加大标题和列表间距，长段中文按句换行，复制和导出保留原文。

### 安装与首次使用

安装向导默认勾选启动 LifeOS，可取消。首次启动先看搜索、回放和 Ask 的三个本地示例，可直接跳过。点「开始记录」后才会采集。已授权的用户沿用原有设置，未暂停时会恢复记录。登录启动开关保持原样。

- **已安装 1.0.0**　打开「设置 → 关于 LifeOS」检查更新。沿用原更新公钥。
- **首次安装**　下载 [安装版](https://github.com/Cigarliu/LifeOS/releases/download/v1.2.0/LifeOS-1.2.0-Setup-x64.exe) 或 [便携版](https://github.com/Cigarliu/LifeOS/releases/download/v1.2.0/LifeOS-1.2.0-Windows-x64.zip)。需要 Windows 11 24H2 或更高版本，x64。
- **从 0.9.9 或 1.0 RC 升级**　先备份历史并校验，再从托盘退出旧版，手动安装同类型的包。

更新清单使用 Ed25519 签名。Windows Authenticode 代码签名尚未配置。

[使用指南](https://github.com/Cigarliu/LifeOS/blob/v1.2.0/app/README.md) · [离线演示](https://github.com/Cigarliu/LifeOS/releases/download/v1.2.0/LifeOS-1.2.0-Demo.html) · [反馈问题](https://github.com/Cigarliu/LifeOS/issues)

© 2026 Cigarliu and LifeOS contributors
