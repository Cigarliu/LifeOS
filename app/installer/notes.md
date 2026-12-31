## LifeOS 1.0.0 · Windows x64

给桌面加一条能搜索的时间轴。记得当时屏幕上的几个字，就能找回那一刻的两个窗口。

- **回看**　按 Ctrl + Alt + 空格呼出，Ctrl + K 搜文字、应用或日期。Tab 切换双屏，F 收藏并可添加备注。
- **提取**　复制整帧、框选局部或保存 PNG。历史支持按时段清理、文字补建和容量估算。
- **追问**　Ctrl + J 打开 Ask，跟随回答回看证据，导出 Markdown 工作回顾。跨对话记忆、后台关注和提醒按需启用。
- **暂停**　按 Ctrl + Alt + P 手动暂停，或从托盘选择 5、15、30、60 分钟。可排除敏感应用。

想先看效果，可以下载 `LifeOS-1.0.0-Demo.html`，在浏览器里拖动进度条，逐帧看 Ask 怎样从主屏网页定位到副屏对话。演示使用合成内容，可离线打开。

### 安装与升级

Windows 11 24H2 及以上，x64，支持一块或两块扩展屏幕。选择 Setup 安装到当前账户，或解压 Windows-x64.zip 后运行 LifeOS.exe。两种版本共用历史。升级前请从「本地历史」备份并校验，退出旧版。已授权且未暂停时会继续记录。

记录和文字检索可离线使用。Ask 需要自行连接模型，启用后可能向所选服务发送授权范围内的内容。导出文件为明文。

### 已知表现

Windows 云端复测中，长回答连续滚动偶有慢帧，双屏随机定位尾部耗时较 0.9.9 基线增加。实际体验取决于桌面负载和显卡。未配置 Windows Authenticode 代码签名。

[使用指南](https://github.com/Cigarliu/LifeOS/blob/v1.0.0/app/README.md) · [反馈问题](https://github.com/Cigarliu/LifeOS/issues)

© 2026 Cigarliu and LifeOS contributors
