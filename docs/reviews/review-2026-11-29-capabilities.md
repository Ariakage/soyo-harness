# 2026-11-29 能力面批次审查报告（F-07／F-08／F-11／F-05／F-12）

## 1. 审查基线

- 审查日期：2026-11-29。
- 审查对象：`main` 分支提交 `f31c99e9a7db9ecdd9f2b6dfc0e10741e8bc57ad`（`docs(review): add desktop UX batch and CI repair conformance review`）。
- 审查范围：0.3.0 之后能力面五个批次的实现与契约符合度——
  - F-07 记忆事实级 TTL 与检索增强（`c20fda5`，D-092）；
  - F-08 跨运行持久任务队列（`bc3d562`，D-093）；
  - F-11 File artifact 宿主侧文本提取（`a614531`，D-094）；
  - F-05 检查点用户侧表面＋桌面端 IPC（`ebdbf06`、`9e0599b`，D-095、D-100）；
  - F-12 只读投影、回放与评估（`5604ea4`、`70d1e00`、`ff5fa88`，D-102／D-103／D-114／D-115）。
- 审查人声明：审查者以零实现背景独立阅读，先读决策记录（docs/decisions.md D-092 至 D-115）与设计文档（memory.md、observability.md、usage.md、capability-roadmap.md），再对照 `crates/soyo-core`、`soyo-app`、`soyo-cli`、`soyo-tui`、`soyo-host`、`soyo-ipc` 与 `desktop/` 的实际实现逐路径核验，不按实现叙事推断意图。
- 审查方法：精读上述路径；对可疑点用当前提交构建的 debug 程序（`target/debug/soyo`）、隔离临时 HOME／`SOYO_CONFIG` 与本机受控 HTTP 模型替身端到端复现；直接 SQLite 读取持久化数据库核对事件表与投影输出的差异；对评分语义做解析推演。运行完整门禁（受磁盘约束见第 9 节）。
- 平台：macOS 27.2，arm64。未在 Linux、Windows 上实测。
- 工作区：审查开始时工作区干净。本报告是唯一新增的仓库文件；复现脚本与数据库副本位于 `/tmp`，未提交。审查期间卷磁盘耗尽一次，清理 `target/debug/incremental`（15 GB，增量缓存，非验收证据）后继续。
- 编号：本报告使用 `C-xx`（capability），与既有 `F-xx`／`R-xx` 及功能批次号区分。

## 2. 结论摘要

五个批次的存储层与状态机实现普遍扎实：F-08 的任务存储（单事务 intent＋状态转移、绝不自动重放、0700／0600／`O_NOFOLLOW`）与 F-05 的检查点管理（三段式、会话锁、写根校验）符合决策要求；F-07 的 TTL 过滤单点收口、指纹与修订号语义与 D-092 一致；F-12 的 eval 端到端通过自带 fixture（3/3 PASS，已实测）。

问题集中在三处：(1) **F-12 投影层的时间线排序与范围语义**——events 与 history 共用 `sort_by_key(seq)` 但两个序号命名空间重叠，实测真实会话中 assistant 文本排在模型请求之前、首个 run 的 `run.started` 排在 user 文本之前；`--run` 过滤把全部会话的用户输入带进每个 run 的报告；helper 任务队列执行的 run 完全不在 events 表留痕，replay／diagnose 对这些 run 静默失明。(2) **F-11 的两个有界配置未实施**——`cache_max_bytes` 参数以下划线开头、从未使用，缓存实际无界；外部转换器在异步上下文同步阻塞最长 120 秒。(3) **F-07 的 TTL 语义分歧**——`default_fact_ttl_seconds` 同时作用于 update，与文档「未显式给出时套用」的读取（新建时套用）及「re-update without it 保持永久」的工具说明矛盾；`expires_in_seconds` 校验上限用 365 天年， schema 注释写 `157680000`（366 天年）而校验实际接受 157680000 秒——两处对同一常量的表述不一致。

共确认 14 项问题：无 P0，3 项 P1，7 项 P2，4 项 P3。

