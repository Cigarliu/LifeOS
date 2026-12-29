# LifeOS 0.4.5 回溯渲染验证

在 Windows 11 x64 将整个压缩包解压到可写的本地目录，预留 1 GiB 临时空间。无需管理员权限。A 和 B 需要系统的 Microsoft Edge WebView2 Runtime，三组都调用 Windows Media Foundation。只运行一个实例。解压后双击 RUN.cmd，保持桌面解锁，测量期间不要切换窗口或操作界面。运行时会依次出现三个测试窗口。完成时自动打开 Run-时间戳 目录中的 LifeOS-Render-ABC.html。可只发这一份 HTML 供分析。原始 PNG、逐步日志和 metrics.json 可留在本机核对。

程序只读包内素材，使用统一的合成双路 1080p 回放，自动探测 HEVC，若不支持则三组统一使用 H.264。模拟开关、应用名、搜索结果和 OCR 文字不会写入用户设置。无需关闭现有 LifeOS，不会读取它的历史、捕获真实桌面或修改自启。报告含显卡及解码路径。WebView2 使用独立临时目录。删除解压目录即可清理。

- A 使用 0.4.5 的 WebView2 界面、JPEG 和 Base64。
- B 保留 WebView2 控件，在 DirectComposition 底层绘制视频。
- C 直接使用 Direct2D、DirectWrite 和 DirectComposition。布局与图标在编译阶段由原版控件导出为矢量描述。运行时不创建 WebView2。
- 数据包括冷启动、81 个交互状态、27 个截图场景、20 次定位、40 次拖动、60× 播放、内存、CPU、专用显存、帧通路、界面对照及操作状态。量化筛查失败时请看橙色场景和失败日志。缺数据不会按零耗时处理。
- 单独运行 Inspect-C.cmd 可以用 Tab 切屏、空格播放、拖动时间轴、Ctrl+滚轮缩放、Ctrl+K 打开搜索、F 收藏、F1 查看首次启动。Esc 逐层返回或退出。此入口只供检查演示范围内的控件，不是完整版 LifeOS。固定画布 1440 × 900，建议主屏不小于该尺寸。

本包验证渲染层，未测试后台采集或真实库 IO。C 组可以键入 code 等应用名或点击应用筛选，只测试合成内容。测得的首帧时间不含程序自检与探测，测试中的等候、截图和同一进程内解码也会影响结果。请在同一设备和负载下重复运行确认。实验程序未签名。

## 开发验证

在仓库 Windows 环境中，先在 app 目录执行 sdk.ps1，再在 tools/renderlab 下运行 prepare.py、cargo test --locked 和 cargo build --release --locked。生成的 stage 是预置输入目录，完整依赖和打包步骤以 .github/workflows/renderlab.yml 为准。FFmpeg 仅在构建机生成测试素材，不随程序分发。
