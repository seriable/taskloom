# 本机 Kubernetes 组件验收

`examples/operations/kubernetes_local_accept.py` 是可复用的本机集成验收入口。
它运行真实 kind、PostgreSQL、Taskloom API/worker、显式迁移 Job 与 Helm 控制，
使用明确标记的 loopback HTTP 模型 fixture。它不会下载工具、拉取镜像、编译
Taskloom 核心、调用云模型或修改已有集群。

需要 Python **3.11+**（仅标准库）、Docker CLI、本机 Linux Docker engine、
Linux/amd64 缓存镜像，以及独立审阅的 Linux/amd64 Taskloom CLI/admin ELF。
仅接受 `unix://` 或 `npipe://` Docker endpoint；当前 context 必须明确指向本机。
输出父目录必须已存在，`--out` 必须是绝对路径且尚不存在。

## 准备并独立核对输入

本次实际工具为 kind **v0.32.0**、Helm **v3.19.0**、kubectl **v1.36.1**，
node 为 Kubernetes **v1.36.1**。kubectl 与 node 的 major/minor 必须一致。
下面是相应官方固定版本下载位置，按操作系统选择对应产物；准备与下载由宿主
显式执行，控制器不会执行这些操作：

- [kind v0.32.0 release](https://github.com/kubernetes-sigs/kind/releases/tag/v0.32.0)：
  对照该 release 的平台二进制及 SHA-256 校验文件。
- [Helm v3.19.0 Windows amd64 压缩包](https://get.helm.sh/helm-v3.19.0-windows-amd64.zip)
  与 [SHA-256 校验文件](https://get.helm.sh/helm-v3.19.0-windows-amd64.zip.sha256sum)。
  解压后还需记录实际 `helm` 可执行文件的 SHA-256，不能把 zip hash 当作工具 hash。
- [kubectl v1.36.1 Windows amd64](https://dl.k8s.io/release/v1.36.1/bin/windows/amd64/kubectl.exe)
  与 [SHA-256](https://dl.k8s.io/release/v1.36.1/bin/windows/amd64/kubectl.exe.sha256)。

这些位置用于建立宿主审阅记录；内容 checksum 不等于发布者签名验证，本验收不
声明已验证工具发布者签名。所有工具路径和实际字节 hash 都由 run spec 固定。
Docker CLI/Python 来自宿主运行环境，不属于此 spec 的二进制 pin 范围。

四类镜像都必须预先缓存，spec 同时记录引用与实际 Docker image ID。node 还必须
是 `kindest/node@sha256:...`（可用显式仓库前缀），且与缓存 `RepoDigests` 匹配。
base 应是已审阅、具有运行依赖的 OS runtime 镜像；控制器覆盖 CLI/admin 与
entrypoint。base 不得内置模型/云服务凭据环境变量或非空代理变量。compiler
只在无网络的 owned container 中编译内嵌的小型 std Rust fixture；不是重编核心。
PostgreSQL 导出明确选用 `linux/amd64`，不隐式获取其他平台。

源码使用 [源码发行准备](source-release-preparation.md) 产生的 manifest 和对应
immutable source 根目录。控制器核对 manifest 中全部文件字节、chart 的完整
文件集合、entrypoint，并在使用前保存且复核 chart/entrypoint 快照。source commit
与 manifest 必须一致。CLI build witness 是构建关联证据，其 JSON 至少包含：

```json
{
  "status": "passed",
  "schema_version": 3,
  "binary": {"sha256": "REVIEWED_CLI_SHA256"},
  "source_files": {"Cargo.toml": "FILE_SHA256", "Cargo.lock": "FILE_SHA256", "src/FILE.rs": "FILE_SHA256"},
  "source_sha256": "CANONICAL_SOURCE_FILES_MAPPING_SHA256"
}
```

`source_files` 必须恰好包含 manifest 的 `Cargo.toml`、`Cargo.lock` 和全部 `src/`
文件；最后的 digest 是该 mapping 经 `json.dumps(..., sort_keys=True,
separators=(',', ':')).encode()` 后的 SHA-256。这应由真实构建记录产生，不应为
满足 admission 临时编造；admin 的独立构建关联也应保留在宿主审阅记录中。
本入口通过 manifest/build witness 绑定输入，不提供发布者身份认证。

## 固定 run spec 后运行

以下 JSON 展示严格 schema，所有占位值都需换成独立核对的实际值；路径必须为
当前系统的绝对路径。示例使用 Windows 路径，Linux 使用相应绝对路径与工具。

```json
{
  "controller_sha256": "REVIEWED_CONTROLLER_SHA256",
  "tools": {
    "kind": {"path": "C:/reviewed/kind.exe", "sha256": "REVIEWED_KIND_SHA256", "version": "v0.32.0"},
    "helm": {"path": "C:/reviewed/helm.exe", "sha256": "REVIEWED_HELM_SHA256", "version": "v3.19.0"},
    "kubectl": {"path": "C:/reviewed/kubectl.exe", "sha256": "REVIEWED_KUBECTL_SHA256", "version": "v1.36.1"}
  },
  "images": {
    "node": {"reference": "kindest/node@sha256:REVIEWED_NODE_DIGEST", "id": "sha256:REVIEWED_NODE_IMAGE_ID", "version": "v1.36.1"},
    "base": {"reference": "reviewed-runtime:local", "id": "sha256:REVIEWED_BASE_IMAGE_ID", "version": "bookworm-runtime"},
    "compiler": {"reference": "rust:1.86.0-bookworm", "id": "sha256:REVIEWED_COMPILER_IMAGE_ID", "version": "1.86.0"},
    "postgres": {"reference": "postgres:16.15-alpine", "id": "sha256:REVIEWED_PG_IMAGE_ID", "version": "16.15"}
  },
  "binaries": {
    "taskloom": {"path": "C:/reviewed/linux/taskloom", "sha256": "REVIEWED_CLI_SHA256"},
    "admin": {"path": "C:/reviewed/linux/multiuser_host", "sha256": "REVIEWED_ADMIN_SHA256"},
    "cli_build_witness": {"path": "C:/reviewed/cli-witness.json", "sha256": "REVIEWED_WITNESS_SHA256"}
  },
  "source": {
    "root": "C:/reviewed/source",
    "manifest": "C:/reviewed/source-bundle/source-manifest.json",
    "manifest_sha256": "REVIEWED_MANIFEST_SHA256",
    "commit": "REVIEWED_40_HEX_COMMIT"
  },
  "guard_paths": [{"path": "C:/", "minimum_free_gib": 5}]
}
```

先完成并冻结 spec 的独立审阅记录，再使用该记录里的外部期望 hash 执行。不要在
同一次 admission 中从尚未验证的 spec 现算“期望 hash”并立即信任它。

```powershell
python examples/operations/kubernetes_local_accept.py `
  --spec C:/reviewed/run-spec.json `
  --spec-sha256 EXTERNALLY_REVIEWED_SPEC_SHA256 `
  --out C:/private/kubernetes-accept-NEW
```

控制器对新输出盘要求至少5GiB可用空间，额外 `guard_paths` 的每项门槛为3–1024GiB。
它在每个有界控制命令开始前检查空间；这不是硬磁盘配额或持续监测，宿主仍须
确保 Docker data disk 有足够余量。kind cluster/node、namespace、测试 token 和
私有 KUBECONFIG 每轮新建；Kubernetes API 仅绑定 `127.0.0.1`。

## 验收内容与退出结果

总阶段固定为 `preflight`、`fixture_compile`、`image_build`、`cluster_create`、
`nodes_ready`、`image_load`、`helm_controls`、`application`、`evidence_export`、
`owned_cleanup` 共10项。应用检查固定17项，Helm 正负控制固定6项。发生失败时
保留 `failed`/`not_run` 和分母，不删除失败记录。只有全部通过才返回0和
`passed_local_components_only`，否则返回非零。

应用检查覆盖真实 PG readiness、冷启动不隐式 DDL、显式 schema3 migration、
两个 API/两个 worker、四个 Pod 的 CLI/admin 字节、health 脱敏、401/403 权限边界、
共享 SQL catalog、直接执行409拒绝、替换前后队列任务完成、空闲 worker 新 UID、
两 API 即时 token 撤销、禁用 queue 后两 API readiness503，以及明确的 fixture 标签。
最后的503是预期负向控制。Helm 控制包含正常渲染/显式迁移成功，以及迁移顺序、
worker容量、grace和操作符注入的拒绝；负向控制的非零退出属于通过证据。

本次公开入口另起新目录真实执行的结果见
[独立 CLI 回执](acceptance/kubernetes-local-cli-20261129-v1.json)：10/10阶段、
17/17应用、6/6 Helm，通过后导出日志并清理。它与早前私有 as-run 结果分开记录，
旧脚本成功不能自动认证公开入口，旧环境失败也没有被覆盖。

无 Docker/Kubernetes/网络的 admission 验证可单独运行：

```powershell
python tests/kubernetes_local_accept.py
```

## 私有输出、清理和适用边界

`private/`、原始日志、KUBECONFIG、Secret、token、数据库、归档及整个输出目录都
应由宿主私有 ACL 保护，不能直接公开。仅将审阅过的状态、计数、工具/源码/产物
hash与限制写入脱敏回执；checksum 不会使包含凭据的原文适合发布。

删除前导出自己的 node/app logs，并复核已记录的精确 node ID、cluster label 和
image ID；helper 删除也需 ID、owner label、image 一致。只删除本轮资源，复核
无 owned node 残留且全局 KUBECONFIG hash 不变。不 prune 用户缓存，保留新构建
镜像和私有诊断证据；这些镜像不是运行服务。归属不符时拒绝删除并报告失败。

以下能力需单独验收，本地成功不能替代：

- 两个 kind Docker node 位于同一物理宿主；本次四个应用 Pod 都在同一个 worker
  node，不证明多主机容错。默认 kindnet 不强制 NetworkPolicy，未验证网络隔离。
- worker 是同一镜像的已知空闲 Pod 替换，不是二进制滚动升级、PDB eviction、
  零停机或生产 SLO 测试。
- PostgreSQL 使用本轮专用 `emptyDir`，没有持久化、HA或备份恢复认证。
- SQL token/role/revoke 是程序化验收，不证明外部组织 IdP、真实浏览器或人类验收。
- 模型仅为127.0.0.1测试 sidecar，无云模型请求，不证明真实模型质量或厂商互操作。