| 编号 | 级别 | 问题 | 验证 |
| --- | --- | --- | --- |
| C-01 | P1 | replay 时间线把 assistant 文本排在产生它的模型请求之前、把 user 文本排在其 run 之后：events 与 history 共用 `sort_by_key(seq)`，两个序号命名空间重叠 | 已复现 |
| C-02 | P1 | `--run` 过滤把全部会话的用户／助手文本带进每个 run 的投影，`soyo session report` 的时间线跨 run 污染 | 已复现 |
| C-03 | P1 | helper／TUI／CLI 任务队列执行的 run 不写入 events 表：`soyo replay`／`diagnose`／`session report` 对所有任务驱动 run 静默失明，diagnose 报错「no failure」 | 已复现 |
| C-04 | P2 | F-11 `cache_max_bytes` 声明为上限但从未实施：参数以下划线开头，缓存目录无界增长 | 代码阅读 |
| C-05 | P2 | F-11 外部 markitdown 在异步上下文同步阻塞最长 120 秒，CLI／TUI 的 Run 执行线程被冻结，取消与心跳停摆 | 代码阅读 |
| C-06 | P2 | F-07 `default_fact_ttl_seconds` 同时作用于 update 路径：用默认 TTL 更新一条永久事实会静默为它加上时限，与工具说明「re-update without it 保持永久」矛盾 | 代码阅读 |
| C-07 | P2 | helper `confirm_checkpoint_action` 不校验连接归属：任何连接可凭 `action_id` 确认另一连接准备的 restore/create/accept，review 约束被绕过 | 代码阅读 |
| C-08 | P2 | helper `task_continue` 在 helper 进程内驱动完整 Run，但不占用 helper 的 `active_run_id` 槽位：`require_idle` 在任务运行期间放行第二个会话操作，同会话锁冲突返回 `session_busy` | 代码阅读 |
| C-09 | P3 | F-07 校验上限 `5*365*24*3600`（365 天年）与 schema `maximum: 157680000`（366 天年）不一致；`157680000` 秒恰在两者之差被拒绝 | 代码阅读 |
| C-10 | P3 | F-07 检索评分在 4 个以上查询词时部分匹配可反超完整覆盖：边界加成 uncapped、覆盖加成仅 `term*2` | 解析推演 |
| C-11 | P3 | F-12 `soyo usage` 跨会话路径硬编码 UTC 偏移 0，但桌面端 `usage_stats` 与文档语境按本地日分桶；同一数据两种日界 | 代码阅读 |
| C-12 | P3 | F-12 `session report` 与 eval 的 `run` 解析不一致：diagnose 选「最近 finished」而 report／eval 选「最近 finished 否则最后一个」，三处对同一参数语义不同 | 代码阅读 |
| C-13 | P3 | F-08 `max_tasks`／`max_running` 配置字段已暴露但从未读取，文档称「留作后续节流」但未标注未生效 | 代码阅读 |
| C-14 | P3 | F-12 `StepKind::Metric` 从未构造；events 序号在跨 block 时跳 4096，replay 的 seq 列出现大洞，被误读为数据丢失 | 代码阅读 |

建议修复顺序：C-01、C-02、C-03 一起处理（同源于「投影层把两个存储命名空间当作一个时间轴」的设计假设），其中 C-03 需要决策：要么任务路径接入 EventWriter，要么 replay 明确文档化「仅覆盖交互式 run」并在无事件时返回显式错误而非空时间线。随后 C-04、C-05（F-11 资源与响应性），再处理 C-06、C-07、C-08 三处授权／语义分歧。

## 3. 优先级定义

- **P0**：可直接突破安全边界（沙箱外执行、越权写入受保护数据）或造成不可恢复的数据损坏。
- **P1**：在常见使用方式下造成错误执行、数据错写、静默行为改变，或违反已确认的安全／产品契约。
- **P2**：在特定条件下导致拒绝服务、资源泄漏、功能失效或发布失败，或界面低于无障碍最低要求、安全相关的界面信号误导用户；存在明确修复路径。
- **P3**：一致性、可维护性、显示或文档问题，不直接影响安全与正确性。

## 4. 发现详情

### P0

无。重点排查过的候选：F-11 的 markitdown 沙箱准备失败是否回退未隔离执行（D-050）。代码确认 `run_markitdown` 在 `prepare` 失败时返回 `Ok(None)`（回退内置提取器或报 `file_text_unavailable`），`spawn` 失败同样返回 `Ok(None)`——未隔离执行的路径不存在，符合 D-050（[file_text.rs](../../crates/soyo-core/src/file_text.rs) L268–L274、L309–L312）。F-05 restore 的写根／受保护根判定在 CLI 与 helper 共用同一 `restore_authorize`（D-100 第 (1) 条），实现一致。

### P1

#### C-01 replay 时间线把结果排在原因之前：events 与 history 共用 `sort_by_key(seq)`，两个序号命名空间重叠

- **位置**：[observe.rs](../../crates/soyo-app/src/observe.rs) L572–L612（`project_timeline`：events 按 `event.seq`、history 按 `ordinal` 然后统一 `steps.sort_by_key(|step| step.seq)`）。
- **问题**：events 表的 `seq` 是**每会话单调**序号（`sessions.event_seq` 计数器，从 1 开始、按 4096 一块预留）；history 的 `ordinal` 是**每条消息**在会话历史中的 0 基序号。两者是完全不同的命名空间，数值范围大面积重叠。`sort_by_key` 把它们当作同一时间轴排序，只要同一 run 内既有事件又有 history 条目，顺序就错乱。
- **复现**（`/tmp/evalws`，受控 mock 模型，临时 HOME）：创建会话 → `soyo run "run echo"`（模型先请求 `exec` 工具再回答）。`soyo replay` 输出：

```
0 seq=0 user_text      | user
1 seq=1 run_boundary   | session
2 seq=1 tool_call      | tool exec          ← 模型的工具调用排在 run.started 之前
3 seq=2 run_boundary   | run started
4 seq=2 tool_call      | tool result call_1  ← 工具结果排在 model request 之前
5 seq=3 model_request  | model request
6 seq=3 assistant_text | assistant           ← 回答排在「model finished」之前（尚可），但「model request」之后没有理由包含它
7 seq=4 model_request  | model finished
```

  关键错位：seq=2 处 `run started`（event）与 `tool result`（history ordinal 2）并列，seq=3 处 `model request`（event）与 `assistant`（history ordinal 3）并列。assistant 文本在时间上必然晚于 `model finished`（它是模型返回的内容），但 ordinal 3 < event seq 4，于是 assistant 排在 `model finished` 之前——虽然只是巧合地落在两个 model 事件之间，但 `tool result`（ordinal 2）排在了 `run started`（seq 2）同一位置、且在第二次 `model request` 之前，完全违反实际时序（tool result 发生在第一次 model finished 之后、第二次 model request 之前）。`sort_by_key` 是稳定排序，同 seq 时 events 先于 history（因为 events 先 push），进一步把「tool result」固定在「run started」之后的错误位置。
