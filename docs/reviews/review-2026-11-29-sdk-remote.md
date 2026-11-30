# 2026-11-29 SDK 与远程执行域代码审查报告

## 1. 审查基线

- 审查日期：2026-11-29。
- 审查对象：`main` 分支提交 `ea8d3f2c4e4dd884f986b0214f655f206656ad30`（`test(cli): crash the helper executor before the CLI in background recovery`）。审查开始时工作区干净。
- 审查范围：F-13 全部六批——wire 契约冻结（`d5e3e44`，D-106）、`soyo-sdk` crate（`afa8c94`，D-105/D-107）、stdio MCP 服务器（`fa57f56`，D-108）、TCP 监听 + SSH 隧道（`10195ef`，D-113a）、HTTPS + bearer token 传输（`9cb0acb`、`6214a94`、`e126b4a`，D-116）、远程 worker + 内容寻址同步（`e0bc1d6` 等 10 个提交，D-117）。
- 审查重点：（1）冻结方法面是否真实、是否被机器检查、版本规则是否兑现；（2）wire 契约在 Unix socket／TCP／HTTPS 三种承载下是否逐字节一致；（3）bearer token 是否只存摘要、撤销与过期是否 fail closed、日志是否不落 token；（4）远程 worker 的安全边界——内容寻址同步的路径安全（`..`、符号链接逃逸）、三方 apply 的本地分歧拒绝、worker 结果按不可信输入处理、过期租约绝不重放；（5）非回环 TCP 拒绝与 TLS 强制；（6）「断线≠取消」（D-107）在三种承载下是否一致。
- 审查方法：精读决策记录 D-105 至 D-108、D-113、D-116、D-117 与 `docs/sdk.md`、`docs/usage.md` 远程章节、`docs/remote-worker.md`、`docs/mcp.md`；逐行精读 `crates/soyo-ipc`（`protocol.rs`、`socket.rs`、`client.rs`、`framing.rs`、`http.rs`、`remote.rs`）、`crates/soyo-sdk`、`crates/soyo-host`（`server.rs`、`service.rs`、`remote.rs`）、`crates/soyo-core`（`remote.rs`、`credentials/remote.rs`、`config/remote.rs`、`task_queue/store.rs`）、`crates/soyo-cli`（`mcp_server.rs`、`remote_worker.rs`、`remote_commands.rs`、`credentials_commands.rs`）、`crates/soyo-app/src/remote_worker.rs`；对可疑点做跨文件调用链核对与有界性算术验证。
- 验证限制：**工作卷在审查期间已满（100%，仅剩 1.9 GiB），无法编译或运行任何测试**。本报告结论全部来自代码阅读、交叉引用核对与仓库内既有测试的证据审查（测试本身未重跑）。下文逐项标注验证方式；凡标注「代码阅读」的结论，在磁盘恢复后值得用 `cargo test -p soyo-ipc -p soyo-host -p soyo-core` 复核。
- 编号：本报告使用 `SR-xx`，与既有 `R-xx`、`F-xx` 及功能编号 F-13 区分。

## 2. 结论摘要

F-13 的整体工程质量较高。冻结面真实且被两层机器检查锁定；三种承载共享同一 NDJSON 帧格式、帧上限与多路复用逻辑，未发现协议分歧；token 只存 SHA-256 摘要、常数时间比较、失败关闭、审计脱敏；内容寻址同步的路径校验、符号链接拒绝、三方 apply 的全有或全无语义都按 D-117 落实，worker 结果在入库前经过摘要对照与脱敏；`intent`／`running` 两态恢复区分明确，已确认启动的尝试绝不自动重放。

共确认 9 项问题：无 P0，3 项 P1，3 项 P2，3 项 P3。最严重的一项直接违反 D-107 的核心契约：**客户端断线至今仍然会取消该连接的在跑 Run**——D-107 明确取代 D-077 第 (4) 条并声明「`on_client_disconnected` 不取消在跑的 run」，但实现仍沿用 D-077 的「断线即取消」行为，构建 SDK 的会话在交接笔记中就已标注这一错位，至今未修。对以「网络会断」为前提的两条远程路径（SSH 隧道、HTTPS），这意味着断线重连后 Run 早已不存在，「断线≠取消」在远程场景下完全不成立。其余两项 P1 分别是：D-107 承诺的 `attach` 事件重订阅在 wire 上根本不存在；MCP `run` 工具在 Run 立即失败时误报启动。

| 编号 | 级别 | 问题 | 验证 |
| --- | --- | --- | --- |
| SR-01 | P1 | 客户端断线仍取消该连接的在跑 Run：实现停留在 D-077(4)，直接违反 D-107「断线≠取消」 | 代码阅读、测试证据 |
| SR-02 | P1 | D-107 的 `attach`/`detach` 事件重订阅在 wire 上不存在：即使 Run 存活，重连后也无法观察实时事件流 | 代码阅读 |
| SR-03 | P1 | MCP `run` 工具在 Run 立即失败（无 schema 事件）时误报启动或误导性超时；后台排干任务吞噬终态错误 | 代码阅读 |
| SR-04 | P2 | worker claim 时的自定义 `lease_ttl_ms` 永不持久化，心跳续租静默退回 60 秒默认值 | 代码阅读 |
| SR-05 | P2 | 同步受限的任务进入永久 claim 中毒循环：每次 claim 都全量重扫工作区后以同一错误失败，任务无法推进也无终端状态 | 代码阅读 |
| SR-06 | P2 | 远程 worker 尝试不占用 helper 的 4 路并发 Run 上限，且 worker 以 `bypass` 执行的模型驱动循环不受属主审核 | 代码阅读 |
| SR-07 | P3 | `remote_blob_begin` 的 `total_bytes` 参数被忽略，且分块上传无每张 blob 的累计字节上限 | 代码阅读 |
| SR-08 | P3 | `RemoteHeartbeat.renewed` 恒为 `true`，丢租与成功续租在 wire 上不可区分（靠传输错误兜底）；`attempt` 参数在心跳与 start 校验中未被对照 | 代码阅读 |
| SR-09 | P3 | 文档与实现的出入：D-106 示例方法名与冻结清单不一致；usage.md 宣称「重连后按 session 重新订阅」但无此能力；`X-Soyo-Protocol` 头发送但从不校验 | 代码阅读 |

