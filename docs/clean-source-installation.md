# 干净源码包安装与离线跨进程验收

`examples/release/clean_install.py` 接收已准备好的 source bundle、通过可信渠道核对
的 **精确 source-manifest.json SHA-256**、一个不存在的安装目录和独立构建目录。
不需要原 Git checkout，不创建 commit、签名或发布，不冻结正在变化的开发工作区。
Python 3.11+ 标准库即可运行；Ed25519 `sign` / `verify` 仍另需显式安装 cryptography，
缺失时拒绝签名操作，不用替代或假签名。

## 验证先于提取与执行

manifest hash 必须由调用者明确传入，不能从 bundle 内自取后当作信任。校验包括：

- canonical JSON 精确字段、文件数量/模式/长度/hash、Cargo package/MSRV/default
  feature 和锁文件，固定 source-release claims，精确 artifact 与 SHA256SUMS。
- 完整有界 gzip 解压、仅 regular tar 条目、原 source/ 路径、精确模式/ownership/
  timestamp；从已核对的文件重建 canonical tar/gzip 并逐字节比较。
- 从文件字节与 Git 模式独立重建 Git tree（SHA-1 或 SHA-256），核对 manifest.tree。
  commit 对应的历史身份来自已 pin manifest，不冒充独立 commit-object/维护者验签。
- 拒绝 symlink、hardlink、sparse、额外条目、traversal、盘符/ADS、Windows 设备名、
  大小写别名、file/directory prefix 冲突及尾随点/空格等不可移植路径。

全部验证通过才创建安装目录；提取只以 create-only regular 文件写入，完全不调用
tar.extract/extractall。不覆盖既有目录/文件。输入输出的已观察父路径拒绝 symlink
和 Windows reparse/junction；调用者必须保护其父目录，不能把这些检查称为面对
恶意并发 filesystem 替换的 OS 沙箱。提取失败保留新建的部分目录供检查，不自动重试。

## 构建与运行范围

要求已安装的 rustup toolchain 和已缓存依赖；不会安装 toolchain、apt/pip 包或
下载依赖。用 `rustup which --toolchain` 选择实际 cargo/rustc，记录版本，再执行
`cargo build --locked --offline --features app --bin taskloom`。CARGO_TARGET_DIR 由
参数显式指定，必须与 source bundle/安装目录分开，可放容量更大的盘。

子进程使用新 HOME/USERPROFILE/XDG 配置目录及环境白名单；不继承模型密钥、
AWS/GCP/Azure 凭据、代理、TASKLOOM_CONFIG、RUSTC_WRAPPER 或用户 rustflags。
保留必要系统/编译工具 PATH 与显式 Cargo cache、RUSTUP_HOME；构建固定2个jobs、
关闭debug信息与incremental，不继承外部`CARGO_BUILD_JOBS`放大并发。缓存及工具链仍须
由宿主信任；本工具不承诺隔离 build.rs、编译器或可信源码可访问的宿主文件/网络。

CLI binary 复制到新的私有工作目录，绑定实际 SHA-256；按独立进程执行
`init`、`config-check`、本地 import、`run` 和 `inspect`。检查 init 结果必须选择
Offline、lexical、没有数据库/MCP/embedding/远端观测/其他自动服务，所有后续 CLI
调用明确传入刚创建的 config，不采用用户已有 taskloom.json 或 home 配置。

默认 `--templates business`：从已验证源码创建 business 项目，第一次离线构建生成
该新 workspace 的锁文件，再进行 `--locked --offline` 重建并记录新锁 hash。
这与根源码构建从一开始使用已验证 Cargo.lock 不同，不能混称全部首次构建均 locked。

业务案例以独立 OS 进程导入→检索→生成带证据报告→错误 ticket 拒绝→精确审批→
显式 resume→固定目录只写一次→再次 resume 不重复→拒绝控制→verify/report 一致。
最后删除活跃 starter 配置（保留为 saved 文件）再执行冷历史 replay，确认零真实
模型/工具派发且消息未变化。模型是确定性的离线 fixture，不是模型质量评测，也不
宣称 OS 层观测到全进程网络完全隔离。

## 显式命令

先用 [source-release 工具](source-release-preparation.md) 对实际冻结、raw-clean 的
本地 candidate commit 准备 bundle，然后从受信渠道记录 manifest hash。路径均须
为绝对路径，安装目标不能已存在。下面仅示范参数，不代表这些位置已有发行物。

```powershell
python E:/projects/taskloom/examples/release/clean_install.py `
  --bundle D:/reviewed/source-bundle `
  --manifest-sha256 EXACT_REVIEWED_MANIFEST_SHA256 `
  --destination D:/reviewed/install-windows-NEW `
  --target-dir D:/reviewed/build-windows `
  --cargo-home C:/Users/kevin/.cargo `
  --rustup-home C:/Users/kevin/.rustup `
  --toolchain 1.86.0 --templates business
```

```sh
python3 /reviewed/tooling/clean_install.py \
  --bundle /reviewed/source-bundle \
  --manifest-sha256 EXACT_REVIEWED_MANIFEST_SHA256 \
  --destination /reviewed/install-linux-NEW \
  --target-dir /reviewed/build-linux \
  --cargo-home /root/.cargo --rustup-home /root/.rustup \
  --toolchain 1.86.0 --templates business
```

脚本与同目录 source_release.py 是调用者审阅的验证工具。receipt 绑定实际工具 hash；
不用 archive 提供的脚本在校验前执行验证。`--templates` 可另选 research、knowledge、
approval 或多个模板。单命令有 30..3600 秒时限（默认 1800）和 stdout/stderr 各
4 MiB 上限；失败保留目录、私有有界日志和 failed receipt，不以未运行步骤冒充通过。

`clean-install-receipt.json` 包含精确 manifest/artifact/source、根锁/生成项目锁、
实际工具链、binary hash、每个命令的退出状态/耗时/输出 hash 和平台。完成后再次
核对整份源码无新增、删除、字节或 executable-mode 改动。真实云模型、IdP/Kubernetes、
多机/多区域、维护者签名身份和公开 registry/GitHub 发布明确列在 not_run。

## Admission 测试与实际安装分开

```console
python tests/clean_install.py
python -S tests/clean_install.py
python tests/source_release.py
```

Admission 测试只使用临时 Git/inert source fixture，验证格式、篡改、危险路径、
create-only 和环境清理，不编译/执行任何 fixture 源码。`-S` 覆盖无 site-packages/
cryptography 的标准库路径；单独测试签名功能缺失时确实拒绝。它们不证明当前真实
源码包已在 Windows/Linux 安装成功。实际 candidate 的两平台安装必须另行跑上述
完整脚本并保存各自 receipt，不能把设计文档或 admission 通过勾成已安装。