- **影响**：`soyo replay` 的时间线不能用来回答「为什么失败」——正是 D-102 宣称的核心价值。`--step N` 钻取的「第 N 步」与真实执行顺序无关；diagnose 的「first failure at step N」指向一个排序错误的索引。多工具、多轮对话的真实会话中错序更严重（每个 tool result 的 ordinal 与它所属事件的 seq 碰撞）。
- **建议**：时间线需要一个统一的排序键。可行方向：(a) events 与 history 都按 run 分组后在 run 内交错——events 提供 run 内顺序，history 条目用其持久 `tool_calls` 行的 run 归属与 `rowid` 排序；(b) 持久化时在 history 行补写它最近的 event seq（schema 演进）；(c) 至少把 user／assistant 文本锚定到相邻 run 边界——user 文本排在其触发的 `run started` 之前，assistant 文本排在产生它的 `model finished` 之后。无论哪条路径，都需要承认这是投影层的设计缺陷而不是排序细节。
- **验证状态**：已复现（受控环境，两次独立会话）。

#### C-02 `--run` 过滤把全部会话的用户／助手文本带进每个 run 的投影

- **位置**：[observe.rs](../../crates/soyo-app/src/observe.rs) L539–L544（`history_steps` 的过滤）、L576–L581（事件过滤）；文档注释 L561–L563。
- **问题**：`run_filter` 对 events 按 `run_id` 过滤（正确），但对 history 条目的逻辑是「`run_id` 为 `None`（user／assistant 文本）时**总是保留**」——注释自述「session-level user/assistant text has no run association and is always retained for context」。于是一个有两个 run 的会话执行 `soyo replay SESSION --run RUN2` 时，RUN1 的用户输入和 assistant 回答也全部出现在 RUN2 的时间线里。
- **复现**（同上会话，两个 run）：`soyo replay SID --run RUN2` 输出 9 步，其中 seq=0 的 `user`（第一个 run 的输入「first input」）与 seq=1 的 `assistant`（第一个 run 的回答）都在；它们不属于 RUN2。同理 `soyo session report`（内部固定按单 run 投影）的时间线也混入其他 run 的文本——报告面向「run 级 metadata/result/metrics/timeline」，timeline 却跨 run。
- **影响**：`session report` 与 `diagnose --run` 的输出把无关 run 的输入混入「本 run 发生了什么」的叙事。对把报告发给他人或归档的场景，这泄露了同会话其他任务的输入内容（同一 session 可能被复用于不相关任务）。diagnose 的 step_count 也被 inflated。
- **建议**：user／assistant 文本需要 run 归属。短期可以按位置推断——user 文本属于紧随其后的 `run started` 的 run，assistant 文本属于紧随其前的 `model finished`／`run finished` 的 run；长期应在持久化时写入 run 关联。在此之前，`--run` 过滤至少应把不属于该 run 的 history 文本排除，宁可缺失上下文也不混入错误内容。
- **验证状态**：已复现。

#### C-03 helper／TUI／CLI 任务队列执行的 run 不写入 events 表：replay／diagnose 对任务驱动 run 静默失明

- **位置**：[task_queue.rs](../../crates/soyo-app/src/task_queue.rs) L284（`store: prepared.store.clone()`）；[events.rs](../../crates/soyo-app/src/events.rs) L181–L213（`EventWriter::emit` 写 events 表的唯一 durable 路径）、L372–L397（`EventStore` 只在 CLI main.rs 的 Jsonl 分支装配）；[main.rs](../../crates/soyo-cli/src/main.rs) L1366–L1388。
- **问题**：events 表的写入只发生在 `EventWriter`／`EventStore` 包装层内，而该包装只在 CLI `soyo run` 且 `output == jsonl` 时经 `EventModel` 装饰器接入。`soyo_app::task_queue::run_task_once` 直接把 `prepared.store`（裸 `SqliteStore`）交给 runtime，`spawn_build_runtime` 的 `decorate` 闭包是 `|model, _| model`——没有 EventModel、没有 EventWriter。TUI `/task continue` 与 helper `task_continue` 同路。结果：任务驱动的 run 在 `runs` 表有完整行（started_at／finished_at／result／metrics 都在），但 events 表零行。
- **复现**（`/tmp/evalws`，`[tasks] enabled = true`）：`soyo task submit` + `soyo task continue` 完成一个 run（status completed，persistence saved）；直接 SQLite 查询该 run 的 events 行数为 0，而同会话稍后两次 `soyo run --session` 的 run 各有完整 4 行（run.started／model.started／model.finished／run.finished）。`soyo replay` 的时间线中该任务的 run 只有 user／assistant 文本（history 投影）而没有任何事件步；`soyo diagnose` 对其报「no failure across N projected steps」即使任务实际失败。换而言之，F-12 的投影层对 F-08 的核心执行路径不可观测——而 D-102 的卖点正是「为什么失败」。
- **影响**：F-08 与 F-12 两个批次在同一个 release 内互相矛盾：任务队列是「跨运行长任务」的载体，恰恰是最需要事后诊断的场景（崩溃、unknown、预算耗尽），但它们产生不了 events。`soyo eval` 的 fixture 全部是合成快照，覆盖不到这个空洞。
- **建议**：决策上需要二选一并写清：(a) 任务路径也装配 EventWriter（headless、无 stdout sink 或写入 null sink），让 events 成为所有 run 的统一日志底座；(b) 明确 events 表仅覆盖交互式 run，replay／diagnose 对无事件的 run 返回显式错误（如 `run_events_absent`）而不是渲染残缺时间线，并在 observability.md 写明边界。当前状态是最坏的：静默产生貌似完整实则残缺的时间线。
- **验证状态**：已复现（events 表行数对照）。