建议修复顺序：SR-01 是契约级缺陷且影响全部远程场景，应最先处理——它同时是 SR-02 是否有意义的前提（只有 Run 在断线后存活，重订阅才有对象）。SR-03 随 SR-02 一并修订 MCP 启动语义。SR-04、SR-05 是远程 worker 编排的正确性问题，随下一批远程增量修复；SR-06 需要项目负责人确认远程并发的资源模型；SR-07 至 SR-09 为一致性收尾。

## 3. 优先级定义

沿用 2026-11-19 报告的定义：

- **P0**：可直接突破安全边界（沙箱外执行、越权写入受保护数据）或造成不可恢复的数据损坏。
- **P1**：在常见使用方式下造成错误执行、数据错写、静默行为改变，或违反已确认的安全／产品契约。
- **P2**：在特定条件下导致拒绝服务、资源泄漏、功能失效或发布失败；存在明确修复路径。
- **P3**：一致性、可维护性、显示或文档问题，不直接影响安全与正确性。

## 4. 发现详情

### P0

无。重点排查过的候选：(1) 内容寻址同步是否能把属主工作区外的文件写到任意位置——`validate_relative_workspace_path` 拒绝 `..`、绝对路径、反斜杠、NUL、控制字符与 `.git` 分量，`check_no_symlinks` 逐级检查路径链，`overlaps_protected` 双向比对数据／状态／缓存目录，apply 写前再以 `O_NOFOLLOW` 打开并校验 dev/ino 未变（[remote.rs](../../crates/soyo-core/src/remote.rs) L1221–L1299）；(2) blob 存储是否可被 worker 覆写后毒化既有派发——`finish_blob` 的 `rename` 只在摘要逐字节匹配时发生，而摘要是 worker 自报的目标名，无法让内容与名字不符，且 `read_blob_range`/`get_blob` 每次重算摘要（同文件 L533–L657）；(3) token 能否被离线爆破或伪造——256 bit 随机值只存 SHA-256 摘要，验证走常数时间比较，撤销即删摘要与 grant（[credentials/remote.rs](../../crates/soyo-core/src/credentials/remote.rs) L156–L192）。以上边界均成立，故不设 P0。

### P1

#### SR-01 客户端断线仍取消该连接的在跑 Run：实现停留在 D-077(4)，直接违反 D-107

- **位置**：[service.rs](../../crates/soyo-host/src/service.rs) L1860–L1863（`close_pending_control` 调用 `control.cancel.cancel()`）、L1906–L1922（`on_client_disconnected` 对每个属于该连接的 control 调用它）；[interaction.rs](../../crates/soyo-app/src/interaction.rs) L55–L84（`RunCancellation`：watch 通道置 `true` 即取消，运行时经 `is_cancelled()`/`cancelled()` 主动消费）。
- **问题**：D-107（[decisions.md](../decisions.md) L135）明确写道「`HostService::on_client_disconnected` 只清 pending approval 与 `owner_conn_id` 标记、**不取消**在跑的 run……这是与『客户端断开应中止工作』直觉的关键分野」，并声明取代 D-077 第 (4) 条（「所属连接关闭时取消其全部 Run」）。但实现逐行核对：
  1. `on_client_disconnected` 遍历全部活动 control，对每个 `owner_conn_id == conn_id` 的 control 调用 `close_pending_control`；
  2. `close_pending_control` 的第一行就是 `control.cancel.cancel()`——把 `RunCancellation` 的 watch 通道置为 `true`；
  3. 运行时在模型边界与工具边界消费 `is_cancelled()`/`cancelled()`，该标志一旦置位，Run 以取消收尾。
  即：客户端断开（网络中断、进程崩溃、SIGKILL、隧道超时）至今仍然取消该连接的在跑 Run，行为与 D-077(4) 完全一致，与 D-107 完全相反。这不是文档与实现的措辞出入，而是契约级反转。构建 SDK 的 F-13 会话在交接笔记中已明确标注这一错位（「D-107 records intent, not current behavior … today, disconnect does still cancel runs … `service.rs` needs a real change for the code to match」），并指出修复不在其交付范围内；后续批次没有跟进，错位保留至今。
