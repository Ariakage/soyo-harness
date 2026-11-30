# 2026-11-29 多 Agent 编排与 Goal 领域代码审查报告

## 1. 审查基线

- 审查日期：2026-11-29。
- 审查对象：`main` 分支提交 `ea8d3f2c4e4dd884f986b0214f655f206656ad30`（`test(cli): crash the helper executor before the CLI in background recovery`）。
- 审查范围：0.3.0 之后各批次的多 Agent 编排与 Goal 领域——D-109（`max_depth` 可配置多层委派，`285c85b`）、D-110（持久子 Agent，`a1c47dc`/`80f3d11`/`cf9cee2`/`f647e7b`）、D-111（Goal `auto_chain`，`4f8c187`）、D-112（Goal 步骤委派持久子 Agent，`79a5059`/`6b39d45`/`d4a0c03`），以及与之交叉的 D-104（MCP SEP-2663 tasks opt-in，`251315b`）与 D-097（统一凭据与 scoped grant，`abc870c`，含 `9cb0acb` 远程令牌）。实现代码约 16,000 行（`crates/soyo-core/src/subagent/`、`goal*.rs`、`mcp/tasks.rs`、`credentials*.rs`、`crates/soyo-app/src/goal.rs`、`subagent_jobs.rs`、`task_queue.rs` 与 CLI 适配层）。
- 审查方法：精读上述路径与决策记录、设计文档（[subagents](../subagents.md)、[goal](../goal.md)、[mcp](../mcp.md)）；对决策声明的不变量逐条对照实现与调用图（含全文检索确认「契约存在但无执行路径」的条目）；用临时 Git 仓库实验验证 worktree／ignore 语义；运行相关测试套件确认基线。对可疑设计缺口由多路独立细读交叉核对，关键发现均由本报告作者复核原始代码后采信。
- 平台：macOS 27.2，arm64。未在 Linux、Windows 上实测。
- 工作区：审查开始时工作区干净。本报告是唯一新增的仓库文件；语义验证脚本位于 `/tmp`，未入库。
- 编号：本报告使用 `G-xx`（Goal／编排领域），与同日其他领域报告的 `X-xx`、上轮报告的 `R-xx` 及功能编号区分。

## 2. 结论摘要

这一批增量的架构主干是成立的，逐条核实为真的不变量见第 5 节：非提权派生的根重映射与 `enforce_roots_in_bypass` 单向收紧、进程内预算与工具计数沿委派链向顶层汇总、`SubtreeCounters` 跨层共享配额、`SubagentCancel` 整树传播取消、PLAN 切态先取消 mutating 子代再进屏障、merge 的符号链接防护与「任一冲突零写入」、Goal 的 verifier 闭环与指纹逐迭代重检、持久 job 的 reopen 路径校验与 finish 单事务、`waiting_unknown` 在正常路径上绝不自动重放。

问题在于这批增量把「单进程内受监督的临时子 Agent」扩展成「跨进程续跑的持久任务＋自动 Goal 链＋scoped 凭据授予」之后，多条在单进程内成立的边界在新路径上断裂，且测试覆盖恰好避开断裂点：

- **凭据领域（D-097）**：`api_key_ref` 的 scope 构造在字符集校验阶段必然失败，功能从未端到端工作（G-01）；`[[credentials.grants]]` 配置授予没有任何运行路径物化（G-02）；`server_id` 不参与 grant 校验，`Subagent`／`Profile` 两个 run kind 无任何求值调用（G-03）。D-097 声明的 scoped-grant 模型实际上只有 stdio 注入与远程令牌两条执行路径，且每一处失败方向都是 fail-closed——用户按文档写出的精细授予规则被静默粗化。
- **编排领域（D-109 至 D-112）**：持久 merge／diff 路径用空保护集重建策略，工作区内 `.soyo/local` 等项目控制目录失去合并防线（G-05）；嵌套持久委派的 worker 从原始配置重建策略，中间层收窄与规则重映射全部丢失（G-06）；暂停／恢复与脏副本重试共同架空 `waiting_unknown` 的隔离语义（G-07、G-08）；Goal 预算对委派子 Agent 只是事后记账而非实时约束（G-09）。
- **MCP tasks（D-104）**：`mcp_cancel_task`／`mcp_respond_task` 在内建操作白名单处被结构性拒绝，任何模式任何权限下都无法执行——写路径整体死代码（G-15）；`tools/call` 接受任务句柄时不校验 server 能力，fail-open 方向违反对称门控契约（G-16）。该功能端到端不可用，但测试全部通过，因为没有任何测试经真实派发链驱动这些工具。

共确认 26 项问题：无 P0，8 项 P1，11 项 P2，7 项 P3。