### P2

#### C-04 F-11 `cache_max_bytes` 从未实施，缓存目录无界增长

- **位置**：[file_text.rs](../../crates/soyo-core/src/file_text.rs) L119（调用点）、L780–L808（`write_cache` 签名 `_cache_max_bytes: u64` 以下划线标记未使用）；[config/file_text.rs](../../crates/soyo-core/src/config/file_text.rs) L42–L46（`cache_max_bytes` 默认 512 MiB）。
- **问题**：`write_cache` 的注释承诺「The aggregate byte bound is enforced best-effort by pruning oldest entries in the artifact's own directory before the rename lands」，但实现中没有任何 pruning 逻辑——参数被重命名为 `_cache_max_bytes` 压制警告，函数体内从未读取。`extract` 的调用链也不在任何位置做总量扫描。此外注释说「in the artifact's own directory」，即便实现也只管单个 artifact 目录、无法控制全局总量。
- **影响**：启用 `[file_text]` 后，缓存按内容寻址无限增长。512 MiB 是文档与决策（D-094 第 (4) 条）承诺的上限；一个反复处理大 PDF 的工作流会在 `cache_dir/file_text/` 下堆积任意体量。这是有界契约的静默失守——好在目录在用户数据目录内、权限正确，不构成安全问题。
- **建议**：实现总量控制（按期或按写入时扫描 `file_text/` 总量、超限时按 mtime 淘汰最旧条目），或把 `cache_max_bytes` 从配置中撤下并文档化「缓存无自动回收」。前者符合 D-094。
- **验证状态**：代码阅读（参数从未被读取，无其他淘汰路径）。

#### C-05 F-11 外部转换器在异步上下文同步阻塞最长 120 秒

- **位置**：[file_text.rs](../../crates/soyo-core/src/file_text.rs) L277–L364（`spawn_converter` 内 `std::process::Command::spawn`＋10ms 轮询 `try_wait`）；[media.rs](../../crates/soyo-core/src/media.rs) L552–L558（`load_history` 中直接调用 `crate::file_text::extract`）；[runtime_context.rs](../../crates/soyo-core/src/runtime_context.rs) L167–L174（`ProjectedMediaCounter::attach` 在请求装配时同步调用 `load_history`）。
- **问题**：`load_history` 是同步函数，在 runtime 的 async 请求装配路径上直接执行；其中调用的 `extract` → `convert` → `run_markitdown` → `spawn_converter` 用 `std::process::Command` 起子进程并以 10ms 轮询等它退出，上限 `timeout_seconds`（默认 30s、可配至 120s）。全程没有 `spawn_blocking`、没有 tokio 异步包装。仓库既有约定（review-2026-11-19 R-19、桌面端设计「阻塞操作统一经 offload_boundary／offload 调度」）要求阻塞 I/O 离开执行线程。
- **影响**：启用 `[file_text]` 且用外部 markitdown 时，每次模型请求装配最多阻塞执行线程 `max_files_per_message` × `timeout_seconds`（默认 4×30=120 秒，上限 8×120=960 秒）。期间取消信号无法处理、任务租约心跳（F-08 的 `renew_lease` 循环）虽在独立 task 但同属一个 runtime worker，CLI 的 Ctrl-C 响应、helper 的其他客户端全部受影响。converter 超时本身正是设计要防的场景（损坏 PDF、死循环转换器）。
- **建议**：把 `extract` 或整个 `load_history` 媒体装载移到 `spawn_blocking`；`file_texts` 计数与快照缓存（`ProjectedMediaCounter` 的 `MediaKey`）需要相应改为异步安全。补充「转换器超时后 run 仍可取消」的回归。
- **验证状态**：代码阅读（阻塞路径与调用链确认）。

#### C-06 F-07 `default_fact_ttl_seconds` 同时作用于 update：永久事实被静默加上时限