- **佐证**：`service_tests.rs` 的 `scoped_cancel_and_disconnect_only_affect_owned_runs` 只断言「连接 1 断开不影响连接 2 的 Run」（跨连接隔离），从不断言「连接 1 自己的 Run 在其断开后存活」——测试矩阵恰好绕开了 D-107 的核心断言。
- **影响**：「断线≠取消」是全部三条远程路径的共享前提（D-113 明文写入）。对 SSH 隧道与 HTTPS 这两条以「网络会断」为前提的传输，远程客户端的任何一次抖动、漫游、隧道重连都会杀死正在执行的 Run——远程执行在语义上比本地执行更脆弱，与 D-113/D-116 宣称的「断线≠取消全部不变」直接矛盾。SDK 在 `RunHandle::abort` 与 `detach` 的文档注释中承诺「The remote run is untouched (D-107)」（[client.rs](../../crates/soyo-sdk/src/client.rs) L350、L176–L181），实际为假。注意本地 Unix socket 场景的连接生命周期与 CLI/TUI 进程基本同寿，掩盖了这一问题；只有远程场景把它暴露为 P1。
- **建议**：按 D-107 修订 `on_client_disconnected`：只关闭挂起的审批/澄清（按拒绝/不作答收口，沿用 `reject_pending_interaction` 的语义）、清除 `owner_conn_id` 与 `connection_sessions`，不调用 `cancel.cancel()`。显式 `cancel_run`/`CancelRequest` 继续使用 `close_pending_control` 的完整语义——因此需要把「关闭 pending 交互」与「取消 Run」拆成两个函数，断线路径只调前者。补充「连接断开后其 Run 继续执行至完成」的回归测试。修复后再评估 SR-02 的重订阅能力。
- **验证状态**：代码阅读（断线处理、`RunCancellation` 消费链、测试断言逐一核对）。

#### SR-02 D-107 的 `attach` 事件重订阅在 wire 上不存在：即使 Run 存活，重连后也无法观察实时事件流

- **位置**：[docs/sdk.md](../sdk.md) L56–L67（契约承诺）；[client.rs](../../crates/soyo-sdk/src/client.rs) L152–L181（`attach`/`detach`）；[protocol.rs](../../crates/soyo-ipc/src/protocol.rs) L25–L42（冻结方法清单——其中没有 `attach`、`detach`、`subscribe`、`run_events` 或任何事件重订阅方法）；[service.rs](../../crates/soyo-host/src/service.rs) L1906–L1922（`on_client_disconnected`）。
- **问题**：docs/sdk.md 明确写道「`attach(session_id)` 让连接重新绑定到会话并恢复其事件订阅」「可经 `get_run_state`/`read_session_snapshot`/`run_events` 重查」。但逐字段核对：
  1. wire 契约里没有 `attach`/`detach` 方法。SDK 的 `attach()` 只是 `resume_session(session_id, false)` 的别名（[client.rs](../../crates/soyo-sdk/src/client.rs) L155–L157），`detach()` 仅清空客户端侧簿记并关闭本地挂起（L178–L181）——两者都是纯客户端概念，docs/sdk.md 第 60 行也承认「`attach()` 是 `resume_session(session_id, false)` 的别名」，但同文档第 62 行承诺的「恢复其事件订阅」并未兑现。
  2. 「重新订阅事件流」在协议上不可能：Run 的事件流绑定在发起它的 `Request` id 上，经 `ServerFrame::Event { id }` 逐帧推送（[server.rs](../../crates/soyo-host/src/server.rs) L1456–L1472）。该 id 属于发起连接。客户端断线后，helper 不缓存未消费的事件，新连接没有任何方法可以请求「把 Run X 的后续事件发到这个连接上」。
  3. `resume_session` 在会话已有活动 Run 时只返回 bootstrap 快照（[service.rs](../../crates/soyo-host/src/service.rs) L2367–L2384），不附带任何事件订阅；`run_events` 在 SDK 里只是读 `read_session_snapshot` 的持久化事件（[client.rs](../../crates/soyo-sdk/src/client.rs) L253–L271），是事后回放而非实时流。
- **影响**：D-107 的核心场景——「远程客户端网络抖动断线，重连后继续观察正在执行的 Run」——在当前实现下只能拿到 Run 结束后的持久化结果，中间的工具调用、审批请求、流式正文全部不可见。对 SSH 隧道与 HTTPS 这两条以「网络会断」为前提的远程路径，这是契约级的功能缺失而非边缘情况。需要指出：D-107 决策文本把重查能力当作既有事实记录（「可经 `run_status`/`run_events` 重查」）；本项与 SR-01 同源——即使 SR-01 修复后 Run 在断线时存活，客户端仍无任何途径重新观察它。
- **建议**：三选一，需项目负责人确认方向：(a) 在 wire 上新增事件重订阅方法（如 `subscribe_run { run_id }`，作为内部方法先行，成熟后纳入冻结面），helper 为活动 Run 保留有界事件缓冲并向订阅连接重放；(b) 修订 D-107 与 docs/sdk.md，明确「断线重连后只能读取持久化终态，实时事件不可恢复」，删除「恢复其事件订阅」的承诺；(c) 若产品上要保完整语义，则还需让 MCP `status` 与远程客户端能拉到增量事件而非仅终态。无论哪条路径，`docs/sdk.md` 与 `docs/usage.md` 第 174 行「重连后按 session 重新订阅」的现有表述都与实现不符，应先纠正文档或补上能力。
- **验证状态**：代码阅读（协议方法清单、dispatch 表、SDK  facade、断线处理逐行核对）。

#### SR-03 MCP `run` 工具在 Run 立即失败时误报 `started`；后台排干吞噬终态错误

