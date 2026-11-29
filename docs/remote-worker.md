# 远程 worker 与内容寻址同步

F-13 的第三条远程增量（D-113 (c)，实现决策见 D-117）：`soyo remote-worker` 在另一台机器上执行任务，工作区输入与产物以内容寻址清单加 blob 往返，属主 helper 保有任务真相与显式合入权。

## 定位与信任模型

- **出站 only**：worker 作为客户端经既有 `[remote]` HTTP(S)+bearer token 传输连接属主 helper（见[使用指南](usage.md)）。远端机器不开放入站端口，不需要反向可达。
- **同一认证路径**：worker 使用 `run_kinds = ["remote"]` 的 bearer token，不引入第二套身份或密钥分发。token 撤销后 worker 的下一次请求即 401。
- **独立信任域**：worker 机器是另一个信任域。属主 helper 只下发任务输入与工作区文件的相对路径／内容，绝不下发模型密钥、凭据或其他宿主机密；worker 上报的摘要、改动清单与结果一律按外部输入处理——base 摘要对照持久化快照、blob 摘要重新计算、文本在入库前脱敏。
- **执行边界不迁移**：worker 用自己的配置、模型 profile、限额与原生 sandbox（macOS Seatbelt／Linux Bubblewrap+Seccomp）执行 Run；任务的工作模式与权限模式沿用任务记录。`Manual Approval` 任务不允许分配给远程 worker（`task_authorization`），因为远端没有交互式审批人；**`bypass` 任务同样拒绝分配**——`bypass` 跳过人工审核与属主侧路径限制，把这一组合放到属主无法实时审计的机器上执行目前不开放。要远程执行的任务以 `auto` 权限提交；已按 `bypass` 提交的任务须取消后重新提交，不能改派。**这是当前的安全默认而非终态产品决定**：是否引入「属主显式授权某 worker 执行 bypass」的凭据化机制（例如按 worker 粒度校验其自述 sandbox 能力并记录审计指纹）留待项目负责人决策，见 `docs/reviews/review-2026-11-29-sdk-remote.md` SR-06。
- **工作区内容按原样同步**：清单包含任务工作区内的普通文件（`.git`、符号链接与 gitignore 排除项除外）。属主侧的模型密钥与凭据库不会下发，但工作区自身可能含机密文件（如 `.env`）；若这些文件不应出现在 worker 机器上，请先用 `.gitignore` 排除或不要派发该任务。

## 快速开始

属主侧（helper 主机）：

```toml
[remote]
enabled = true
bind = "0.0.0.0:8443"
[remote.tls]
cert_path = "/etc/soyo/server.crt"
key_path  = "/etc/soyo/server.key"
```

```sh
soyo --config /path/to/config.toml credentials token issue --ttl-days 30
soyo --config /path/to/config.toml task submit '为仓库补齐 CHANGELOG'
soyo --config /path/to/config.toml remote workers
soyo --config /path/to/config.toml remote assign TASK_ID build-01
```

远端机器（自带模型配置与凭据）：

```sh
export SOYO_REMOTE_TOKEN=soyo_rt_...
export SOYO_REMOTE_CA=/etc/soyo/server.crt   # 自签或私有 CA 时
soyo --config /path/to/worker.toml remote-worker \
  --endpoint https://helper.example:8443 \
  --workspace ~/soyo-worker \
  --worker-id build-01
```

`--worker-id` 缺省取主机名（未显式设置时也读 `SOYO_REMOTE_WORKER_ID`）；同一 helper 上应保持唯一且稳定，任务绑定按这个 id 持久化。worker 每次连接都会重新注册，helper 重启后无需重新派发。

任务完成后结果只入库，需在属主侧显式合入：

```sh
soyo --config /path/to/config.toml remote show TASK_ID
soyo --config /path/to/config.toml remote apply TASK_ID
```

## 协议方法

全部为内部方法（不属于 D-106 冻结面），沿用同一 NDJSON 帧、`PROTOCOL_VERSION` 握手与「断线≠取消」语义：

| method | 方向 | 作用 |
| --- | --- | --- |
| `remote_worker_register` | worker → helper | 注册/刷新 worker id、arch、sandbox 能力与版本 |
| `remote_workers` | 客户端 → helper | 列出注册表（last_seen、当前进度） |
| `remote_task_assign` | 客户端 → helper | 把 queued 任务绑定到 worker id（`worker_id: null` 解除） |
| `remote_task_claim` | worker → helper | 取走最早绑定给该 worker 的 queued 任务，建立租约与 dispatch intent，返回工作区清单 |
| `remote_task_start` | worker → helper | 工作区物化完成后确认 Run 启动（副作用边界） |
| `remote_task_heartbeat` | worker → helper | 续租；返回 `cancel` 表示 pause/cancel 已请求 |
| `remote_task_progress` | worker → helper | 上报 `syncing`/`running`/`finishing` 等阶段 |
| `remote_blob_get` | worker → helper | 分块下载工作区 blob（`offset` + 1 MiB 块） |
| `remote_blob_begin` / `remote_blob_put` / `remote_blob_finish` | worker → helper | 分块上传产物 blob，finish 时校验摘要 |
| `remote_task_finish` | worker → helper | 上报 Run 结果与改动清单（只入库，不写工作区） |
| `remote_task_apply` | 客户端 → helper | 显式三方合入 |
| `remote_task_show` | 客户端 → helper | 任务视图＋暂存结果 |