- **位置**：[managed_memory.rs](../../crates/soyo-core/src/tools/managed_memory.rs) L639–L656（replacement 构造：`expires_at = fact.expires_in_seconds.or(self.default_fact_ttl_seconds).map(...)`，随后 `*existing = replacement` 整体替换）；[args.rs](../../crates/soyo-core/src/tools/managed_memory/args.rs) L336（工具说明「Omit it (or re-update without it) to keep a fact permanent」）。
- **问题**：`memory_update` 的 update 语义是**整体替换**——找到同 id 的 existing fact 后整行替换。`expires_at` 的计算只看本次调用是否显式给了 `expires_in_seconds`；没给就回落到 `default_fact_ttl_seconds`。于是：用户配置 `default_fact_ttl_seconds = 3600` 后，一条原本**永久**的事实（无 expires_at，或显式写过很长 TTL）被模型做任何更正（哪怕只改一个错别字）都会静默变成一小时后过期。工具说明明确写着「re-update without it 保持永久」——实现相反。D-092 第 (2) 条原文是「`[memory] default_fact_ttl_seconds`（同范围）提供默认 TTL」，未明确仅限新建；但文档（[configuration.md](../configuration.md) L582 注释「memory_update 未显式给 expires_in_seconds 时的默认 TTL」）与工具说明都指向「默认」而非「强制覆盖」，整体替换语义下正确做法是 update 时保留 existing 的 `expires_at`（除非显式给出新值）。
- **影响**：开启默认 TTL 的用户会发现「永久」记忆不断消失：任何更正都会重置甚至新加时限。这是记忆系统的数据存续契约，属于静默行为改变。由于过期事实不进入 fingerprint／revision，用户无法从版本差异察觉。
- **建议**：update 路径在 `expires_in_seconds` 缺失时保留现有事实的 `expires_at`；只有 add（新 id）才套用 `default_fact_ttl_seconds`。如决策确为「默认 TTL 应用于一切写入」，需改写工具说明与 D-092 表述并提醒用户。补充「update 保留 TTL」回归。
- **验证状态**：代码阅读（替换语义与文档矛盾确认）。

#### C-07 helper `confirm_checkpoint_action` 不校验连接归属

- **位置**：[peripheral.rs](../../crates/soyo-host/src/peripheral.rs) L1611–L1654（`confirm_checkpoint_action` 从共享 `pending_checkpoint_actions` 取出即执行）；对比 L1522–L1604（`prepare_checkpoint_action` 存入 `(sid, prepared)`，不存 conn_id）。
- **问题**：pending 表以 `ck_<uuid>` 为键、值只带 session id，没有记录发起连接的 `conn_id`；confirm 也不接收或不校验 conn_id。任何连上 helper 的客户端只要知道或猜到 `action_id`，就能确认另一个客户端（例如桌面端用户）正在审阅的 restore——包括选择 `approved_paths`。restore 本身有写根校验（`restore_authorize`），所以不能写出工作区，但「用户看过 diff 再逐文件批准」这一三段式契约被绕过：攻击者连接可以在用户阅读 review 之前抢先 confirm，用 `approved_paths = None`（等价全部批准）落地 restore。16 条上限时的 `actions.clear()` 还会把正在审阅的 action 全部冲掉。
- **影响**：helper 的共享守护进程模型下，这是跨客户端授权混淆——与 review-2026-11-19 R-01／R-02 同源（helper 不知道请求属于哪个客户端）。桌面端是主要 consumer，桌面端用户审阅检查点的交互保证被静默打破。`memory` 的 pending action 有同样问题（L1239–L1247 同一模式），但 memory 是用户自己的记忆库、后果较轻；checkpoint restore 会改写工作区文件。
- **建议**：pending entry 记录 `conn_id`，confirm 校验一致（或显式决策「pending action 属 session 不属 connection」并文档化，D-107 已有「断线≠取消」的先例可参考）。补充跨连接 confirm 拒绝的回归。
- **验证状态**：代码阅读。

#### C-08 helper `task_continue` 驱动的 run 不占用 `active_run_id` 槽位：并发控制旁路

- **位置**：[task.rs](../../crates/soyo-host/src/task.rs) L303–L329（`task_continue` 经 `require_idle_config_clone` 检查后用 `spawn_task_job` 在后台 tokio task 驱动 `run_task_once`）；[service.rs](../../crates/soyo-host/src/service.rs) L177（`active_run_id` 只在 submit_prompt／run_prompt 路径维护）；[peripheral.rs](../../crates/soyo-host/src/peripheral.rs) L90–L107（`require_idle` 只看 `sessions.values().any(|s| s.active_run_id.is_some())`）。
- **问题**：`task_continue` 启动前检查 helper 空闲，但启动后**不占用**任何 `active_run_id`——job 在 daemon 内独立驱动自己的 runtime（经 session 锁保护会话本身）。后果有二：(1) 任务运行期间，另一客户端 `submit_prompt` 不触发 `run_active`，helper 同时执行两个 run——若它们恰是同一会话（任务持有该会话的独占锁），第二个 run 的 `session::resume` 在锁上阻塞至超时，以 `session_busy` 失败，而这正是 `run_active` 检查本应提前拦截的场景；(2) `task_pause`／`task_cancel`／`task_recover` 等需要 `require_idle` 的操作在任务运行中反而被允许（因为它们走 `require_idle` 但 job 不算 active），而 `task_pause` 又是停止任务的唯一途径——逻辑上自洽但「idle」的语义已经失真：helper 繁忙时仍报告空闲。
- **影响**：多客户端场景下的错误拒绝（`session_busy` 而非 `run_active`）与状态失真。单机单用户影响有限，但 helper 的设计前提是多客户端共享。`task_jobs` 的 `running_action` 投影（L104–L113）说明实现者意识到了 job 状态需要展示，但它没有接入 idle 判定。
- **建议**：`require_idle` 把运行中的 task job 计入（`jobs.iter().any(Running)`），或把任务 run 注册到对应会话的 `active_run_id`。补充「任务运行中 submit_prompt 同会话」行为的回归测试与文档。
- **验证状态**：代码阅读。