- **位置**：[mcp_server.rs](../../crates/soyo-cli/src/mcp_server.rs) L139–L184（`tool_run`）、L368–L404（`wait_for_run_identity`）。
- **问题**：`run` 工具以「第一条携带 `session_id`+`run_id` 的 `RawSchemaEvent`」作为 Run 成功启动的判据。但 `run_prompt` 是非交互 headless 路径，大量失败模式（profile 缺失、配置未就绪、运行时装配失败、`invalid_config`）在产生任何 schema 事件之前就通过终态 `Error` 帧或不含 `RawSchemaEvent` 的 `RunCompleted` 收尾。逐分支核对 `wait_for_run_identity`：
  1. 若终态是协议层 `Error` 帧（如 `invalid_config`），`call_streaming` 的返回 future 以 `Err` 解出——但这个 future 被挪进后台排干任务，其结果以 `let _ = call.await` 丢弃（L168–L172）。`wait_for_run_identity` 此时只能看到事件通道关闭，返回 `"helper closed the run stream before it started"`——尚可接受。
  2. 真正的缺陷在另一条路：如果 helper 发出了**部分** `RawSchemaEvent`（例如 `session.created` 携带 `session_id` 但尚无 `run_id`），随后 Run 在产生 `run.started` 之前失败，`wait_for_run_identity` 继续等待直至 30 秒超时。但更关键的情形是——`RawSchemaEvent` 的提取条件是 `session_id` 与 `run_id` **同时存在**（L375–L381）；schema-v1 的 `session.created` 事件通常只带 `session_id`。哪些事件第一个同时携带两者取决于运行时事件序列。若运行时先发出不带 `run_id` 的控制事件，再发出 `run.started`（两者皆有），身份提取正确；但若 Run 的启动失败发生在 `run.started` 持久化之前（模型端点 502、认证失败、配额拒绝——正是 f-13b 交接笔记中实跑遇到的 `provider HTTP 502` 场景），30 秒超时后向 MCP 客户端报告 `"timed out waiting for the run to start"`，而此刻 Run 的终态早已写入会话存储。调用方收到的是误导性的超时而非真实的 `failed` 原因。
  3. 即使身份提取成功返回 `{action:"started", ...}`，Run 仍可能在下一秒失败；这本身符合设计（立即返回、稍后轮询），问题在于**没有任何途径把启动期的终态错误传回 MCP 调用方**——后台排干任务把终态 DTO 与错误一并丢弃。`status` 轮询能拿到终态，但 `run` 的直接调用者在超时／失败时得不到 `error_code`。
- **影响**：D-108 宣称 `run` 返回「真实 session/run id」，f-13b 的实跑验证里 `status` 显示 `run_status:"failed"` 而 `run` 已返回 started——说明该错位在受控验证中真实出现过，只是当时被归为「预期」。对把 Soyo 当 MCP 工具用的编排方来说，`run` 的成功应答不代表 Run 真的开始了执行，错误诊断被推迟到可选的 `status` 轮询，且超时信息会误导排障方向。
- **建议**：后台排干任务保留终态 `SubmitPromptResultDto`／`DesktopError`（存入 `RunHandle` 式的共享槽），`wait_for_run_identity` 在通道关闭或超时前优先消费终态错误并以其 `code: message` 应答；对「已 started 但随后失败」不属本项范围（那是设计的轮询模型）。同时在 `run` 的工具描述或返回中注明 `started` 仅代表「已接受派发」，与 D-108 文档口径一致。
- **验证状态**：代码阅读；f-13b 交接笔记中的实跑输出（`run` 返回 id、`status` 报 `failed`）与上述分析相互印证。

### P2

#### SR-04 worker claim 的自定义 `lease_ttl_ms` 永不持久化，心跳续租退回默认值

- **位置**：[remote.rs](../../crates/soyo-host/src/remote.rs) L297–L319（claim 校验并使用 ttl）、L139–L148（`worker_lease_ttl`）、L504–L540（heartbeat 续租）。
- **问题**：`remote_task_claim` 接受 `lease_ttl_ms ∈ 1000..=600000` 并用它调用 `acquire_lease(..., Some(ttl))`——首次租约确实按自定义 ttl 签发。但该值从不写入 worker 注册表：`touch_worker` 只更新 `last_seen_at`（L123–L137），`remote_worker_register` 里 `lease_ttl_ms` 仅在注册时从既有条目继承或取默认（L235–L243），注册表从未被 claim 路径更新。心跳时 `worker_lease_ttl(worker_id)` 读注册表，拿到的永远是 `DEFAULT_REMOTE_LEASE_MS`（60 秒）或上一次注册残留值——而不是 claim 时协商的 ttl。
- **影响**：D-117 与 `docs/remote-worker.md` 都把 `lease_ttl_ms` 列为可配置参数。一个为慢速网络显式申请 10 分钟租约的 worker，首次租约是 10 分钟，但第一次心跳（10 秒后）就把租约覆盖成 60 秒；若网络抖动超过 60 秒，属主侧判定租约过期、进入恢复流程，worker 侧却以为自己还有 9 分钟。反向配置（worker 申请 5 秒短租约便于快速回收）同样被静默改回 60 秒。这是 wire 协议参数被静默忽略，属契约缺陷。
- **建议**：在 `remote_task_claim` 成功路径把生效 ttl 写入注册表条目（与 `touch_worker` 同事务性更新），或干脆把 ttl 作为每次心跳的请求参数由 worker 自证。补一条「自定义 ttl 在心跳后仍生效」的集成测试。
- **验证状态**：代码阅读。

