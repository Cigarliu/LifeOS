# 1.0 候选版更新与发布

候选构建使用 SemVer 的 `-rc.N` 后缀。安装器注册完整版本号，PE 数字版本使用正式版本的四段数值。客户端仅对本机版本识别候选后缀，同一版本的正式版可取代候选版。远端清单仍须为正式版。升级演练只在本地回环服务中模拟稳定标签，使用临时密钥，不创建 GitHub Release。


- Windows 发行主程序在原始体积和 OCR 检查后用固定版本 UPX 执行 `--ultra-brute --lzma`。通过压缩自检、解压验证构建标识、图标检查和压缩版 OCR 后生成 `UPX.json`。安装器内嵌、绿色版、更新清单和对比工具都核对这份压缩后主程序的哈希。
- 在受保护的环境生成 Ed25519 密钥对，备份密钥。将原始 32 字节种子的标准 Base64 作为 Actions secret `LIFEOS_UPDATE_SIGNING_KEY`。将原始 32 字节公钥的标准 Base64 作为 Actions variable `LIFEOS_UPDATE_PUBLIC_KEY`。请保护标签的创建权限。不要把私钥交给构建、分支测试、日志或客户端。
- 只有对应 Cargo 版本的正式标签、全部门禁通过、公私钥匹配且两个包都来自本提交，才允许创建全新的 Release。签名覆盖 `latest.json` 内 payload 字符串的 UTF-8 字节。清单、发布说明、Setup 和 Portable 的 URL、长度和 SHA-256 由 `manifest.py` 生成。保留两种 EXE 的原名以兼容 0.9.1 的 GitHub API 检查。更新签名和 Windows Authenticode 分开。
- 正式版内置公钥。缺少构建公钥的预览版必须从 GitHub 直连获取 `update-key.txt`，镜像不能替代该步骤。镜像可能返回已签名的旧清单。自动检查优先直连，拒绝降级，不会按无签名元数据升级。旧的正式版缺少清单时，直连 API 只用于判断无需更新。轮换公钥前，先为在用客户端设计过渡版本。
- `cargo test --locked --bin lifeos updater::tests::public_mirror_smoke -- --exact --ignored --nocapture` 通过正式下载器访问各线路的最新校验表和固定的历史包，校验长度及摘要，不执行下载文件。该测试随网络变化，不能代表所有运营商。

## 升级验收

在隔离的 Windows runner 上启动 0.9.1 原包，旧提交测试宿主使用本地 HTTP 发行源检查错误摘要和真实候选包，调用旧下载、校验及安装代码。另测新安装器的静默升级参数。用进程、注册表、文件摘要、数据库和可解密记录验证重启与保留。报告为 `Windows-Upgrade-098/upgrade.json`。另一路使用 0.9.2 原包和该提交的更新代码，验证本地签名清单、篡改拒绝、缓存命中，以及安装版和便携版交接，报告为 Windows-Upgrade-092-to-098/upgrade.json。旧构建受 GitHub 的归档保留期限制，过期后须从可信备份恢复同一摘要的包再运行。正式发布后仍需从未修改的旧客户端实测公网发现和升级。