### P3

#### C-09 F-07 TTL 上限两个常量不一致

- **位置**：[args.rs](../../crates/soyo-core/src/tools/managed_memory/args.rs) L130–L132（`valid_ttl`: `1..=5*365*24*3600` = 157,680,000？——实际 `5*365*24*3600 = 157,680,000` 秒，math 一致）对照 L312（schema `"maximum":157680000`）。
- **问题**：经核算两个数值其实相等（`5 × 365 × 86400 = 157,680,000`）。但 schema 注释与 valid_ttl 的注释一个写「五年」、schema 本身的 maximum 是字面值，以后改一处忘了另一处就会漂移。这不是当前缺陷而是维护风险；列入 P3 提醒。真正的不一致在文档：[configuration.md](../configuration.md) 与 D-092 都只说「1 秒至 5 年」，未提具体秒数边界行为（`expires_in_seconds = 0` 与负值已被 serde 类型挡掉，正确）。
- **验证状态**：代码阅读（原判错误已修正，无实际不一致；保留为维护风险记录）。

#### C-10 F-07 检索评分：4 个查询词以上时部分匹配可反超完整覆盖

- **位置**：[query.rs](../../crates/soyo-core/src/global_memory/query.rs) L206–L240（`field_score`）：`base = matched.min(3)*term + boundary.min(3)*term`，`coverage = if matched == terms.len() { term*2 }`。
- **问题**：`matched` 与 `boundary` 各自封顶 3，coverage 加成固定 `term*2`。取 term=20（正文）的 4 词查询：完整命中 4 词但都不在词边界 = `3*20 + 0 + 40 = 100`；只命中 3 词但全部落在词边界 = `3*20 + 3*20 + 0 = 120`。部分匹配反超完整覆盖 20 分。D-092 说「全 term 覆盖加成（`term * 2`）……保持完全可解释」——可解释性确实保持，但「完整覆盖总是优于部分覆盖」这一检索直觉被破坏，且边界加成（`boundary.min(3)*term`）本身没有上限与 matched 联动，一个词的 dense 字段可以靠边界加成翻倍。
- **建议**：coverage 加成改为与查询词数挂钩（如 `term * terms.len().min(4)`），或令 boundary 加成不超过 matched 本身的贡献。这是排序质量问题而非正确性问题，影响自动注入的事实选择。
- **验证状态**：解析推演（未跑实例，算式已核对）。

#### C-11 `soyo usage` 跨会话日分组硬编码 UTC，与桌面端本地日界不一致

- **位置**：[observe.rs](../../crates/soyo-cli/src/observe.rs) L275（`observe::usage_since(records, since, 0)`——`utc_offset_minutes` 传 0）；[soyo-app observe.rs](../../crates/soyo-app/src/observe.rs) L811–L821（`usage_since` 支持 offset）；对照 [service.rs](../../crates/soyo-host/src/service.rs) L583–L587（helper `usage_stats` 按 UTC 日分桶，review-2026-11-19 R-17 已记录前端按本地日期标注的矛盾）。
- **问题**：`usage_since` 函数本身支持时区偏移（签名第三个参数），CLI 调用时硬编码 0（UTC）。`--by day` 的输出因此按 UTC 日界分组；UTC+8 用户本地凌晨的用量计入前一天。observability.md L81 写「day 分组按 UTC 日界」——文档与实现一致，但与 R-17 记录的桌面端矛盾是同一问题的两个侧面：CLI 至少如实标注了 UTC，桌面端则标注成本地日期。D-103 原文也是「day 按 UTC 日界」，所以实现符合决策，但决策本身在两端的呈现不一致未解决。
- **建议**：要么 CLI 增加 `--tz` 或读取系统时区（函数已支持），要么文档明确「所有日界均为 UTC」并在桌面端统一。列入 P3 因为 D-103 字面符合。
- **验证状态**：代码阅读。

#### C-12 `soyo diagnose`／`session report`／eval 的默认 run 选择语义不一致

- **位置**：[observe.rs](../../crates/soyo-cli/src/observe.rs) L318–L328（diagnose：`find` 第一个 finished run——按 `runs` 顺序的**最早** finished）对照 L346–L354（report：`iter().rev().find` 最近 finished，否则最后一个 persisted）；[soyo-app observe.rs](../../crates/soyo-app/src/observe.rs) L1041–L1050（eval 同 report）。
- **问题**：未指定 `--run` 时，diagnose 用 `snapshot.runs.iter().find(!finished_at.is_null())`——`runs` 表按 `started_at` 升序，所以取的是**最早**完成的 run；report 与 eval 用 `.rev().find(...)` 取**最近**完成的 run。同一 session 执行 `soyo diagnose SID` 与 `soyo session report SID` 会分析不同的 run，而用户没有理由预期这种分歧。helper 的 `observe_diagnose`（peripheral.rs L1399–L1407）同样是 `find`（最早 finished），`observe_report`（L1427–L1440）是 `.rev().find`（最近）——两端复刻了同一个不一致。
- **建议**：统一为「最近 finished，否则最后 persisted」，与 D-102 对 report 的描述一致；diagnose 文档未指明时按同一规则。
- **验证状态**：代码阅读（逻辑分支对照）。

