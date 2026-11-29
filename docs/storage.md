# SQLite 存储组件

`SqliteStore` 在调用方指定的数据目录内创建 `sessions.sqlite3`。配置层的默认数据目录为 `$XDG_DATA_HOME/soyo`，未设置时为 `~/.local/share/soyo`；CLI 已接入会话创建和查询。新数据库采用私有文件权限，拒绝跟随数据库文件符号链接。

存储组件使用 bundled SQLite、WAL、`synchronous=FULL` 和外键；每批 `StoreChange` 在一个事务中提交，事务失败回滚。会话、完整历史、运行、工具意图／结果、确认请求、显式事件和关键状态变化日志分别保存。事件序号按会话持续递增；逐 token 文本 delta 不写入数据库。状态日志用于恢复与追踪，不等同于 P6 面向外部的完整 JSONL 事件。

调用者提供当前配置引用的凭据和请求头值。消息、工具参数／结果和运行结果在保存前遮蔽已知值及其常见 JSON 转义形式；无法安全遮蔽的关键标识、字段冲突和不透明签名状态采用失败关闭，避免破坏关联或签名。SQLite 不承诺识别未知秘密，也不会回溯清除以前不被识别的历史值。

共享脱敏会递归检查嵌套 JSON，包括 Unicode 转义。配置已知凭据后，重复对象键、解析递归超限、超出解析器数值范围，或脱敏重编码将改变数字表示的内容会失败关闭，避免遗漏字段或展示与实际操作不一致的数据。可安全解析且没有秘密的文本保留原文。

会话文件锁通过实际进程竞争及强制终止测试；不同会话可并行运行，查询不要求会话锁。数据库初始化也通过独立文件锁串行化。会话模式或工作区变更前先同步保守的安全检查点，变更事务完成后收敛为当前状态；崩溃时检查点保留所有可能位置，恢复前先检查 PLAN 目录，再打开数据库。旧会话若没有检查点，非空 WAL 使用校验帧和滚动校验和的内存快照，不创建或修改 SQLite 附加文件。旧会话快照的数据库文件和 WAL 各上限 512 MiB，超出时明确报错；正常新会话依赖小型检查点，不受此预检上限影响。

内部 schema 当前为 3。识别旧版本后先通过 SQLite 在线备份生成独立文件（文件名携带原版本号）、检查并同步到磁盘，再在单个事务内依次应用全部待迁移步骤并更新版本；迁移失败保留原库与备份。版本更高或库损坏时拒绝打开。中断恢复将运行中的工具标记为 `unknown`，保留已保存的结果并原子补齐悬空协议消息；确认和输入中断不恢复授权，也不重放。后台启动意图先持久化，子任务使用可关联的标识，执行前保存子工具意图、执行后保存结果；会话详情可列出后台状态。恢复不重放任务，无法确认的结果标记为 `unknown`。强制终止 Soyo 后后台子进程可能继续运行，未知状态不表示进程已停止；正常结束则等待清理。内存存储不会因本组件存在而成为持久存储。

Schema 3 为 `sessions` 表新增 `archived_at INTEGER` 可空列及索引。**归档**（archive）是可逆元数据：置位 `archived_at` 后，会话默认从列表页隐藏，但消息、运行与全部历史保持原样，恢复（unarchive）清零该列即可按原状继续使用；重复归档保留首次时间戳，归档与恢复均不改变 `updated_at` 排序字段。**删除**（delete）不可逆：在单个事务内移除会话行及全部从属行（消息、fingerprint、运行、工具调用、确认请求、事件、状态日志），随后尽力清理 `locks/` 下的 guard 与 lock 文件。两个操作都要求会话未被任何活动连接跟踪，删除还要求取得会话排他锁并在持锁期间完成事务，使并发恢复或启动只能看到删除前或删除后的完整状态。会话锁与恢复流程不感知归档状态——归档会话仍可按 ID 恢复、导出与读取快照。

删除与任务队列的关系：F-08 的 `tasks/tasks.sqlite3` 是独立数据库，`tasks.session_id` 没有指向会话库的外键级联。因此宿主层 `delete_session` 在删除前检查该会话的非终态任务（queued／running／paused／blocked／waiting_unknown），存在即以 `session_busy` 失败关闭——否则 queued 行会永远对不存在的会话重派失败、`waiting_unknown` 行永远无法解决。操作员须先 `soyo task cancel` 终结任务再删除会话。对已经产生的孤儿行（例如早期版本删除过带任务的会话），`soyo task list` 以 `[orphaned: session deleted]` 标注会话行已不存在的任务，`soyo task recover` 在恢复未知派发的同时把这些孤儿任务显式终结为 `cancelled`（failure 记 `task_session_deleted`），终态行不再改动。