#### SR-05 同步受限任务进入永久 claim 中毒循环

- **位置**：[remote.rs](../../crates/soyo-host/src/remote.rs) L350–L415（claim 循环与错误返回）。
- **问题**：`remote_task_claim` 遍历候选任务，对每个任务先取租约，再做 `prepare_dispatch_manifest`（全量扫描工作区、逐文件校验摘要、写 blob、落盘 manifest）。当任务的工作区**持续**超出同步上限（文件数 > 10000、总量 > 64 MiB、单文件 > 16 MiB 或 manifest 序列化超 4 MiB）时：
  1. 每次 claim 都完整执行扫描与 blob 写入（最大 64 MiB I/O），然后才发现超限、释放租约、向上返回 `remote_sync_limit` 错误。
  2. 任务本身保持 `queued`，不记录任何失败，也不跳过——worker 的下一轮轮询（默认 2 秒）会重复同一过程。属主侧没有任何机制把这个任务标记为「不可远程派发」。
- **影响**：一个超配工作区的任务会让 worker 每隔几秒在属主机上执行一次数十 MiB 的扫描+ blob 写入循环，无限期占用磁盘与 CPU，同时 worker 永远拿不到可分发的任务（即使队列里后面还有可派发的小任务——因为错误在 `return Err` 处直接抛出，循环不再 `continue` 到下一个候选）。注意与 SR-04 不同，这里两轮问题叠加：(a) 超限任务不被跳过；(b) 超限错误阻断了同批后续任务。两者任一修复都能缓解，但根治需要在 assign 或 claim 时把持续性 sync 失败记录到任务上。
- **建议**：manifest 失败时释放租约后 `continue` 到下一候选（至少不阻塞其他任务）；对 `remote_sync_limit` 类错误在任务上记录一次性失败标记（或把任务转为 `blocked` 并附 `failure`），避免同一任务无限重扫；`soyo remote assign` 可先做一次轻量预检拒绝明显超限的工作区。
- **验证状态**：代码阅读（含上限算术核对：扫描按 `min(剩余总量, 单文件上限)` 有界读入，超限 fail closed——这一边界本身正确，问题只在任务级编排）。

#### SR-06 远程 worker 不占用 helper 并发 Run 上限，`bypass` 权限在远端无审核执行

- **位置**：[service.rs](../../crates/soyo-host/src/service.rs) L63（`MAX_CONCURRENT_RUNS = 4`）、L1169 起（`run_prompt_for` 的计数检查）；[remote_worker.rs](../../crates/soyo-app/src/remote_worker.rs) L49–L111（worker 本地 `spawn_build_runtime`，不经过 helper 的 Run 槽位）；[remote.rs](../../crates/soyo-host/src/remote.rs) L273–L282（assign 只拒绝 `Manual`）。
- **问题**：两个层面的资源与权限模型缺口，单独都不致命，叠加值得项目负责人确认：
  1. helper 侧的 `MAX_CONCURRENT_RUNS` 只约束经 `run_prompt`/`submit_prompt` 在 helper 进程内启动的 Run。远程 worker 的 Run 在 worker 机器上以独立进程执行，不占用任何 helper 计数；worker 注册表上限 `MAX_REMOTE_WORKERS = 128`，每个 worker 串行执行。理论上属主可同时有 128 个远程 Run 在飞，每个都在消费模型 API 配额——而属主对模型用量没有任何汇总或限额视角（metrics 甚至以 `RunMetrics::default()` 入库，[remote.rs](../../crates/soyo-host/src/remote.rs) L770）。
  2. `remote_task_assign` 只拒绝 `Manual Approval`，`bypass` 与 `auto` 都放行。`bypass` 任务在远端 worker 上跳过人工审核与路径限制（PLAN/deny 除外），而 worker 的模型、prompt 与工具循环完全不受属主机审核——属主只能事后通过变更文件清单推断行为。这是 D-117 的明文设计（「worker 以自己的配置与原生 sandbox 执行」），文档也有披露，但「`bypass` 任务可以派发到不受控远端」这一组合在文档中没有风险提示。
- **影响**：资源维度——model API 用量在远程路径上不受任何属主侧约束，配合 SR-04 的租约语义缺口，运营者难以预测并发规模。权限维度——符合已确认设计，但属主需要理解：把任务 assign 给一个 worker id，等于信任该机器上的 soyo 配置、凭据与 sandbox 完好。当前没有 worker 能力校验（注册的 `sandbox_backends` 只是自述字符串，属主不验证、不断言），也没有按 worker 的权限模式匹配。
- **建议**：文档侧补充「assign 即信任该 worker 机器的全部本地配置」的显式说明；功能侧考虑：属主侧远程并发软上限（按注册表计数）、把 worker 自述的 sandbox 能力纳入 assign 校验、或在 task 上记录执行 worker 的 fingerprint 供审计。是否收紧属产品决策。
- **验证状态**：代码阅读。

### P3

#### SR-07 `remote_blob_begin` 的 `total_bytes` 被忽略；分块上传无逐 blob 累计上限