`lease_ttl_ms` 可在 claim 时指定（1000..=600000，默认 60000）；协商值随租约行持久化（任务库 schema v2 起），之后每次心跳续租都沿用该值，不会退回默认 60 秒。worker 每 10 秒心跳续租。心跳失败或 `cancel` 会取消远端 Run。

心跳与 `remote_task_start` 携带的 `attempt` 会与派发记录对照：报出过期或未知 attempt 号的请求以 `task_dispatch_conflict` 失败，不会续租或误标 running。心跳成功应答里 `renewed` 恒为 `true`——丢租与 attempt 失配都走**错误**应答（`task_lease_lost`／`task_dispatch_conflict`）而不是 `renewed = false`；该字段仅为 wire schema 稳定保留，worker 以错误为停止信号。

并发与资源模型：worker 进程串行执行任务，但属主侧把**已确认启动**（`remote_task_start`）的远程尝试计入与本地 Run 相同的并发预算——本地在跑 Run 数＋远程在飞尝试数不超过 `MAX_CONCURRENT_RUNS`（4），超限的 start 以 `run_active` 失败（lease 保持有效，worker 可稍后重试 start）。槽位在 `remote_task_finish` 或租约过期恢复时释放。注意这仍是**软上限**：helper 重启会清空进程内注册表，而 worker 机器上的 Run 是否真正停止由 worker 自己的心跳存活约束；模型用量汇总记账（按 worker 归因的 quota 视角）同样留待后续决策。

派发失败的终态：claim 时工作区扫描／清单打包失败（超限、I/O 错误或扫描期间内容变化）会把租约释放并跳过该任务继续扫描后续候选；同一任务连续 3 次派发准备失败即转为 `blocked` 并记录失败原因，不再每次 claim 都全量重扫。修正工作区后取消并重新提交任务（或经 `resolve --retry` 路径，它会重置失败计数）。

## 任务与租约状态机

远程派发复用 `task_*` 三表，不复制任务状态：

1. `remote_task_assign`：仅 `queued` 任务可绑定；`Manual Approval` 与 `bypass` 均拒绝（见上文信任模型）。
2. `remote_task_claim`：取得既有租约（`owner = remote:<worker_id>`），记录 attempt 与 dispatch intent，任务进入 `running`，但 dispatch 仍为 `intent`。
3. `remote_task_start`：worker 物化工作区后把 dispatch 标为 `running`。这一步之前没有任何工具或模型副作用。
4. 心跳续租直到 Run 结束；`remote_task_finish` 走与本地 attempt 相同的状态机（`completed`/`failed`/`waiting_unknown` 等）。

过期恢复（显式 `soyo task recover`，以及每次 `remote_task_claim` 前对该 worker 名下任务的自动恢复）：

- **intent + 租约过期**：worker 从未确认启动，无副作用 → dispatch 记 `expired`，任务回 `queued`，可被再次 claim。
- **running + 租约过期**：Run 可能已产生副作用 → dispatch 记 `unknown`，任务进入 `waiting_unknown`；只有显式 `soyo task resolve TASK_ID --retry`（或 `--block`）才继续，绝不自动重放。

远端 worker 自身中止（物化失败、网络中断）不会伪造结果：租约自然过期后按上述规则处理。

租约续期与 finish 的过期语义：续租与结果接收只校验租约行存在且 owner 匹配，**不校验未过期**——一个已过期但尚未被恢复的租约上，迟到的真实心跳与 finish 仍会被接受。这是有意设计：recover 扫描与 finish 存在竞态，宁可接受迟到的真实结果也不误丢副作用证据；`waiting_unknown` 的建立仍由过期扫描保证。注意其推论——僵尸 worker（租约过期、任务已进入 `waiting_unknown`）的后续心跳仍能续租成功；它不造成错误副作用，因为 finish 侧的三方校验（run_id、attempt、dispatch 记录）仍然成立，而任务终态推进只由 `finish`／显式 resolve 决定。worker 端在心跳收到错误、或心跳成功但任务已被回收重派时（attempt 失配报 `task_dispatch_conflict`）自行停止。