| 编号 | 级别 | 问题 | 验证 |
| --- | --- | --- | --- |
| G-01 | P1 | 模型 profile `api_key_ref` 永远无法解析：scope 的 server id 含 `.`，必被字符集校验拒绝 | 代码阅读（确定性） |
| G-02 | P1 | `[[credentials.grants]]` 配置授予仅在 `grant-list` 时物化，运行路径从不加载 | 代码阅读（全文检索） |
| G-03 | P1 | `CredentialGrant.server_id` 不参与校验；`Subagent`／`Profile` run kind 无任何求值路径 | 代码阅读（全文检索） |
| G-04 | P1 | system（Keychain）后端下 OAuth 刷新把令牌明文写回文件记录，此后永远解析出旧令牌 | 代码阅读 |
| G-05 | P1 | 持久 merge/diff/收尾 diff 用空保护集重建策略，工作区内 `.soyo/local` 等项目控制路径可被合入覆写 | 代码阅读 |
| G-06 | P1 | 嵌套持久委派的 worker 从原始配置重建策略，中间层收窄与 deny 规则重映射全部丢失 | 代码阅读 |
| G-07 | P1 | `pause`→`resume` 与 `blocked`→`pause`→`resume` 可重排 unknown 血统的任务，绕过 `resolve --retry` 门 | 代码阅读 |
| G-08 | P1 | `resolve --retry` 在脏副本上以全新会话重跑，前代未确认副作用被当作本代成果干净合入 | 代码阅读 |
| G-09 | P2 | 委派 Goal 步骤的子 Agent 不受 Goal 预算实时约束，review/compaction 请求完全不计入 | 代码阅读 |
| G-10 | P2 | 配置工作区外 `additional_roots` 后，未收窄的隔离／只读子 Agent 构建必然失败；继承语义本身自相矛盾 | 代码阅读 |
| G-11 | P2 | worker 租约 owner 只用毫秒时间戳，同毫秒启动的两个进程互相顶替所有权 | 代码阅读 |
| G-12 | P2 | worker 运行时错误让任务卡在 Running 直到人工 recover；确定性装配失败死循环烧尝试 | 代码阅读 |
| G-13 | P2 | `finish_subagent_attempt` 整体覆盖 job，并发 operator 的 discard 等变更被回滚 | 代码阅读 |
| G-14 | P2 | `rotate_secret` 与 `revoke` 竞态可把记录写成「已撤销＋有材料」矛盾态，整库 list/verify 永久失败 | 代码阅读 |
| G-15 | P1 | `mcp_cancel_task`/`mcp_respond_task` 被内建操作白名单结构性拒绝，任何模式下都无法执行，写路径整体失效 | 代码阅读（确定性） |
| G-16 | P1 | `tools/call` 接受任务句柄时只查 client opt-in 不查 server 能力，对称门控契约 fail-open | 代码阅读 |
| G-17 | P2 | 任务终态 result/error 绕过全部输出投影，server 可控的未截断 JSON（含 base64）直入模型上下文 | 代码阅读 |
| G-18 | P2 | Goal 租约无 fencing：进程暂停后租约被夺走，恢复后两 worker 可并发驱动同一链 | 代码阅读 |
| G-19 | P2 | merge 逐文件写入无跨文件原子性，崩溃后部分落盘且零记录；TOCTOU 窗口内父文件被覆盖不重检 | 代码阅读 |
| G-20 | P3 | `mcp_respond_task` 不校验应答键属于 server 声明的 outstanding 集合；input request 载荷被投影丢弃，应答必然盲填 | 代码阅读 |
| G-21 | P3 | Git worktree 分叉静默丢弃被 ignore 的未提交文件；与目录拷贝回退语义不一致 | 实验复现＋代码阅读 |
| G-22 | P3 | 委派步骤 verifier 活跃时间重复计数；持久重试重置单代预算；任务句柄缺 server 标识 | 代码阅读 |
| G-23 | P3 | `soyo task` 部分子命令可跨 kind 操作 subagent 行（load-bearing 的语义漏洞） | 代码阅读 |
| G-24 | P3 | 委派子 Agent 的 exec 环境继承宿主全部秘密变量；脱敏不保护 exec 输出 | 代码阅读 |
| G-25 | P3 | `max_depth ≥ 2` 时 Goal 委派子 Agent 可再生成脱离 Goal 的持久孙代；持久链无链式配额 | 代码阅读 |
| G-26 | P3 | 文档与实现偏差汇总（login 启用要求、task kind 过滤、TUI 复刻授权、注册不可卸载等） | 代码阅读 |

修复顺序建议：G-15／G-16（MCP 写路径生死与对称门控，同属 D-104 验收盲区）与 G-01／G-02／G-03（grant 契约的执行路径）优先；随后 G-05／G-06／G-07／G-08（持久编排核心不变量）；G-04、G-14 为凭据存储正确性；G-09、G-18 需要契约层面的预算与 fencing 决策。G-10、G-11、G-12、G-13、G-19 可合为一批 worker/merge 加固。

## 3. 优先级定义

沿用 2026-11-19 报告的定义：

- **P0**：可直接突破安全边界（沙箱外执行、越权写入受保护数据）或造成不可恢复的数据损坏。
- **P1**：在常见使用方式下造成错误执行、数据错写、静默行为改变，或违反已确认的安全／产品契约。
- **P2**：在特定条件下导致拒绝服务、资源泄漏、功能失效或发布失败；存在明确修复路径。
- **P3**：一致性、可维护性、显示或文档问题，不直接影响安全与正确性。

本轮无 P0。G-15（`mcp_cancel_task`/`mcp_respond_task` 结构性不可达）考虑过 P0：它使 D-104 声明的任务生命周期管理能力完全不存在，server 端长任务不可控悬挂。但其方向是 fail-closed 的全面拒绝——不越权、不写错数据，符合 P1「违反已确认的安全／产品契约」而非 P0「突破安全边界」，与上轮 R-03 的定级口径一致，故定为 P1；修复优先级仍列批次首位。

## 4. 发现详情

### P0

无。重点排查过的候选：(1) 持久 merge 是否可写入宿主保护路径——工作区外的 data/state/credentials 目录经 `validate_relative_workspace_path` 的相对路径约束无法到达，工作区内项目控制路径的缺口定为 P1（G-05）；(2) 嵌套持久孙代是否可越权写顶层工作区——其 merge 目标始终是中间层副本，再经中间层的三方检测回合，收紧丢失定为 P1（G-06）而非直接突破；(3) MCP 任务写路径——结构性不可达，见 G-15。

### P1

#### G-15 `mcp_cancel_task`/`mcp_respond_task` 被内建操作白名单结构性拒绝，永远无法执行

- **位置**：[permissions.rs](../../crates/soyo-core/src/permissions.rs) L192–L219（`Operation::registered`）；[registry.rs](../../crates/soyo-core/src/registry.rs) L520–L527（效应分类）；[runtime_services.rs](../../crates/soyo-core/src/runtime_services.rs) L1493–L1501（注册）。
- **问题**：两个工具以 `ToolSource::Builtin`＋`ToolEffect::ExternalUnknown` 注册，但 `Operation::registered` 的内建白名单只有 `WebRead | BrowserRead | BrowserWrite | ExternalReadOnly`——`ExternalUnknown` 不在其中。模型对这两个工具的任何调用都在派发授权阶段以 `invalid_args` 死亡，**任何模式、任何权限、任何配置下都不可达**。D-089 的内建能力工具恰好全是 `ExternalReadOnly`，所以这条白名单缺口从未被触发；D-104 是第一个 `ExternalUnknown` 内建工具，无人把白名单同步扩展。
- **失败场景**：opt-in 开启、server 通告能力、任务物化、模型经 `mcp_get_task`（`ExternalReadOnly`，可用）看到 `input_required` 后调用 `mcp_respond_task`——硬错误；调用 `mcp_cancel_task`——硬错误。server 端任务永远无法取消或应答，宿主对其生命周期完全失控。
- **测试盲区**：唯一的运行时测试 `runtime_task_tools_only_register_when_opt_in_and_advertised`（tests/mcp_extensions.rs L1306 起）只断言目录中**出现工具名**，模型立即返回完成、从不派发；线级测试直接调 `McpClient` 方法绕过派发层。11/11 通过恰恰因为没有任何测试走真实派发链。
- **建议**：白名单纳入 `ExternalUnknown`（PLAN 拒绝与 auto 模式模型审核路径已经按效应正确处理，见第 5 节）；补充「经 dispatcher 派发 `mcp_cancel_task`/`mcp_respond_task`」的端到端测试。注意 G-16 应一并修复，否则修复白名单后门控仍不完整。
- **验证状态**：代码阅读，逻辑确定性。