- **位置**：[remote.rs](../../crates/soyo-core/src/remote.rs) L579–L595（`begin_blob` 收到 `total_bytes` 但函数体不使用，仅校验上限）、L597–L627（`write_blob_chunk` 按 offset 追加，不校验声明总量）。
- **问题**：`begin_blob(sha256, total_bytes)` 的 `total_bytes` 唯一作用是比对 `max_file_bytes`；声明值不被记录。`write_blob_chunk` 只校验 `meta.len() == offset`，worker 可以在 begin 声明 1 KiB 后持续追加到接近 `max_file_bytes`（16 MiB）。由于 `finish_blob` 会重新校验总字节数与摘要，**内容完整性没有问题**；真正的影响是 `.part` 文件在上传中途可占用最多 16 MiB × 并发上传数的磁盘，而 begin 时声明的小尺寸没有起到预算作用。加之 `<data_dir>/remote` 无 GC（D-117 已披露的已知限制），半途中断的上传遗留 `.part` 文件永不清理。
- **建议**：begin 时记录声明总量到 sidecar 或内存，chunk 追加时校验不超过；或在 `finish_blob` 之外提供 `remote_blob_abort`，并在 worker 断开时清理孤儿 `.part`。与 blob GC 一并规划即可。
- **验证状态**：代码阅读。

#### SR-08 `RemoteHeartbeat.renewed` 恒为 true；心跳与 start 的 `attempt` 参数未被对照

- **位置**：[remote.rs](../../crates/soyo-host/src/remote.rs) L504–L540（heartbeat）、L452–L500（start）。
- **问题**：`remote_task_heartbeat` 在续租成功后无条件返回 `RemoteHeartbeat { renewed: true, .. }`（L536–L539）；续租失败早已以 `task_lease_lost` 错误返回，所以 `renewed = false` 在协议上不可达——该字段是死代码，worker 端（[remote_worker.rs](../../crates/soyo-cli/src/remote_worker.rs) L321–L335）也确实只看 `cancel` 与错误。同时，heartbeat 与 `remote_task_start` 都接收 `attempt` 参数（wire 必填），但服务端均以 `let _ = attempt;` 丢弃（L535），不与 dispatch 记录对照：worker 报告错误 attempt 号不会被发现。只要 worker 进程本身按派发顺序执行，这不会造成错误副作用（lease owner 校验仍在）；但 attempt 是三方确认链（intent → start → finish）的一环，`finish` 侧会校验（[store.rs](../../crates/soyo-core/src/task_queue/store.rs) L960–L970 经 dispatch 记录核对），start/heartbeat 不校验形成不对称。
- **建议**：删除 `renewed` 字段或改为始终由结果填充；start 与 heartbeat 对照 `task_dispatches` 的当前 attempt，不匹配即 `task_dispatch_conflict`。
- **验证状态**：代码阅读。

#### SR-09 文档与实现的多处不一致

- **位置**：
  1. [decisions.md](../decisions.md) D-106（L134）：示例方法名写作 `spawn_run`/`run_status`/`run_events`/`list_sessions`，实际冻结清单为 `run_prompt`/`get_run_state`/`read_session_snapshot`/`list_sessions_page`（[protocol.rs](../../crates/soyo-ipc/src/protocol.rs) L25–L42）。D-106 原文有「约 15 个…等」的开放性措辞，冻结数量 16 属兼容扩展，但示例名字没有一个与最终 wire 名相同，后续读者会误以为存在另一组方法。
  2. [usage.md](../usage.md) L174 附近：「重连后按 session 重新订阅」——SR-02 已述，无此能力。
  3. `X-Soyo-Protocol` 头在双向隧道头中发送（[http.rs](../../crates/soyo-ipc/src/http.rs) L161、L178），但客户端 `connect_remote` 从不读取或校验它（[remote.rs](../../crates/soyo-ipc/src/remote.rs) L541–L568），服务端也不校验请求侧版本。版本协商完全依赖 `helper_info` 的 `protocol_version` 字段——这不是缺陷（Hello 帧与 `helper_info` 才是权威），但头部成了无效信号，未来若想在 HTTP 层早失败会误以为已有保障。
- **建议**：D-106 正文补一行实际冻结方法名；usage.md 按 SR-02 的结论修订；要么在 `connect_remote` 校验 `X-Soyo-Protocol` 与本地 `PROTOCOL_VERSION` 一致（不等价时 `helper_protocol` 早失败），要么删除该头。
- **验证状态**：代码阅读。

## 5. 分域结论

