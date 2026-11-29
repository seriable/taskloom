# 跨项目工作台

**中文** | [English](project-console.en.md) | [文档首页](README.md)

SQL 服务宿主显式配置 `console:true` 后，`/console` 增加“我的项目与运行概览”。
输入用户 Bearer，或使用宿主配置的网页登录，点击“列出我的项目”，再选择项目。
切换项目会重新检查身份和该项目角色；更换令牌、断开连接和刷新 SSO 后会清除
页面中的项目数据、旧响应、私有内容和草稿。令牌只在页面内存保存。

目录是 **只读入口**。项目内的提交、审批、知识库维护等操作继续由原项目 API
分别授权，某个项目的 Operator 不会成为其他项目或全局管理员。用户与成员关系
仍由受信宿主的 SQL SDK/CLI 管理，没有新增公开身份管理写接口。

| 接口 | 返回范围 |
| --- | --- |
| `GET /api/projects` | 宿主已注册且当前用户有读取权限的项目、角色和 API 路径 |
| `GET /api/projects/overview` | 上述项目加现有脱敏队列/额度快照；读取失败明确为 unavailable |

两者使用与项目 API 相同的 Bearer/OIDC 验证及 cookie bridge。Bearer 请求显式不带
浏览器 cookie，避免把两个主体混用。SQL 身份在请求开始和读取后重新验证，发布前
逐项目重新核对成员关系；没有权限的宿主项目和未注册的成员项目均不出现在目录。
响应不包含配置路径、数据库 URL、凭据、其他用户、任务正文或私有对话。

上限为宿主注册的 64 个项目，每项目快照最多读取原队列的 1000 个 job。单项目
快照有 3 秒边界，总请求有 30 秒边界；超出范围返回失败，不把截断样本称为完整
总量。快照是多次读取，**不是跨项目/跨记录一致的事务快照**，也不触发模型、
embedding、工具、worker 或自动遥测外发。`console:false` 的宿主不挂载目录。

共享 SQL 登录支持显式“刷新当前 SSO 会话”。按钮先读取当前 CSRF 和精确 generation，
再发送空 body 的 `POST /auth/refresh`；不自动刷新、重试或复用失败的旧请求。
成功后清空页面并重新选择项目。完整的存储、硬到期、unknown 与注销边界见
[登录服务](login-service.md)。

本地控制分别见 `tests/app_project_catalog.rs` 的真实 HTTP/SQLite/PostgreSQL
测试和 `node tests/team_console.js` 的页面行为测试。后者在受控 DOM 中执行真实
JS，不能替代真实浏览器、组织 IdP、生产 TLS 或大规模控制面验收。