#### G-01 模型 profile `api_key_ref` 永远无法解析

- **位置**：[lib.rs](../../crates/soyo-app/src/lib.rs) L185–L198；[credentials.rs](../../crates/soyo-core/src/credentials.rs) L156–L160；[registry.rs](../../crates/soyo-core/src/registry.rs) L364–L370。
- **问题**：profile 凭据解析用 `profile.<name>` 作 scope 的 server id，而 `valid_server_id` 只允许字母数字、`_`、`-`，`.` 必被拒绝。`for_mcp` 构造时即校验，任何配置 `api_key_ref` 的 profile 在首次构建模型时必然以 `credential_scope` 失败。该功能从未端到端工作；`api_key_ref` 与 `api_key_env` 互斥校验还会把用户推向这条必死路径。
- **建议**：server id 改用合法字符（如 `profile-<name>`）并同步 grant 文档，或放宽校验；补端到端测试。
- **验证状态**：代码阅读，逻辑确定性。

#### G-02 `[[credentials.grants]]` 配置授予只在 `grant-list` 时物化

- **位置**：[credentials_commands.rs](../../crates/soyo-cli/src/credentials_commands.rs) L256–L283、L473（唯一调用点）。
- **问题**：D-097 承诺「`[[credentials.grants]]` 提供宿主配置授予」，但全仓库只有 `soyo credentials grant-list` 会把配置写入 `<credentials>/grants/`。运行时装配、helper、MCP 注入都不物化。用户按文档配置后注入仍以 `credential_grant_denied` 失败；而一旦任何人运行过 `grant-list`，授予持久残留，`grant-revoke` 后下次 `grant-list` 又重新物化——撤销永不生效。读命令携带隐蔽写副作用。
- **建议**：运行时装配时统一物化并明确幂等语义，或删除配置面；`grant-list` 不得写库。
- **验证状态**：代码阅读（全文检索确认唯一调用点）。

#### G-03 `server_id` 不参与 grant 校验；`Subagent`／`Profile` run kind 无求值路径

- **位置**：[grants.rs](../../crates/soyo-core/src/credentials/grants.rs) L99–L127、L342–L356；全文检索 `resolve_granted` 仅 [runtime_services.rs](../../crates/soyo-core/src/runtime_services.rs) L1848（`GrantRunKind::Tool`）与 [remote.rs](../../crates/soyo-core/src/credentials/remote.rs) L185（`GrantRunKind::Remote`）。
- **问题**：`applies` 检查 kind、过期、tools、workspace，从不检查 `server_id`；`check` 签名没有该参数。stdio 注入把 server 名当作 **tool 过滤参数** 传入，`tools` 集合的实际语义是「server 名」而非工具名。`GrantRunKind::Subagent` 与 `Profile` 无任何求值调用——子 Agent 运行时不装配 MCP（supervisor.rs L946–L997 的 `RuntimeSetup` 无 `with_mcp_settings`），profile 解析走未授权 `resolve_sync`（且因 G-01 本不可达）。D-097 的 `run_kinds{tool,subagent,profile}` 三元分类中两个是死契约。
- **建议**：`applies`/`check` 落实 server_id 校验并明确 tools 语义（server 名或工具名，同步文档）；profile 解析接入 `resolve_granted*` 或删除死 kind。
- **验证状态**：代码阅读（全文检索）。

#### G-04 system 后端下 OAuth 刷新明文落盘并分裂

- **位置**：[oauth.rs](../../crates/soyo-core/src/credentials/oauth.rs) L41–L86；[file.rs](../../crates/soyo-core/src/credentials/file.rs) L544–L596。
- **问题**：`McpCredentialStore`（rmcp SDK 桥）三个方法全部绕过 `MaterialBackend` 直写文件后端的 inline 材料。`backend = "system"` 时：`load` 读不到 material → OAuth 恢复永远失败、每次重新登录；`save` 把新 access/refresh token 明文写进 0600 JSON 记录——正是「绝不静默回退明文」承诺的反面；此后 `resolve` 走 Keychain 读旧令牌，新令牌躺文件里，永久分裂。
- **建议**：三方法改经 `MaterialBackend`；为 system 后端补真实平台回归。
- **验证状态**：代码阅读（feature 门控，未实测 Keychain）。

#### G-05 持久 merge/diff/收尾 diff 用空保护集，工作区内项目控制路径可被合入

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L157–L159（diff）、L204–L206（merge）、L699–L700（worker 收尾 diff）；对照 [supervisor.rs](../../crates/soyo-core/src/subagent/supervisor.rs) L1766/L1806（会话内路径用完整保护集）。
- **问题**：`Policy::new` 的 `host_protected` 永远从空集开始，宿主保护路径（data/state/credentials 目录、`AGENTS.md`、`.soyo/local` 等）是运行时经 `protect_host_paths`/`with_private_paths` 注册的。持久 job 的 CLI merge、CLI diff 与 worker 收尾 diff 都重新 `Policy::new(...)` 再取 `protected_paths()`——**恒为空集**。后果分两层：
  1. 工作区外的宿主目录（`~/.soyo` 等）：merge 目标路径必须经 `validate_relative_workspace_path`（拒绝 `..`、绝对路径），够不到，不受影响——fork 拷贝时这些路径也被排除。
  2. 工作区内的项目控制路径（`<ws>/.soyo/local`、`<ws>/.saya/local` 及任何受保护的工作区内路径，见 [lib.rs](../../crates/soyo-app/src/lib.rs) L840–L845 与 L878–L880）：fork 时因 protected 不含它们而进副本，子 Agent 可在副本中修改，merge 时 `path_overlaps_protected` 检查落空，`validate_relative_workspace_path` 只拦 `.git`——**`soyo subagent merge` 会把子 Agent 对 `.soyo/local` 的修改合入父工作区**，污染该工作区之后所有会话的项目指令／本地配置。会话内 merge 路径无此问题，这是持久路径独有的回归，而 CLI 恰是持久 job 的主要管理界面。
- **建议**：持久路径重建与宿主一致的 protected 集合（复用 `configure_host_sandbox`＋`with_private_paths` 的来源），或把有效 protected 清单随 job 落库并在 reopen 时校验。
- **验证状态**：代码阅读。