## 工作区同步与边界

- **清单**：claim 时扫描任务会话工作区（`TaskRecord.workspace`），生成 `(path, sha256, size, executable)` 清单。遵循 `.gitignore`（仅 git 仓库内生效），永久排除 `.git`、符号链接与特殊文件；忽略工作区外的数据／状态／缓存目录。
- **上限**：10000 文件、64 MiB 总量、单文件 16 MiB；改动清单最多 256 个文件。清单序列化后还必须落在 4 MiB 派发帧预算内。超限 fail closed（`remote_sync_limit`），不会静默裁剪。
- **blob 存储**：`<data_dir>/remote/blobs/<sha 前两位>/<sha>`（0600），写入与整读都校验 SHA-256；分块上传按 offset 追加，finish 时才校验摘要并原子改名。`remote_blob_begin` 声明的 `total_bytes` 记录在 `<data_dir>/remote/tmp/<sha>.declared` sidecar 中：chunk 追加超过声明总量即拒绝（`invalid_args`），finish 尺寸与声明不一致同样拒绝，成功 finish 后 sidecar 清除；无论是否声明，累计字节都不得超过单文件 16 MiB 硬上限。`<data_dir>/remote/manifests/<task_id>.json` 保存派发快照，是 apply 的权威 base。
- **传输分块**：帧上限为 8 MiB，blob 以 1 MiB 原始字节分块（base64 后仍远低于上限）。
- **worker 侧目录**：`--workspace` 下每个 attempt 使用独立目录 `<task_id>-<attempt>`，不复用上一次尝试的现场；执行结束后保留供排查。

## 显式 apply 与三方检查

`remote_task_apply` 只在任务 `completed` 且存在暂存结果时工作：

- **base 取自已持久化的派发快照**，不信任 worker 自报的 `base_sha256`；不一致直接 `conflict`。
- 每个路径重新校验：工作区相对路径、无 `..`／绝对路径、路径链无符号链接、不命中受保护存储。
- 三方判定：本地摘要 == 新摘要 → `unchanged`；本地摘要 != base 且 != 新摘要 → 冲突；否则写入或删除。
- **全有或全无**：任一冲突则不写任何文件，返回冲突清单；成功时返回逐文件 receipt（`created`/`modified`/`deleted`/`unchanged`）。重复 apply 幂等。
- 可用 `--path` 只合入选定的文件；未出现在结果中的路径会报 `invalid_args`。
- 合入只保留可执行位：写入文件权限归一为 0755（可执行）或 0644，其他权限位不随远端传播。

## 已知限制

- blob 与 manifest 目录没有垃圾回收；清理需手动删除 `<data_dir>/remote/`（不影响任务记录，但会令已暂存结果的 apply 失败）。
- 一个 worker 进程串行执行任务；同一 worker id 不应并发运行多个进程。
- 远端 Run 的时长由 worker 运行时自身的限额与心跳存活共同约束，属主侧不额外设定远端执行超时。
- 工作区同步只覆盖普通文件；符号链接、`.git` 内部对象与 gitignore 排除的构建产物不会传输。worker 端不保留 git 元数据，因此远端 Run 内不能使用依赖 `.git` 的工具。
- 属主侧 `remote_workers` 注册表不持久化：helper 重启后列表为空，worker 重连即恢复。

## 验证

- `soyo-core`：清单扫描（gitignore／符号链接／.git 排除与上限）、blob 往返与分块上传（含声明总量与硬上限拒收）、工作区 diff、三方 apply（写入、幂等、divergence 拒绝、base 不一致拒绝、路径穿越拒绝）、TaskStore 的绑定／远程结果入库／intent 回队／已启动不重放、租约 TTL 持久化与续租沿用、schema v1→v2 迁移、派发失败计数转 `blocked`、`current_dispatch` 查询。
- `soyo-host`：自签证书 HTTPS 回环端到端——注册、绑任务、claim、下载输入 blob、start/heartbeat/progress、上传结果 blob、finish、show、apply、divergence 拒绝、未确认 intent 回 `queued`、已确认启动进入 `waiting_unknown` 且不自动重放、显式 resolve 后可再次 claim；bypass 任务在 assign 与 claim 双侧拒绝、start/heartbeat 的 attempt 失配报 `task_dispatch_conflict`、声明总量外的 blob chunk 拒收。
- `soyo-cli`：`cargo test -p soyo-cli --test remote_worker` 用真实 helper（HTTPS＋自签证书）、真实 `soyo remote-worker` 进程与固定模型替身（一次 `write_file` 工具调用）跑通提交→绑定→claim→物化→执行→上报→显式 apply 的完整链路；不依赖真实模型端点或网络。