| 领域 | 结论 |
| --- | --- |
| 冻结 wire 契约（D-106） | **符合**。`PUBLISHED_METHODS` 16 个方法真实存在且全部有 dispatch 分支；`published_method_set_is_stable_and_unique` 锁定数量、去重、snake_case 形状；`dispatch_tests::published_methods_all_dispatch` 用 `include_str!` 对 dispatch 表做源码级断言；`docs/sdk.md` 表格与代码清单逐字一致（本审查用脚本核对 16/16）。冻结规则（不兼容变更 bump `PROTOCOL_VERSION`、兼容扩展免 bump）以 doc comment 形式固定在 `protocol.rs` L6–L24。`remote_*` 14 个内部方法均不在冻结面，符合 D-117 的「additive、不 bump」承诺。残留问题：冻结只锁方法名存在性，DTO schema 的破坏性变更目前没有任何机器检查兜底（`soyo-sdk` 直接复用 `soyo-ipc` 类型，单一事实源缓解但不等于冻结 schema 本身的演进）。 |
| 跨承载 wire 一致性 | **符合**。三种承载最终都汇入 `handle_client` 同一个泛型流与 `split()` 的同一帧读写器（[framing.rs](../../crates/soyo-ipc/src/framing.rs) L19–L28）；帧上限 8 MiB 在逐行读入前强制（L30–L68，覆盖 2026-11-19 报告 R-09 的修复点）；HTTP 隧道在 `HttpTunnel` 双向 chunked 适配层之下对 NDJSON 完全透明，chunk 尺寸上限 16 MiB、头上限 16 KiB、写侧 pending 上限 1 MiB 均有界；干净关闭写 `0\r\n\r\n` 终止 chunk。TCP 路径除无 peer-uid 校验外与 Unix 逐字节一致（D-113a 文档已披露该边界）。 |
| bearer token 安全 | **符合**。256-bit `soyo_rt_…` 随机值，持久化仅 SHA-256 摘要（`Secret` material）+ `run_kinds=["remote"]` grant；`verify_remote_token` 常数时间比较、未知/撤销统一 `helper_unauthorized`、过期 grant `credential_grant_denied`，全部 fail closed；撤销走 tombstone + material 删除 + grant 删除的既有路径；审计事件 `remote_auth_ok`/`remote_auth_denied`/`remote_tls_denied` 写入 `<credentials>/audit.log`（0600、属主校验、写入前 `contains_secret` 检查），token 只在匹配后才注册进脱敏集合，防止未认证污染；未发现 token 进入任何日志、eprintln 或错误消息的路径。`token issue` 明文只输出一次。注意一个实现侧怪异点：`grants.rs` 的 `parse_rfc3339` 校验形状后固定返回 `Some(0)`，仅用于「形状是否合法」判断，实际过期比较走 RFC3339 UTC 字典序——功能正确但返回值是误导性死代码，建议顺手清理。 |
| 远程 worker 安全边界 | **基本符合，编排层有缺口**。路径安全链完整（相对路径校验 + 符号链接逐级拒绝 + 受保护目录双向比对 + `O_NOFOLLOW` + dev/ino 不变式 + 写后摘要复核）；三方 apply 以持久化 manifest 为唯一 base、不信任 worker 自报、本地分歧全有或全无拒绝、重复 apply 幂等、权限归一 0755/0644；blob 摘要写入与读取双侧校验；worker 输入按 `.gitignore`、排除 `.git`/符号链接/特殊文件，超限 fail closed。已确认启动的尝试过期进入 `waiting_unknown` 且绝不自动重放，未确认 intent 安全回队——两态区分正确。缺口集中在编排：SR-04（ttl 不持久）、SR-05（中毒循环）、SR-06（并发/权限模型）、SR-08（attempt 不对照）。另有一个设计层的租约语义值得知晓：finish 与 renew 只校验 lease 行存在且 owner 匹配，**不校验未过期**——一个过期但未被恢复的 lease 上，worker 的 finish 仍会被接受。考虑到 recover 与 finish 竞态下的「宁可接受迟到的真实结果」，这是可以辩护的设计，但 docs/remote-worker.md 没有写明，建议补充说明或改为校验未过期。 |
| 传输层 TLS 与回环限制 | **符合**。非回环 `bind` 强制 `[remote.tls]`（配置校验 + `RemoteServer::bind` 双重把关）；`http://` 端点仅限回环解析期拒绝；`tcp:` 监听仅限回环地址，非回环 peer 在 accept 后防御性拒绝；TLS 用 rustls `with_safe_default_protocol_versions`；客户端支持显式 CA 或平台根证书；响应非 chunked 时 `helper_protocol` 明确失败（防中间代理重写）。无 mTLS、无 per-IP 限速、无并发未认证握手上限（15 秒超时兜底）——f-13b 交接笔记已披露，与 D-116 范围一致。 |
| 断线≠取消（D-107）跨承载一致性 | **不符合**。断线处理对三种承载一致（`handle_client` 泛型，不区分传输），但这意味着 SR-01 的断线即取消在三种承载下同样一致地发生；`CancelRequest` 按 conn+request 归属定向、`reply_approval`/`reply_input` 校验连接归属是已成立的正确部分。叠加 SR-02 的重订阅缺口，「断线≠取消」在远程场景下当前整体不成立：Run 会被杀死；即使存活也无法再被观察。 |
| stdio MCP 服务器（D-108） | **基本符合**。三个工具逐一映射已发布方法、无进程内运行时、annotations 正确（status 只读幂等、cancel destructive 幂等、run open-world）；schema 手写、`additionalProperties: false`；未知工具 `-32602`、坏参数 isError；权限透传语义与文档一致。缺陷即 SR-03。 |

## 6. 已核查且未发现问题的边界