#### G-06 嵌套持久委派丢失全部规则重映射与中间层收窄

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L401–L424；[permissions.rs](../../crates/soyo-core/src/permissions.rs) L909–L947。
- **问题**：worker 重建孙代策略时，在孙代 `parent_workspace`（中间层 scratch 副本）上用**原始配置**全新编译 `Policy` 再单次派生。两重丢失：
  1. 顶层配置的 `deny`/`ask` 规则 glob 指向原始工作区绝对路径；`derive_for_subagent` 的规则重映射只对匹配**直接父工作区前缀**的 glob 复制一份。孙代的父工作区是 scratch A，原始规则的 glob 不匹配，继承后在整个 scratch B 内命中不到任何路径——**孙代副本内的 `secrets/**` 等 deny 规则全部失效**，而副本内容是中间层完整拷贝（fork 只排除 protected，不排除 deny 覆盖的路径）。中间层无权读的文件，孙代可读写并经 merge 链二路传回顶层（逐层三方比对内容自 fork 未变，不冲突）。
  2. 中间层 `allowed_paths` 收窄同样丢失（孙代只按自己存储的 paths 在完整副本内收窄）。
- **前提**：`max_depth ≥ 2` 且嵌套持久 spawn；默认 `max_depth = 1` 与 Goal 委派第一层不受影响。进程内链无此问题（逐层从直接父策略派生）。D-109「任何一层都无法把被收紧的边界重新放宽回祖父级」在持久路径被违反。
- **建议**：job 落库有效根集与规则快照（或禁止嵌套持久委派并写入决策）；worker 按存储重建而非从原始配置重编译。
- **验证状态**：代码阅读（实现者工作笔记自述一致，且实际影响比笔记所述更宽）。

#### G-07 pause→resume 链可重排 unknown 血统的任务，绕过 `resolve --retry` 门