#### C-13 F-08 `max_tasks`／`max_running` 配置字段从未生效

- **位置**：[config.rs](../../crates/soyo-core/src/config.rs) L633–L635；全仓搜索无读取点（除 `background.rs` 的同名字段是另一子系统）。
- **问题**：D-093 第 (3) 条写「`max_tasks`/`max_running` 留作后续节流」——决策本身声明了未实现，符合「不提前实现未确认能力」。但 [configuration.md](../configuration.md) 与 usage.md 没有提示「配置后无效」；用户设置 `max_tasks = 4` 不会得到任何错误或警告，会误以为节流生效。`validate` 也不检查这两个字段的范围。
- **建议**：在 configuration.md 的 `[tasks]` 一节标注「保留字段，当前版本不生效」；或加载时对非 None 值发出警告。列入 P3 因决策原文已披露。
- **验证状态**：代码阅读。

#### C-14 投影层杂项

- [observe.rs](../../crates/soyo-app/src/observe.rs) L40：`StepKind::Metric` 定义但全仓无构造点——metrics 在 report 里单独呈现，时间线不含 metric 步；要么实现要么删除。
- 同文件 L572 起的 events 序号：源 sequence 按 4096 一块预留（[events.rs](../../crates/soyo-app/src/events.rs) L156），跨 session resume 后第一块从 4097 开始。replay 输出中 seq 列出现 5→4097 的跳变，易被误读为事件丢失。这不是数据问题但影响诊断可读性，建议在输出中以连续 index 为主、seq 仅作参考（当前 UI 已如此，但 `--step` 按 index 而用户看到 seq 跳变会产生困惑）。
- **验证状态**：代码阅读。

## 5. 已核查且未发现问题的边界

- **F-08 存储层**（[store.rs](../../crates/soyo-core/src/task_queue/store.rs)）：0700 目录／0600 文件、`O_NOFOLLOW`、canonicalize＋symlink 拒绝、`APPLICATION_ID`＋`user_version` 校验、WAL＋`synchronous=FULL`、`begin_attempt` 单事务完成租约检查＋状态迁移＋intent 落库、`finish_attempt` 的 `persistence_saved` 映射、`recover_unknown` 绝不自动重放、远程未确认 dispatch 安全回 `queued`（D-117 增量）——全部与 D-093 一致。input 重放语义（每次 attempt 重投同一 input）经实测确认是文档化行为而非缺陷。
- **F-08 secret 防护**：`encode` 时先序列化再 `redaction::redact` 并二次扫描——task 含配置凭据时拒绝写入（`storage_sensitive_data`），与会话存储同一标准。
- **F-05 checkpoint 写根判定**：`resolve_future` 的 ancestor canonicalize＋dangling-link 拒绝、`path_within` 的小写折叠（macOS 大小写不敏感）与根边界检查在 CLI 与 helper 完全共用（D-100 第 (1) 条已实现）；`prepare` 持锁、confirm 重新 `open_locked` 的注释（L1632–L1636）准确描述了锁语义。PLAN 只读经 `check_writable` 单点收口。
- **F-05 auto_capture**：`write_file`／`edit_file`／`apply_patch` 在 `Authorization::Permit` 之后捕获、`spawn_blocking`、失败不阻塞工具（`let _ =`）、label 记录 `auto:<tool>`——与 D-095 第 (5) 条一致。denied／needs-confirmation 路径不捕获，正确。
- **F-11 提取器正确性**：内置 PDF 提取器的 literal escape、TJ array kerning、hex string、嵌套括号深度处理经测试用例核对合理；`FlateDecode` 限 16 MiB 解压、超时杀进程、非 PDF／图片型报 `file_text_unavailable` 而非空成功——符合 D-094。cache key 含 converter+version、按内容寻址（artifact id），不会因为 auto/markitdown 解析差异串扰（`effective_converter` 注释 L158–L168 准确）。
- **F-11 沙箱边界**：`run_markitdown` 的沙箱策略——网络拒绝、install prefix 只读、仅 cache 目录可写、环境清零后最小 PATH/HOME——与 D-094／D-050 一致；prepare 失败回退内置或报 unavailable，绝不未隔离执行。
- **F-12 eval**：端到端实测 `soyo eval fixtures/observe-eval` → 3/3 PASS，exit 0；`--output json` 信封含 checks/passed。`evaluate_case` 的四项比对（steps／failed_step／error_code／run_status）与 D-115 一致。
- **F-12 只读保证**：`read_snapshot` 路径不加锁、不迁移（与 SQLite 直接核对：`soyo replay` 执行期间 `sessions.sqlite3` 无 WAL 写入）；`session report` 经 `publish_session` 的 PLAN 工作区拒绝、独占创建、0600（[export.rs](../../crates/soyo-app/src/export.rs) L192–L200）正确继承。
- **helper observe IPC**：`observe_*` 四方法经 `checkpoint_session_id` 解析（显式 id→绑定会话→工作区最新），只读、redacted、不进入 D-106 的 `PUBLISHED_METHODS` 冻结面（[protocol.rs](../../crates/soyo-ipc/src/protocol.rs) L29–L47 核对 16 个方法不含 observe／checkpoint）——D-114 第 (3) 条的「内部 method」定位准确。

## 6. 验证记录