- **claim 租约获取的原子性**：`acquire_lease` 在 `Immediate` 事务内先查后写，并发 claim 同一任务只有一个成功；多 worker 竞争返回 `task_leased` 后正确 `continue`。
- **`begin_attempt` 的并发收敛**：lease 校验 + queued 状态 + dispatch 插入在同一事务；`invalid_task_state` 时 claim 正确 `continue` 下一候选。
- **断线排队语义**：`run_prompt`/`submit_prompt`/`compact_session` 全部经 `MAX_CONCURRENT_RUNS=4` 闸门；`finish_attempt_inner` 对 cancelled/未持久化完成统一 `waiting_unknown` 不自动重放，与远程路径一致。
- **帧有界性**：8 MiB 帧上限在整行组装前强制，chunked 适配层单 chunk 16 MiB 上限、头 16 KiB 上限、header 数量 128 上限、chunk-size 行 1 KiB 上限；HTTP 请求行 target 2048 上限。
- **`scan_workspace` 的有界读入**：`min(剩余总量, 单文件上限)` 的算术确实让超限 fail closed 而非静默截断（已用算术模拟验证：7 个 10 MiB 文件在第 7 个触发 `remote_sync_limit`）。
- **worker 侧材料化**：每个 attempt 独立 `<task>-<attempt>` 目录、拒绝复用；上传前 `diff_workspace` + 逐文件重读校验摘要竞态；`write_workspace_file`/`read_workspace_file` 同样走符号链接逐级校验。
- **token 不落日志**：全仓搜索确认 `soyo_rt` 明文只出现在 `token issue` 的一次性 stdout JSON 与凭据进程的内存脱敏表中；`Authorization` 头永不被打印；audit 写入前有 `contains_secret` 否决。
- **审批归属**：`reply_approval_for` 显式拒绝非属主连接（`unauthorized_client`），不会被远程连接越权应答别人的审批。
- **`restart`/`spawn` 边界**：TCP 与 HTTP(S) 端点一律不 spawn、`restart` 前置拒绝，不会在远端机器误杀或误拉起 daemon。
- **配置零漂移**：`[remote]` 缺省即默认禁用；`RemoteSettings::validate` 对禁用段只做形状检查；`remote_client_override` 的宽松读取不全量校验配置。

## 7. 验证记录

| 检查 | 方式 | 结果 |
| --- | --- | --- |
| 冻结清单 ↔ docs/sdk.md 表格 ↔ dispatch 分支三方一致 | Python 脚本交叉比对 `protocol.rs`、`docs/sdk.md`、`server.rs` | 16/16 一致，无缺失分支 |
| `remote_*` 方法不进冻结面 | 同上 | 确认 14 个内部方法均不在 `PUBLISHED_METHODS` |
| 同步上限算术（截断 vs fail closed） | Python 模拟 `min(剩余总量, 单文件上限)` 累积逻辑 | 确认 fail closed |
| 完整 Rust 门禁、单元与端到端测试 | **未执行**——工作卷 100% 已满，`cargo test -p soyo-ipc` 在链接阶段即 `No space left on device` | 依赖仓库内既有测试证据的静态审查：`soyo-ipc` 17 项（端点解析/chunked 隧道/头解析）、`soyo-core` 21+23+34 项（remote 扫描/apply/blob、token 生命周期、`[remote]` 配置）、`soyo-host` 36 项含 HTTPS 回环端到端、`soyo-cli` 的 `remote_worker` 全链路测试（真实 helper + 真实 worker 进程 + 替身模型）。这些测试的存在与覆盖目标经逐文件核对，与 D-117 验证节声明一致，但本次未重跑 |
| token/密钥日志泄漏扫描 | 全仓 grep `soyo_rt`、`Authorization`、`Bearer`、audit 路径 | 未发现明文落盘点 |

## 8. 未覆盖范围与说明

- **未执行任何编译或测试**。磁盘满是最主要的验证限制：本报告所有结论为代码阅读与静态核对。SR-01、SR-02、SR-03 的行为性结论虽经多文件调用链核实，仍建议在磁盘恢复后用以下方式复核：(a) 对 SR-01，启动一个 run 后断开其连接，观察该 run 是否以取消收尾；(b) 对 SR-02，重连后确认无事件到达；(c) 对 SR-03，用离线模型替身制造「立即失败」并观察 `run` 工具的应答文本。
- 未在 Linux 上核查；TCP/HTTPS 传输的平台差异（`peer_cred` 仅 Unix）不影响本域结论。
- `soyo-sdk` 的 4 个单元测试、`soyo-cli` 的 8 个 MCP 测试只看源码未执行。
- 桌面端与 TUI 不在本域范围；F-13 与 F-12/F-18/F-20 的交接面（凭据层、Goal 自动链）只在涉及 token 与 grant 处抽查。
- 未审查 `fixtures/remote-tls` 测试证书的生成参数（属测试专用，不进入产品路径）。

## 修复状态（2026-11-30 收尾）

> 修复批次收尾时追加；全部修复提交均已在 `main`，CI 矩阵于 `342ca17` 首次六项全绿。

| 发现 | 状态 | 证据 |
| --- | --- | --- |
| SR-01 | 已修复 | `965b9bf` 断线只收口 pending 交互与连接簿记，不取消 run；含「断线后 run 继续到完成」回归 |
| SR-02 | 已修复 | `965b9bf` 新增内部 `subscribe_run { run_id }`：有界广播（容量 256）重放前缀再跟随实时尾部；`attach` 语义更新 |
| SR-03 | 已修复 | `46c79b2` MCP `run` 工具在启动失败时返回真实终态错误而非误导性超时 |
| SR-04 | 已修复 | `850febb` 协商租约 TTL 持久化并经心跳续租；`0c18130` 端到端验证 |
| SR-05 | 已修复 | `9b622cc` 同步受限任务在有限尝试后进入终态，不再永久 claim 中毒 |
| SR-06 | 已修复 | `4a29b7b` 远程尝试计入 helper 并发上限、拒绝 bypass 派发；`a095192` fixture 适配 |
| SR-07 | 已修复 | `d42e313` `remote_blob_begin` 声明上限与分块累计上限生效 |
| SR-08 | 已修复 | `988be4b` 心跳/启动交叉核对 attempt 身份，丢租语义在 wire 上可区分 |
| SR-09 | 已修复 | `5bdd6c4` `X-Soyo-Protocol` 双向校验、冻结方法名入文档；`c8687d1`/`edc0a1d` 文档对齐 |