- **位置**：[store.rs](../../crates/soyo-core/src/task_queue/store.rs) L992–L1022（transition 规则）、L940–L941（finish 时 Paused 覆盖）、L1159 起（resolve_unknown）；[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L655–L671（控制轮询）。
- **问题**：`Running`→`Paused` 合法，worker 轮询看到 Paused 即取消运行时；`finish_attempt_inner` 把取消标记为 dispatch `unknown`，但随后 `requested_status == Paused` 把记录覆盖回 `Paused`。`Paused`→`Queued` 合法且清除 `last_run_id`/`failure`——一次完整的「中断→重排」不经过 `resolve --retry`。同理 `waiting_unknown` 经 `resolve`（不带 --retry）进 `Blocked` 后，`Blocked`→`Paused`→`Queued` 两步重排。D-110 与 subagents.md L89 的「unknown 绝不自动重放、唯一重排入口是显式 resolve --retry」在 operator 路径上有完整 loophole。注意该路径目前还是 load-bearing 的：`soyo subagent` 根本没有 pause/resume 子命令，唯一的暂停途径就是跨 kind 的 `soyo task pause`（G-23）。
- **建议**：明确语义——operator 显式中断后的重排是否应视为确认？若是，写入决策并让 resolve 语义统一；若否，`Paused`→`Queued` 对 subagent kind（或 unknown 血统）拒绝。为 subagent 补齐 pause/resume 命令或禁止暂停 running job。
- **验证状态**：代码阅读。

#### G-08 `resolve --retry` 在脏副本上以全新会话重跑，前代副作用被干净合入

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L613（reopen 原 scratch）、L319–L345（`child_session` 全新历史）。
- **问题**：重试不重置副本到基线，也不检查副本与基线的偏离；新会话只含原始任务文本，不知道副本已被前代修改。merge 三方比对无法区分「前代僵尸写入」与「本代写入」——`waiting_unknown` 存在就是为了隔离的未确认副作用，被重试静默收养并可流入父工作区。进程内路径无此问题（`subagent_message` 延续同一会话）。
- **建议**：重试前从 baseline 重置副本，或副本偏离干净 fork 态时拒绝重试并要求显式 merge/discard；至少把「重试不重置副本」写入文档。
- **验证状态**：代码阅读。

#### G-16 `tools/call` 接受任务句柄时不校验 server 能力，对称门控 fail-open

- **位置**：[mcp.rs](../../crates/soyo-core/src/mcp.rs) L1009（`CallToolResponse::Task(created) if self.tasks_enabled`）对照 [tasks.rs](../../crates/soyo-core/src/mcp/tasks.rs) L207/L240/L288（`get`/`cancel`/`respond` 的双层校验）。
- **问题**：D-104 与 mcp.md 要求「未通告 server 与未 opt-in 配置任一为假都失败关闭」。`tools/call` 的接受门只查 client opt-in，不查 `server_capabilities().tasks`。opt-in 开启时，未通告能力的 server（或恶意 server）返回任务形结果，宿主以 `ok: true` 接收并引导模型轮询——但该 server 上 `tasks/get` 永远 `mcp_unsupported`，任务结果永久不可知，且此时三个宿主工具可能根本没注册（注册要求有 server 通告）。mcp.rs L1034 的错误文案（"unadvertised task"）表明设计意图存在，实现门控缺失。
- **建议**：接受门加 `self.server_capabilities().tasks` 对称校验；补 opt-in-on＋server 未通告的 `tools/call` 测试。
- **验证状态**：代码阅读。

### P2

#### G-09 委派 Goal 步骤的子 Agent 不受 Goal 预算实时约束，review/compaction 请求不计入

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L452–L470、L729–L731；[goal.rs](../../crates/soyo-app/src/goal.rs) L779–L789、L646–L667；对照 [store.rs](../../crates/soyo-core/src/goal/store.rs) L1091–L1099（直接步骤计入 review/compaction）。
- **问题**：进程内子 Agent 经 `SharedBudget::child` 向父 Run 实时扣减；持久子 Agent 的 worker 独立装配，限额取全局 config 与 subagent 限额的较小值，**Goal 预算不参与**——只在子 Agent 返回后经 `budget_exhausted` 复查。`finish_subagent_attempt` 只落库 execution 计数与用量；`delegated_metrics` 把 review/compaction 清零。持久子 Agent 触发 auto-compaction／审核的模型请求不进任何预算。
- **失败场景**：`max_model_requests = 5` 的 Goal，委派子 Agent 按默认限额可发 32 次请求、128 次工具调用，超限事实在完成后才被发现。goal.md L169 的「Goal 总预算累计模型请求（含 review／plan／compaction）」对委派步骤不成立。
- **建议**：spawn 时按 Goal 剩余预算封顶 `RuntimeLimits`；worker 落库并汇总 review/compaction。溢出方向保守，但预算失去硬边界意义。
- **验证状态**：代码阅读。

#### G-10 工作区外 `additional_roots` 使未收窄子 Agent 构建必然失败，继承语义自相矛盾

- **位置**：[permissions.rs](../../crates/soyo-core/src/permissions.rs) L846–L867；[read.rs](../../crates/soyo-core/src/tools/read.rs) L128–L158。
- **问题**：`derive_for_subagent` 对工作区外 additional root 原样继承（注释「父级本来就拥有，不算提权」）。两条后果：
  1. `allowed_paths` 为空（默认）时子策略根集 = `[child_ws, 外部根]`，`ReadTools::new_restricted` 要求全部根在 child workspace 内——**配置了工作区外 additional_roots 后，任何未收窄的子 Agent（含只读）都构建失败**，隔离功能在该配置下整体不可用，报错不指向真实原因。
  2. `allowed_paths` 非空时根集收窄，行为正确；「继承外部根」这条路径要么致命要么不可达，是设计死代码。注意该根对子代原本还是**可写**的（configuration.md L150 将 additional_roots 同时加入逻辑权限根与原生读写根），与 subagents.md L61 的「严格受限于子工作区根目录或指定的相对 allowed_paths 子树」冲突——当前只是因为 `new_restricted` 的失败使放宽不可达。修复方向若选「继承」，必须同时回答可写性问题。
- **建议**：明确语义（外部根只读映射进副本，或不继承）；补「additional_roots＋未收窄 spawn」回归。
- **验证状态**：代码阅读（逻辑推导）。

#### G-11 worker 租约 owner 只用毫秒时间戳，可互相顶替

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L578；[task_queue.rs](../../crates/soyo-app/src/task_queue.rs) 同型。
- **问题**：`owner = format!("subagent-{}", now_ms())`。同毫秒启动的两个 `soyo subagent continue` 进程生成相同 owner；`acquire_lease` 的归属检查对两者都通过，`renew_lease` 互相续期。`begin_attempt` 的 queued 守卫仍防止双重执行，但租约不再唯一标识 worker，削弱了恢复逻辑依赖的所有权不变量（G-18 的 fencing 问题在任务侧的同构表现）。
- **建议**：owner 加入 PID/UUID 分量。
- **验证状态**：代码阅读。

#### G-12 worker 运行时错误让任务卡 Running；确定性装配失败死循环

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L613–L691。
- **问题**：`reopen`/`child_session`/`build_child_runtime` 在 `begin_attempt` 提交 Running 之后执行，任一失败（副本被系统清理、profile 缺失、基线损坏）都直接 `?` 传播——不写 finish，任务卡 `Running` 直到人工 `recover` 标 unknown。这些失败是可证明无副作用的确定性失败，本可安全转 Failed；现状是每次 `resolve --retry`＋`continue` 都烧一次尝试走进同一死胡同。`runtime.run` 本身的错误同样不落库（普通任务路径会转 Failed 记录）。
- **建议**：pre-run 失败直接转 Failed（dispatch 标记失败而非 unknown）；或区分错误类型写 finish。
- **验证状态**：代码阅读。

#### G-13 `finish_subagent_attempt` 整体覆盖 job，并发 operator 变更被回滚

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L724（`job.clone()` 自尝试开始时的快照）、L734。
- **问题**：worker 运行期间 operator 执行 `cancel --discard`：任务转 Cancelled、scratch 删除、`job.discarded = true` 落库；worker 控制轮询取消运行时后，`finish_attempt_inner` 接受 Cancelled 状态并用**尝试开始时的旧 job** 整体覆盖——`discarded` 回滚为 false，记录声称工作区存在，但 reopen 永远 fail-closed。状态机不一致，无法干净检查或再丢弃。
- **建议**：finish 事务内 merge 而非覆盖 job（保留 operator 已写字段），或以 CAS 检测并放弃写入。
- **验证状态**：代码阅读。

#### G-14 `rotate_secret` 与 `revoke` 竞态可永久损坏凭据记录

- **位置**：[backend.rs](../../crates/soyo-core/src/credentials/backend.rs) L336–L354；[file.rs](../../crates/soyo-core/src/credentials/file.rs) L508–L522（`write_inline_material` 不重检 `revoked`）、L222（矛盾态拒绝）。
- **问题**：rotate 先读元数据（锁内）再 `backend.put`（重新拿锁）；两锁之间并发的 revoke 完成后，rotate 把材料写回已撤销记录，形成 `revoked && material.is_some()` 矛盾态。`read_record` 对此报 `credential_corrupt`，`list_metadata` 传播错误——**一条损坏记录使整库 list/verify/后续 revoke 永久失败**，只能手工编辑恢复。多客户端共用 helper 或脚本化管理时并发并非不可能。
- **建议**：`write_inline_material` 写锁内重检 `revoked`。
- **验证状态**：代码阅读（竞态窗口确定存在，未跑并发复现）。

#### G-17 任务终态 result/error 绕过全部输出投影

- **位置**：[tasks.rs](../../crates/soyo-core/src/mcp/tasks.rs) L160–L165（verbatim `Value::Object`）；对照 [projection.rs](../../crates/soyo-core/src/mcp/projection.rs)（常规 tools/call 的截断与二进制省略）。
- **问题**：普通 `tools/call` 结果经投影层：字节上限、文本截断、image/audio/base64 替换为省略元数据。任务终态载荷（`tasks/get` 的 `result`/`error`）原样拷贝——server 可控的最多约 1 MiB（stdio 行上限）任意 JSON 直入模型上下文，含 base64 blob、嵌套控制字符（只有 `status_message` 做了控制字符过滤）与提示注入文本。声明了 `outputSchema` 的工具，直接调用结果有校验，经任务通道返回则无校验。
- **建议**：终态载荷复用投影层（或至少同等字节上限与二进制省略）。
- **验证状态**：代码阅读。

#### G-18 Goal 租约无 fencing，暂停的 worker 恢复后可与接管者并发驱动同一链

- **位置**：[store.rs](../../crates/soyo-core/src/goal/store.rs) L558–L638；[goal.rs](../../crates/soyo-app/src/goal.rs) L1040–L1045。
- **问题**：租约是裸 owner 字符串加过期时间，无 fencing 代次。worker A 被 SIGSTOP／休眠超过 TTL 后，worker B 接管并开始驱动同一 Goal；A 恢复后心跳续租（owner 匹配的裸 UPDATE）可把租约写回自己。`begin_dispatch` 的 revision CAS 与冲突检查让部分写入报错而非防止并发，结果是重复步骤执行尝试与 unknown 结果。笔记本合盖休眠即可触发。
- **建议**：租约加代次并在所有写路径校验；或 worker 启动时对同库活跃 worker 报错。
- **验证状态**：代码阅读（交错后果为推断）。

#### G-19 merge 逐文件写入，崩溃后部分落盘零记录；TOCTOU 不重检

- **位置**：[workspace.rs](../../crates/soyo-core/src/subagent/workspace.rs) L795–L918。
- **问题**：跨文件无事务：任一文件写失败或进程崩溃，已写文件留在父工作区且 receipts 随错误丢失。写前计划阶段的 `pre_parent_sha` 与写时不再核对（post-write 校验的是「写入内容等于子副本」而非「写前父状态未变」）——计划与 rename 之间第三方编辑同文件会被静默覆盖。Goal 委派路径放大后果：worker 崩溃后 dispatch 恢复为 unknown，`resolve --retry` spawn 的新子 Agent 在已含孤儿文件的基线上重跑，「绝不重放未确认副作用」在实践上被绕过，且无记录告诉操作者哪些文件被写过。
- **建议**：merge 计划（目标集＋digest）先持久化，重命名前立即重检父 digest；receipt 逐文件追加落盘。
- **验证状态**：代码阅读。

#### G-20 `mcp_respond_task` 不校验 outstanding 键；input request 载荷被投影丢弃

- **位置**：[runtime_mcp_tools.rs](../../crates/soyo-core/src/runtime_mcp_tools.rs) L588–L640；[tasks.rs](../../crates/soyo-core/src/mcp/tasks.rs) L56–L61、L152–L159、L255–L298。
- **问题**：(1) D-104 与 mcp.md 声称「仅投递 server 列出的 outstanding keys」，实现只校验非空与数量上限，任意键值直接转发，`answerable_keys` 只在投影中作为提示、宿主无状态。(2) 投影只保留 key 与 method，elicitation/sampling 的具体提问内容被丢弃——模型无从知道在答什么，任何应答必然盲填。这与文档的 elicitation 立场（宿主不替用户自动填写）正面冲突：任务通道邀请模型在零用户参与下自动填写确认内容。该设计需要决策，不只是实现修正。
- **建议**：respond 前 `get_task` 核对键集；或更正文档。in-task elicitation 的应答路径需要产品决策（展示为不可信数据？要求用户交互？拒绝应答 elicitation 类键？）。
- **验证状态**：代码阅读。

### P3

#### G-21 Git worktree 分叉静默丢弃被 ignore 的未提交文件

- **位置**：[workspace.rs](../../crates/soyo-core/src/subagent/workspace.rs) L302–L386、L395–L446。
- **问题**：经临时仓库实验确认：`git status --porcelain --untracked-files=all` 永不报告 ignored 文件（无论 `.gitignore` 是否已提交）。父工作区未提交的构建产物、本地配置（常被 ignore）不进副本，与文档 L75「未提交改动对子任务可见并纳入基线」不符，且无提示；目录拷贝回退用 `respect_gitignore = false` 语义相反——同一任务能否看到 ignored 文件取决于父工作区是否是 Git 仓库。嵌套 Git 仓库的内容同样不进副本（porcelain 报 `?? nested/` 但 overlay 跳过非普通文件）。安全方向是保守的（ignored 文件也不会进 merge），属于完整性／可预期性问题。
- **建议**：统一两种分叉的 ignore 语义；至少在文档声明 ignored 文件不进副本。

#### G-22 预算与时间核算的三处偏差

- [store.rs](../../crates/soyo-core/src/goal/store.rs) L1101–L1104/L1136–L1139：委派路径 `metrics.duration_ms` 在 verifier 后取样、已含 verifier 时长，verifier 时间再加一次——活跃时间重复计数，方向保守（提前 limit_reached）。
- [subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L452–L470/L729–L730：持久重试不带 `prior_*` 累计且计数覆盖而非累加，`max_model_requests`/`max_tool_calls` 实为单次尝试上限，N 次重试总量 N 倍，与「单个子 Agent 累计上限」的文档语义不符。
- [mcp.rs](../../crates/soyo-core/src/mcp.rs) L909–L925/[adapter.rs](../../crates/soyo-core/src/mcp/adapter.rs) L85–L94：任务句柄输出不含 server 标识，而三个宿主工具都要求显式 `server` 参数；多 server 场景模型只能靠被截断的工具名前缀猜测，轮询错 server 还会把健康 server 标 Failed。
- **建议**：委派 elapsed 在 verifier 前取样；job 累计用量并在重建时扣减；句柄输出加 `server` 字段。

#### G-23 `soyo task` 部分子命令可跨 kind 操作 subagent 行

- **位置**：[task_commands.rs](../../crates/soyo-cli/src/task_commands.rs) L175–L213；[task_queue.rs](../../crates/soyo-app/src/task_queue.rs) L123–L130（仅 list/continue 过滤）。
- **问题**：`status`/`pause`/`resume`/`cancel`/`resolve` 无 kind 校验。`status`/`cancel`/`resolve` 语义与 subagent 命令等价，无害；`pause`/`resume` 是 G-07 loophole 的入口，也是目前唯一暂停途径（load-bearing）。文档 L113「`soyo task` 只处理普通 task」不成立。
- **建议**：store 层 transition/resolve 增加 kind 校验；CLI 统一拒绝跨 kind id，并为 subagent 补齐生命周期命令。

#### G-24 委派子 Agent 的 exec 环境继承宿主全部秘密变量

- **位置**：[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L478–L487。
- **问题**：exec 子进程确实以 `env_clear`＋显式 env 启动，但传入的 env 是宿主完整环境快照，含所有以环境变量形式存在的模型 API 密钥。子 Agent 运行 `env` 即可读出明文；脱敏只影响工具结果展示，无法阻止写入文件或随网络外发。此问题顶层 exec 同样存在，但 D-110/D-112 把 exec 能力扩到父 run 结束后仍存活的持久子 Agent 与自动 Goal 链，暴露面随编排放大。
- **建议**：子 Agent exec 环境默认剔除 `secret_env_names`，需要时经显式授予注入；或在 subagents.md 风险节声明。

#### G-25 深度与配额的两个结构性放大

- [goal.rs](../../crates/soyo-app/src/goal.rs) L813（`parent_depth: 0`）＋[subagent_jobs.rs](../../crates/soyo-app/src/subagent_jobs.rs) L543–L549：`max_depth ≥ 2` 时 Goal 委派子代可再 spawn 持久孙代，owner 是子代临时会话，Goal 的取消、预算、merge 全部不可见，Goal 完成后孙代仍在对嵌套副本读写。默认 `max_depth = 1` 不可达。
- 持久 spawn 不计入 `max_concurrent`/`max_total`（设计如此，subagents.md L87），但深度 1 的持久子代可扇出无限持久孙代，各自在新进程、新计数器下运行——持久链不存在链式配额，深度是唯一约束。建议写入决策记录明示取舍。
- **建议**：Goal 委派场景显式关闭子代的持久 spawn 能力，或把孙代纳入 Goal 清理范围。

#### G-26 文档与实现偏差汇总

- [mcp.md](../mcp.md) 称 login 不要求启用 server——[credentials_commands.rs](../../crates/soyo-cli/src/credentials_commands.rs) L215–L220 的 `http_settings` 过滤 `enabled`，实际要求。
- [subagents.md](../subagents.md) L113 称 `soyo task` 只处理普通 task——`pause`/`resume`/`cancel`/`resolve` 未过滤（G-23）。
- [subagents.md](../subagents.md) L75 称未提交改动对子任务可见——ignored 文件例外（G-21）。
- [goal.md](../goal.md) L169 称预算累计 review/compaction——委派步骤不计（G-09）。
- [mcp.md](../mcp.md)/D-104 称 respond 键经 outstanding 校验——未实现（G-20）。
- D-097 称 `server_id` 为 grant 维度、revoke 三步原子、profile 经 `resolve_sync` 可用——均有差距（G-01、G-03；revoke 非原子见 backend.rs L302–L313：grant 清理失败被 `Err(_) => 0` 吞掉，审计行记录不实）。
- TUI `/goal start` 手工复刻 `authorize_auto_goal`（[controller/goal.rs](../../crates/soyo-tui/src/controller/goal.rs) L480–L520 对照 [goal.rs](../../crates/soyo-app/src/goal.rs) L1799–L1835）——当前等价，共享层后续加固不会传播。
- MCP tasks／resources／prompts 注册单向无卸载（[runtime_services.rs](../../crates/soyo-core/src/runtime_services.rs) L1444–L1501），server 断开后工具滞留、句柄成僵尸；注册部分失败时 latch 错位可致每次 refresh 重复注册报错。
- `status_message` 处理：含任一控制字符即整条丢弃（[tasks.rs](../../crates/soyo-core/src/mcp/tasks.rs) L137–L141，`\n`/`\t` 也算），与 D-104「去控制字符」的字面不符——方向安全但与文档不一致。
- **建议**：随修复同步；不修复的项在文档更正为实际语义。

## 5. 已核查且未发现问题的边界

- **非提权派生主链（进程内）**：`derive_for_subagent` 把工作区内根重映射进子工作区；`allowed_paths` 逐项校验必须落在子工作区、父映射根内且非保护路径；`enforce_roots_in_bypass` 一旦置位不可回退并沿链传播；父级 `deny`/`ask` glob 按前缀重映射进子副本继续生效（tests.rs L198–L283 有针对性测试）。
- **写工具的结构性约束**：`write_file` 目标经 `files.resolve` 必须落在 cap-std 根句柄内，根之外的路径在文件系统能力层被拒，不依赖策略评估顺序。
- **预算沿链汇总（进程内）**：`SharedBudget::child` 的 `consume` 链到顶层父 Run；`with_parent_tool_budget` 共享原子计数器；`SubtreeCounters` 的 `max_concurrent`/`max_total` 跨层共享，`RunningSlot` 在子任务结束/中止/panic 释放。
- **取消传播**：`SubagentCancel` 包装父取消源，顶层取消沿整棵子树生效；PLAN 切态 `cancel_mutating` 取消并等待 mutating 子代收敛，持久 mutating job 同 transition 转 Cancelled（supervisor.rs L1955–L2028）。
- **`max_depth` 边界**：`depth == max_depth` 的运行时不注册 `subagent_*`，伪造调用以 `unknown_tool` 拒绝（集成测试 `three_hop_chain_allowed_and_max_depth_runtime_fails_closed` 覆盖三跳）。
- **持久 job 存储与 merge 防护**：`reopen` 校验 scratch 私有（0700 非符号链接）、child 在 scratch 内、baseline 在 job 目录内且逐项校验 digest/路径形状、父工作区路径身份未变；baseline 位于 data 目录而非 scratch 内，原生沙箱下子代即使有 exec 也无法篡改；merge 扫描 `follow_links(false)`、`O_NOFOLLOW`＋dev/ino 复查、写前 `check_no_symlinks_under`、tmp+rename+fsync；任一冲突零写入。
- **finish 原子性与防双跑**：lease＋`begin_attempt` queued 守卫＋dispatch 行事务化；僵尸 worker 的迟到 finish 被 `last_run_id`/attempt 校验拒绝；记录、job 载荷、dispatch 状态在单事务提交。
- **spawn 非提权校验共享**：`validate_non_escalation` 对进程内与持久 spawn 一致，PLAN/只读父级不能创建可写持久 job，worker 按存储的 mode/exec/paths 重建，continue 不可提权。
- **Goal verifier 闭环与 auto_chain 门禁**：委派步骤必须有宿主 verifier（三层校验）；merge 成功＋exit 0/passed 才关闭步骤；`resolve --retry` 与 replan 清除 stale `subagent_id`；schema v1→v2→v3 链式原子迁移；worker 只恢复显式链式 Goal，`configured_auto_goal` 指纹逐迭代重检。
- **MCP tasks 投影与门控（注册时）**：状态映射保守（未识别 variant 归 `unknown`）；`input_requests` 封顶 64；`check_task_id` 拒绝空/超长/控制字符；空应答集合拒绝；`get`/`cancel`/`respond` 内部均校验 opt-in＋server 能力双门；无能力 server 下目录零漂移；`mcp_get_task` 为 `ExternalReadOnly`、PLAN 可见但不可用（server 在 PLAN 下停止），方向正确。
- **凭据文件后端**：目录 0700/属主/O_NOFOLLOW、记录 0600/nlink==1、tmp+rename+fsync 原子写；file 后端 revoke 因 inline 材料实际原子；scope 严格相等校验；OAuth scope 子集约束双侧执行；bearer token 常数时间比较、未认证值不进脱敏集；stdio MCP 子进程 `env_clear`＋显式 env，注入值注册进 SecretRegistry；注入在授权前与 spawn 前双重经 grant 门，撤销在两者之间生效即中止启动。
- **task record 敏感数据拒绝**：含配置凭据的记录在编码期被拒，子 job 无法把泄漏的密钥持久化进队列。

## 6. 验证记录

| 检查 | 命令／方法 | 结果 |
| --- | --- | --- |
| 子 Agent 集成测试 | `cargo test -p soyo-core --test subagents` | 15/15 通过（含三跳深度、glob 重映射、审批前缀、脱敏） |
| Goal 单元测试 | `cargo test -p soyo-core --lib goal::` | 退出码 0 |
| MCP 扩展测试 | `cargo test -p soyo-core --test mcp_extensions`（阅读其覆盖） | 11/11 通过；注册测试只断言目录名，派发路径无覆盖（G-15 盲区） |
| git porcelain ignored 语义 | 临时仓库实验（`/tmp/gitignore_check*.sh`） | 确认 ignored 文件不出现在 `--untracked-files=all` 输出；`.gitignore` 未提交时同样生效 |
| git worktree 基线行为 | 临时仓库实验（`/tmp/gitcheck*.sh`） | 确认 fork 点为 HEAD，worktree 自身 status 干净；嵌套仓库报 `?? nested/` 但内容不进副本 |
| 内建操作白名单 | 阅读 permissions.rs L192–L219、registry.rs L520–L527 | `ExternalUnknown` 不在白名单，cancel/respond 结构性不可达 |
| grant 求值路径 | 全文检索 `resolve_granted`／`GrantRunKind::` | 仅 stdio 注入（Tool）与远程令牌（Remote）两处实际求值 |
| `api_key_ref` scope | 阅读 registry.rs L364–L370、credentials.rs L156–L160、lib.rs L185–L198 | `profile.<name>` 必被字符集拒绝 |
| 保护集重建 | 阅读 subagent_jobs.rs L157–L206 对照 supervisor.rs L1766/L1806 与 permissions.rs L795 | 持久路径 `protected_paths()` 恒为空集 |

说明：本报告以代码阅读为主；并发与崩溃路径（G-13、G-14、G-18、G-19）为逻辑确定的缺陷窗口，未搭建并发复现。未运行完整门禁套件（本轮不改代码）。

## 7. 未覆盖范围与说明

- 未在 Linux／Windows 实测；macOS Seatbelt 与 Linux Bubblewrap 下 `derive_child_sandbox` 的收缩只做代码阅读。
- 未审查远程 worker（F-13）与持久任务的交叉（`assign_worker` 已拒绝 subagent 行，远程重排路径不适用）；`remote.rs` 仅按 bearer token 校验路径阅读。
- MCP server 端（`soyo mcp serve`）是否暴露 tasks 不在本轮范围。
- 持久子 Agent 与 Goal 的端到端行为依赖 `crates/soyo-cli/tests/goal.rs`、`subagents_persistent.rs` 既有覆盖；G-05 至 G-09、G-12、G-13 的失败场景以代码逻辑推断，建议修复时先补回归测试。
- 持久 merge 的 in-workspace protected 缺口（G-05 第 2 层）在默认布局下需要子 Agent 主动构造 `.soyo/local` 路径；config/data/state 默认在 `~/.soyo`（工作区外）不受影响，非默认布局（data dir 在工作区内）风险面更大，审查未逐一展开布局矩阵。

## 修复状态（2026-11-30 收尾）

> 修复批次收尾时追加；全部修复提交均已在 `main`，CI 矩阵于 `342ca17` 首次六项全绿。G-23 修复前已不复现；G-24 经复核为非缺陷。

| 发现 | 状态 | 证据 |
| --- | --- | --- |
| G-01 | 已修复 | `06004e9` profile `api_key_ref` 经 profile grant 门解析；`0f101a0` 覆盖 import 路径 |
| G-02 | 已修复 | `57b2c73` 配置文件 grants 在运行路径求值 |
| G-03 | 已修复 | `077722d` grant 校验 server_id；拒绝已失效的 subagent run kind |
| G-04 | 已修复 | `38a3f6f` OAuth 刷新走 material 后端，不再回写明文旧令牌 |
| G-05 | 已修复 | `6a1acf7` 持久 merge/diff 携带宿主保护集（`.soyo/local` 等存在性无关守护） |
| G-06 | 已修复 | `013cd7a` 持久 worker 从生成时策略快照恢复，逐级收窄与 deny 重映射不丢 |
| G-07 | 已修复 | `df96479` unknown 血统不可经 pause→resume 重排；`resolve --retry` 是唯一出口 |
| G-08 | 已修复 | `8f2c093` 重试门改为「无未确认写入」格（基线或父副本一致才放行）；`efecc6e` 收尾装配 |
| G-09 | 已修复 | `0c22afe` 委派预算实时计入并跨 attempt 累计 |
| G-10 | 已修复 | `99f63f5` 工作区外根不再继承给子 Agent（收敛到工作区＋allowed_paths） |
| G-11 | 已修复 | `4553a3f` worker 租约 owner 带唯一标识，不再按毫秒时间戳顶替 |
| G-12 | 已修复 | `c6d3073` 无副作用的 worker 失败记为 failed，不再卡 Running |
| G-13 | 已修复 | `d942aa2` 完成的 attempt 合并回存储 job，不再整体覆盖并发变更 |
| G-14 | 已修复 | `6fd0621` revoked 记录拒绝 material 重写，消除矛盾态 |
| G-15 | 已修复 | `c29fa22` `ExternalUnknown` 进入内建白名单，任务写路径可达（含真实 dispatcher 端到端测试） |
| G-16 | 已修复 | `95e1592` `tools/call` 任务句柄要求 server 能力与 opt-in 双门 |
| G-17 | 已修复 | `b2166a2` 任务终态载荷按输出投影有界截断 |
| G-18 | 已修复 | `952ed6d` Goal 租约带 takeover generation fencing |
| G-19 | 已修复 | `8941f16` merge 逐文件写前重检父副本并记日志 |
| G-20 | 已修复 | `0b413ec` 应答键对照 outstanding 集合，input request 载荷进入投影 |
| G-21 | 已修复 | `0ec9245` 两类 fork 统一忽略文件处理 |
| G-22 | 已修复 | 随 sweep 批次落地（verifier 活跃时间与单代预算修正、任务句柄补 server 标识） |
| G-23 | 不再复现 | 修复前对照当前代码验证已不复现（P1 批次已消除前提） |
| G-24 | 非缺陷 | 复核确认 exec 环境已排除秘密名且脱敏失败关闭，无需改动 |
| G-25 | 已修复 | `9ee77c8` Goal 委派子 Agent 不可再生成后代（硬禁） |
| G-26 | 已修复 | `bc8594d` 文档与实现对齐 |