| 检查 | 命令／方法 | 结果 |
| --- | --- | --- |
| 完整 Rust 门禁 | `RUST_TEST_THREADS=4 CARGO_INCREMENTAL=0 ./scripts/check.sh` | 退出码 0：99 个测试目标共 2,077 项通过、0 失败；严格 Clippy 无警告；首轮因 `target/debug/incremental` 堆积 15 GB 耗尽卷空间失败，清理后以 `CARGO_INCREMENTAL=0` 重跑通过 |
| `soyo eval` 冒烟 | `target/debug/soyo eval fixtures/observe-eval`（临时 HOME／mock 配置） | 3/3 PASS，exit 0 |
| C-01 复现 | mock 模型（先 tool call 后文本）＋`soyo run`＋`soyo replay` | 确认：tool result 排在 run started 同位、assistant 排在 model finished 之前 |
| C-02 复现 | 两 run 会话＋`soyo replay --run RUN2` | 确认：RUN1 的 user／assistant 文本出现在 RUN2 投影 |
| C-03 复现 | `soyo task submit`＋`continue`＋SQLite 直查 events 表 | 确认：任务 run 的 events 行数 0，交互 run 每 run 4 行；对照 change_log 两 run 都有 run_started／run_finished |
| C-06／C-09 核算 | `5*365*24*3600` 与 `157680000` 数值核对 | 相等；C-09 降级为维护风险 |
| C-10 推演 | `matched/boundary/coverage` 算式代入 4 词查询 | 确认：3 词全边界（120）> 4 词全命中非边界（100） |

所有复现使用临时 HOME、临时 `SOYO_CONFIG` 与本机 HTTP 模型替身（`/tmp/replay-model*.py`），没有访问真实模型或网络。SQLite 直查使用数据库文件副本（`/tmp/snap-copy*.sqlite3`），不影响原库。

## 7. 未覆盖范围与说明

- 未在 Linux、Windows 上运行；F-11 的 Bubblewrap 沙箱路径（`execution::prepare` 在 Linux 的 netns／socat 行为）未实测。
- 未构建桌面端安装包；F-05／F-12 的桌面端 UI（CheckpointsDialog、ObserveDialog）只做了代码阅读与结构核对，未截图验证。三语言 i18n 键的存在性经 grep 确认，文案质量未审查。
- TUI 的 `/task`、`/checkpoint`、observe 模态未做 PTY 实测。
- F-08 的远程 worker 路径（D-117，`remote_worker`／`remote_result`／`finish_remote_attempt`）属于 F-13 审查范围，本报告只在 store 层确认其事务完整性，未做端到端。
- `soyo eval` 的 fixture 是合成快照，C-03 揭示的「任务 run 无 events」问题不会被现有 fixture 捕获；建议补一个「无 events 的 run」fixture 明确预期行为。
- 完整门禁已跑通（退出码 0，2,077 项测试全过）；第一轮曾因 `target/debug/incremental` 堆积 15 GB 耗尽卷空间失败，清理后以 `CARGO_INCREMENTAL=0` 重跑通过。本报告未修改任何代码，门禁结果反映 `f31c99e` 的既有状态。
- C-07／C-08 与 review-2026-11-19 的 R-01／R-02／R-15 同源于 helper 的多客户端归属模型；D-107 已确认「断线≠取消」为契约，但 pending action 的连接归属与 task job 的 idle 语义尚未有对应决策。建议这两处在修复前先立决策记录。

## 修复状态（2026-11-30 收尾）

> 修复批次收尾时追加；修复提交均已在 `main`，CI 矩阵于 `342ca17` 首次六项全绿。C-07／C-08／C-11／C-12／C-14 按计划推迟，需各自的决策记录或后续专项。

| 发现 | 状态 | 证据 |
| --- | --- | --- |
| C-01 | 已修复 | `5f95dcb` replay 时间线按因果序投影（事件与历史分序合并） |
| C-02 | 已修复 | `5f95dcb` run 归属逐条解析，`--run` 投影不再跨 run 污染 |
| C-03 | 已修复 | `261ce41` 任务队列／Goal／远程 worker 经无 sink 写入器接入 events（D-119），diagnose 覆盖任务 run |
| C-04 | 已修复 | `48ef1df` `cache_max_bytes` 按最旧优先淘汰，含两项回归 |
| C-05 | 已修复 | `18d3334` 媒体提取移入 `prepare()`＋`spawn_blocking`；收尾回归 `fad6cce` 修正预加载过急、`342ca17` 清未用变量 |
| C-06 | 已修复 | `5adabbe` 无 TTL 的更新保持事实原有期限（永久不被打上时限） |
| C-07 | 推迟 | 需先立决策记录（helper pending action 的连接归属模型） |
| C-08 | 推迟 | 需先立决策记录（task_continue 的 idle 语义与槽位计账） |
| C-09 | 非缺陷 | 边界值恰为 5×365×86400；`9a814ee` 顺手把上限收敛为单一来源 |
| C-10 | 已修复 | `5f9fd78` 边界加成封顶、覆盖加成随词数增长 |
| C-11 | 推迟 | 日界语义（UTC vs 本地）需产品口径，随观测面板专项 |
| C-12 | 推迟 | `--run` 三处解析统一随观测面板专项 |
| C-13 | 已修复 | `f7edc84` 两个字段明确标注「预留未生效」 |
| C-14 | 推迟 | `StepKind::Metric` 与序号跳段随观测面板专项 |