删除与 OutputStore 的关系：会话的工具捕获字节与媒体快照以对象头中的 `session_id` 为所有权标记，加载与发布均按会话校验——属某会话的对象对其他会话从来不可用。因此删除事务提交后，宿主层按所有权定向清理：删除对象头属于该会话的全部已发布／已封存捕获、媒体快照、发布标记与未封存 reservation（`OutputStore::remove_session_objects`）。仍被活动读者 lease 的对象与无法安全判读的条目跳过保留（删除已提交，不为清理失败而失败）；内容寻址下不存在跨会话共享的所有权，其他会话的对象不受影响。清理幂等，重复删除收敛为零。

每次执行模型请求的项目上下文来源元数据在请求前记入同一会话的状态日志：请求 ID、指纹和各来源的路径、作用域、类型及 SHA-256。记录不包含指令或 Skill 正文；持久化失败时停止该模型请求。旧会话可能没有此类记录。

机器事件与相应持久状态同事务提交后输出；可见文本 delta 不单独写库。事件序号按会话预留，重启后未使用的序号留空，不会复用。每次运行的执行／审核请求计数、工具次数、持续时间及可用 token 用量和显式费率估算也记录在状态日志；会话详情可查询。

## Goal 存储

N4 Goal 使用独立 `data_dir/goals/goals.sqlite3`，不改变 Session 数据库 schema。Goal 数据库使用独立 application ID、`user_version=1`、WAL、`synchronous=FULL`、0700 目录和 0600 文件，拒绝数据库符号链接。Goal／Step／evidence／budget／usage 作为版本化 JSON 记录保存，索引列只用于状态、Session、profile 与 revision 查询。

`goals`、`leases`、`workspace_leases` 和 `dispatches` 分别保存目标 revision、Goal worker 租约、同工作区排他租约及 Step 启动 intent。状态改变、Step intent、Run 关联、usage 与 evidence 发布在事务中完成；revision 保存采用 CAS。证据必须匹配验收类型、路径和摘要，文件证据在最终完成前重验，失效时移除旧记录。`token_usage_unknown` 使用 serde 默认值兼容早期记录；成功模型调用缺少完整 token usage 时停止新 Step dispatch。worker 只恢复已过期租约下的 `intent/running` dispatch，终态未知时标记 `unknown_side_effect`，不会重放。数据目录身份、链接拒绝、凭据拒绝、并发冲突、预算与恢复矩阵见[N4验收](n4-validation.md)。

## 远程 worker 同步存储

F-13 远程 worker（D-117）在 `data_dir/remote/` 下维护内容寻址缓存：`blobs/<sha 前两位>/<sha>` 保存 0600 的工作区与产物 blob（写入、分块提交与整读均校验 SHA-256），`manifests/<task_id>.json` 保存派发时的 `(path, sha256, size, executable)` 快照并作为显式 apply 的三方基准。目录为 0700、拒绝符号链接；任务绑定与 worker 上报结果仍保存在 F-08 的 `tasks/tasks.sqlite3`（`TaskRecord.remote_worker` / `remote_result`），不新增表。首版没有自动回收，清理边界见[远程 worker](remote-worker.md)。

## 只读导出快照

DEV-043 提供 `SqliteStore::read_snapshot`。稳定校验数据库与WAL后在内存image的单只读事务中取得所有集合，读取源文件时使用文件身份与限额校验，查询期间观察取消和期限。实际 MAX(change_log.seq) 与 MAX(events.seq) 作为持久水位，预留事件空洞保持原状。旧 schema 返回显式迁移提示，源文件及 SQLite 附加文件保持只读。

默认源总量128 MiB、规范化记录32 MiB、100,000行和5秒协作期限，调用者可通过 `SnapshotLimits` 选择更小或受支持的更大范围。导出先进行类型和关联校验，再按范围投影、脱敏和截断。格式与文件发布见[会话导出](session-export.md)。

## 上下文与输出存储

N3 已接入 OutputStore、CompactionRecord 和 ContextView。原始历史、模型请求投影、输出引用与摘要检查点分别保存来源和水位，存储结构沿用版本化迁移与备份规则；OutputStore另以私有内容对象保存工具输出、用户媒体快照和 DEV-081 浏览器 `File`／截图 artifact。`File` 对象可以发布、读取和按 lease／pin 回收，但不会作为模型媒体注入；历史工具结果的宿主 `media_refs` 是 GC pin 来源，页面或工具正文中的伪造引用无效。具体格式、权限、引用及回收边界见[上下文设计](context-management.md)，固定源码验收和后续增量分别见[N3验收](n3-validation.md)与[开发进度](progress.md)。
