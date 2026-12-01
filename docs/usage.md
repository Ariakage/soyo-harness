# Soyo 使用指南

0.2.0已发布默认TUI、增强日志和会话导出，当前N2开发线增加原生隔离、MCP和凭据引用，并已完成四平台整体验收。本指南说明当前开发线行为，版本与实际验收见[开发进度](progress.md)和[N2验收记录](n2-validation.md)。运行模型任务需要兼容所选协议的模型服务和用户配置的凭据。[验收索引](acceptance.md)区分受控替身与真实服务验证。

## 构建与配置

在仓库根目录构建；项目固定 Rust 1.99.1，`rustup` 可按仓库的工具链文件安装所需工具链：

```sh
cargo build --workspace --release --locked
./target/release/soyo --help
```

复制[示例配置](../examples/config.example.toml)后修改模型、API 根地址与实际上下文窗口。示例指向本机占位服务，不会启动服务：

```sh
config_path="$(mktemp -d)/soyo.toml"
cp examples/config.example.toml "$config_path"
./target/release/soyo --config "$config_path" config check
```

`config check` 检查配置及环境引用，**不会连接模型服务**。也可用 `soyo --config PATH config init` 新建空模板，再自行填写 profile；该命令拒绝覆盖已有文件。不指定 `--config` 时使用 `$XDG_CONFIG_HOME/soyo/config.toml`，或 `~/.config/soyo/config.toml`；`SOYO_CONFIG` 也可选择配置文件。优先级为 CLI 参数、相应环境变量、配置文件、默认值。

支持 `openai-chat-completions`、`openai-responses`、`anthropic-messages`。`base_url` 是 API 根地址，程序分别追加 `/chat/completions`、`/responses`、`/messages`；应核对服务商实际接口，兼容协议不代表支持全部参数。使用 Anthropic 官方服务时，可通过 `--anthropic-prompt-cache` 或 `[profiles.NAME].prompt_cache = true` 显式开启 Prompt Caching，或直接在 `[profiles.NAME]` 设置 `anthropic_official_provider = true`（兼容 `anthropic_offical_provider` 别名，要求 `api_version = "2026-10-21"`）一次性启用 Prompt Caching、`thinking: {"type": "adaptive", "display": "summarized"}` 以及 `max_tokens` 纯文本自动续写（默认全部关闭以兼容 DeepSeek Anthropic 接口）。远程明文 HTTP 默认禁用。本机样例无需鉴权；远程服务可参考样例中注释的 profile，凭据只通过 `api_key_env` 指定**环境变量名**，值由使用者在启动前安全提供，不写入配置、提交或日志。配置校验会检查所有 profile 引用的环境变量，即使该 profile 未选中。具体鉴权和可选参数见[配置](configuration.md)。

输出token目标省略时继承profile.limit.output声明值，再采用适配器返回的可识别上游output limit，最后回退65536；单个目标上限为1000000。可用profile.max_output_tokens显式覆盖，审核／摘要还可设置用途覆盖。实际请求按剩余上下文动态收缩，既有显式1024／4096等配置继续生效。已保存会话的profile指纹变化时，使用 `--accept-config-change`或TUI的 `/resume-accept`显式接受后恢复。声明元数据及完整优先级见[输出目标配置](configuration.md#模型输出-token-目标)。

## 默认 TUI 与兼容入口

当前开发线中，stdin 和 stdout 均连接终端时，直接运行 `soyo` 进入 TUI。全局配置、工作区、profile、工作模式和权限参数继续适用。

```sh
./target/release/soyo --config "$config_path"
./target/release/soyo --config "$config_path" --cwd /path/to/project --mode code
```

Enter 发送消息，Alt+Enter 或 Ctrl+J 换行，Ctrl+P 打开命令面板。Ctrl+C 取消运行或界面操作，空闲时清空草稿。输入为空时 Ctrl+D 退出，活跃操作先取消并等待收尾。PgUp／PgDn 滚动对话或详情，End 跟随最新对话，Esc 关闭详情。待批准时，y 批准，n 或 Esc 拒绝。需要澄清时在输入框回复。

在单行输入的开头键入 `/`，光标位于末尾时显示命令建议与灰色补全后缀。↑／↓选择，Tab或→填入草稿，Enter执行。Esc先隐藏建议并保留草稿。支持工作模式、权限和导出格式等固定参数，profile名、会话／任务ID与目标路径由用户补齐。`//`可输入字面量斜杠，多行文本继续使用常规编辑。

补全候选显示时，Enter直接执行当前无参数命令或完整的 `/sandbox on|off` 等命令；以空格结尾、仍需用户填写参数的候选只填入编辑器，不会立即执行。

输入框为空时，Tab按WORK→CODE→PLAN→BUILD→WORK循环模式。运行中会显示待生效选择，并在core调用边界应用。已有草稿时继续用于编辑或补全，Ctrl+P命令面板打开时按面板交互处理。

`/new` 新建会话，`/sessions [PAGE]` 浏览，`/resume ID` 恢复后等待输入。`/profiles` 与 `/profile NAME` 选择已配置模型。`/tools`、`/jobs` 查看一致性快照，`/ps` 查看当前Run已接收的后台任务，`/cancel-job ID` 取消当前运行的后台任务。`/export json|markdown PATH` 导出对话，`/export full json|markdown PATH` 显式包含工具、事件及供应商思考状态；`/export-full` 保留为兼容别名。详情、布局和显示上限见[TUI 设计](tui.md)。

运行设置可在空闲界面调整：`/cd PATH` 将当前会话迁移到现有目录并持久保存工作区；相对路径按当前工作区解析。`/model PROFILE` 选择模型配置并建立新的空会话；`/effort low|medium|high|xhigh|max|default` 与 `/thinking` 等价，修改当前进程的思考强度。`/autocompact 950k|1m|TOKENS|auto|off` 设置精确输入触发水位或恢复百分比／关闭自动压缩。`/sandbox on|off|status` 中`status`可随时只读查看，`on/off`仅空闲可切换；这些变更只影响后续运行，权限规则、显式deny和PLAN只读边界继续生效。

`/sessions`打开已保存会话弹窗，展示会话标题、ID、模式、profile和最后状态，Enter恢复选中会话。`/skills`打开用户级与工作区发现的Skill选择器，`/mcps`打开MCP服务选择器，`/plugins`打开已安装插件选择器。选择器支持↑↓、PgUp／PgDn和Enter，Esc返回保留的草稿。MCP服务的Enter操作切换后续运行的启用状态；Skill与Plugin条目Enter打开只读详情。Skill正文激活仍经过运行时Skill工具与权限，Plugin启用／停用仍通过显式 `soyo plugin enable|disable` 能力授权。

`/goals`打开持久Goal选择器，Enter查看目标、验收项、步骤、Run关联、预算和证据。`/goal create OBJECTIVE`创建专属Session与Goal，`/goal plan ID`生成结构化计划，`/goal confirm ID`确认后进入ready。`/goal continue ID`执行一个依赖就绪步骤，`/goal start ID`执行显式有限的自动续跑；执行要求auto或bypass权限，Manual Approval使用CLI入口。`/goal pause|resume|cancel ID`控制调度，恢复会保留计划确认或验收等待原因。`/goal verify ID CRITERION SUMMARY`记录并独立核验人工证据；文件条件使用`/goal verify ID CRITERION`，不接受人工摘要，由主机重新核验。`/goal replan ID`对已知失败执行一次有界修正。完整入口和语义见[Goal 编排](goal.md)。

Agent运行中继续输入普通消息会把内容作为引导补充，在下一个模型边界保存并加入上下文；当前流式响应和已展开工具调用不会被替换。引导队列上限为16条、累计256KiB。`/tools`按工具调用卡片渲染名称、状态、run／call关联、参数和结构化输出，不直接展示整段JSON。`exec`卡片显示实际命令、工作目录、超时、观测耗时与退出码；审批与澄清使用居中弹窗，不占用普通详情侧栏。

从终端粘贴或拖入现有本地图片、音频、视频或其他文件时，输入区分别显示高亮的 `[Image N]`、`[Audio N]`、`[Video N]` 或 `[File N]`，不会暴露绝对路径。图片／音频／视频仅在其profile显式开启对应 `multimodal` 能力时作为原生内容发送；普通File仍携带真实路径。`file://`地址、带空格路径和常见转义形式可识别。附件token作为整体移动和删除。`Ctrl+V`可直接读取系统剪贴板图片，保存到`~/.soyo/paste_image/`后插入Image token；没有图片时回退到文本粘贴。

`/markdown source|render`切换Assistant正文的源码／排版视图，`/footnote NUMBER`跳到最近消息的对应脚注，`/footnote back`返回上一引用。debug构建的 `soyo tui-preview [SCENE] [--source]`可打开独立的交互式预览，具体语法、公式／图表回退和场景见[Markdown说明](markdown-rendering.md)。

窗口标题为 `Soyo | 首条任务的简短标题`。所有尺寸采用黑底外框与灰色蓝条输入区，Ready行右侧显示权限，底栏显示模式、模型、可选thinking effort和输入占比。达到120列×24行时显示会话、上下文分项估算和扩展状态侧栏。环形指示依据最近一次执行请求的输入用量，缺失显示 `—`，分项估算明确标记为Estimated。可在profile中设置 `thinking_effort = "max"` 等级别，三协议均按相应字段发送，支持范围由所选模型决定。[Thinking effort配置](configuration.md#thinking-effort)

`soyo chat` 保留文本交互，`run`、`resume`、`session`、`config` 和 `logs` 继续通过显式子命令使用。无子命令的管道／非终端调用、JSON／JSONL 输出冲突返回用法错误2，stdout为空，并在打开配置、会话或终端之前提示选择具体子命令。脚本输入使用 `soyo run --stdin`。

Thinking与长工具卡片支持点击标题或Ctrl+O展开，鼠标滚轮控制指针所在的对话／详情区域。拖选文本松开鼠标即复制完整选区，右上角短暂显示`✓ Copied`；无需使用iTerm2右键菜单或依赖Cmd+C。全屏Tasks展示模型通过 `todo_write` 维护的会话进度，恢复后沿用最近成功列表。可读推理的服务范围与显示限制见[TUI说明](tui.md#thinking任务清单与折叠)。

## 单次任务与文本会话

以下示例假定在仓库根目录执行，`config_path` 指向已修改且可连接的配置；如要使用其他工作区，在子命令前加全局参数 `--cwd PATH`。模型可能根据任务请求工具，执行前按当前权限策略判断：

```sh
./target/release/soyo --config "$config_path" --mode plan run 'Inspect this workspace and propose a plan'
./target/release/soyo --config "$config_path" --output json run 'Summarize this workspace'
./target/release/soyo --config "$config_path" --output jsonl run 'Summarize this workspace'
./target/release/soyo --config "$config_path" chat
./target/release/soyo --config "$config_path" session list --page 1
./target/release/soyo --config "$config_path" session show SESSION_ID
./target/release/soyo --config "$config_path" resume SESSION_ID
./target/release/soyo --config "$config_path" run --session SESSION_ID 'Continue the task'
./target/release/soyo --config "$config_path" goal create 'Deliver a verified result' --accept 'Tests pass'
./target/release/soyo --config "$config_path" goal plan GOAL_ID
./target/release/soyo --config "$config_path" goal confirm GOAL_ID
./target/release/soyo --config "$config_path" --mode build goal continue GOAL_ID
./target/release/soyo --config "$config_path" goal verify GOAL_ID criterion-1 --summary 'Reviewed the test report'
./target/release/soyo --config "$config_path" goal report GOAL_ID --format markdown --file ./goal.md
./target/release/soyo --config "$config_path" goal worker
```

将 `SESSION_ID` 替换为列表中的实际 ID。也可用 `run --prompt-file PATH` 或 `run --stdin` 提供任务，三种输入方式互斥；`run --interactive` 使用控制终端确认和澄清，即使任务从 stdin 读取。`--output json` 输出最终结果，`jsonl` 输出有序运行事件；会话查询支持文本和 JSON。控制终端提示不会混入机器输出。配置已知凭据时，文本输出可能等待整条模型消息以完成脱敏。启用 MCP 后使用动态凭据集合，模型正文与可读 Thinking 在本次请求完成后按最新凭据快照脱敏展示。

`chat` 中使用 `/mode` 切换 PLAN、BUILD、CODE、WORK；模型只能建议切换。工作模式在当前调用完成后、下一次调用前生效；进入 PLAN 前先清理后台写入和命令。`/permissions` 在空闲时修改权限；`/status`、`/help` 和 `/exit` 分别查看状态、帮助和退出。完整交互命令与 Ctrl-C 行为见 [CLI 开发预览](cli-preview.md)。

## 权限与后台任务

文本 CLI 的流式与完整回答统一替换终端控制字符和双向文本控制符，保留换行、Tab 和正常 Unicode。JSON／JSONL 与已保存历史保留原始文本，由 JSON 编码转义控制字符。

默认工作模式为 WORK，默认权限为 `auto`。PLAN 保持只读，禁止文件写入和通用命令。`auto` 先执行规则判断，必要时进行独立模型审核，不能安全判断时请求人工确认；`manual` 对每次工具调用要求人工批准，包括读取、搜索和后台状态查询。`bypass` 跳过人工确认及路径限制，但 PLAN 和显式 deny 仍然生效。当前 N2 开发线默认使用原生 `sandbox.backend = "auto"`，权限决定许可，执行环境落实独立的文件／网络约束。`bypass` 继续受实际原生执行边界约束。0.2.0 的无 OS 沙箱限制保留在[历史发行说明](releases/release-notes-0.2.0.md)。

非交互任务无法取得必要确认时返回 `needs_confirmation`（退出码 3）；需要用户澄清时返回 `needs_input`（退出码 4）。对确切命令可使用一次运行内的[预授权示例](../examples/approval.example.json)：

```sh
./target/release/soyo --config "$config_path" --permissions manual run --approval-file examples/approval.example.json 'Run /bin/echo with the argument hello'
```

该文件仅匹配工作区内默认 cwd 的 `[/bin/echo, hello]`，不会自行运行命令；只有模型提出匹配的调用才会使用，且不覆盖 PLAN、deny 或路径规则。预授权不会在恢复会话后继承。使用者应在授权前检查完整 argv 和 cwd；详细规则见[执行与恢复契约](execution.md)。文件写入要求父目录已存在；需要创建目录时须通过适用权限允许的命令完成。

模型可显式启动运行内后台工具；交互期间 `/jobs`、`/job ID`、`/cancel-job ID` 可查询和取消。运行结束会清理未完成任务。Soyo 被强制终止后，失去管理的进程可能仍在运行；恢复时不重放工具，结果未知不等于已停止。

## 持久任务与持久子 Agent

跨运行持久能力默认关闭。启用 `[tasks] enabled = true` 后，`soyo task submit|list|status|pause|resume|cancel|resolve|continue|recover` 驱动普通后台任务；启用 `[subagents] enabled = true` 后，模型可用 `subagent_spawn persistent = true` 把子 Agent 落库为持久作业。两者共用 `<data_dir>/tasks/tasks.sqlite3`，但各自只管理自己的行。删除会话要求先终结其非终态任务（`session_busy`）；`task list` 会以 `[orphaned: session deleted]` 标注会话已不存在的孤儿任务，`task recover` 在恢复未知派发时一并将它们终结为 `cancelled`。

持久子 Agent 的常用命令：

```sh
soyo --config /path/to/config.toml subagent list
soyo --config /path/to/config.toml subagent status SUBAGENT_ID
soyo --config /path/to/config.toml subagent diff SUBAGENT_ID --no-patch
soyo --config /path/to/config.toml subagent continue SUBAGENT_ID
soyo --config /path/to/config.toml subagent merge SUBAGENT_ID
soyo --config /path/to/config.toml subagent pause SUBAGENT_ID
soyo --config /path/to/config.toml subagent resume SUBAGENT_ID
soyo --config /path/to/config.toml subagent cancel SUBAGENT_ID --discard
soyo --config /path/to/config.toml subagent reset SUBAGENT_ID
soyo --config /path/to/config.toml subagent resolve SUBAGENT_ID --retry
soyo --config /path/to/config.toml subagent recover
```

`continue` 在持租约的 worker 中执行一次尝试（lease 心跳、pause/cancel 轮询）并把 summary、变更文件清单与冲突清单写回作业；同一作业的再次 `continue` 只有在显式 `resolve --retry` 重新排队后才可行。`merge` 始终以当前父工作区做三方 SHA-256 检测：父工作区在 fork 后改动过目标文件时整次合并零写入失败并列出冲突，默认成功后删除隔离工作区（`--keep-workspace` 保留）；指向 `<ws>/.soyo/local`／`<ws>/.saya/local` 的写入在任何模式下都被拒绝。`cancel --discard` 取消并清理；`resolve` 处理 `waiting_unknown` 与带未知血统的 paused 作业，省略 `--retry` 时挂起等待外部输入——崩溃恢复绝不自动重放。`--retry` 还要求隔离副本不含未确认写入：副本内容须与 fork 基线或父工作区当前状态逐文件一致，否则重试被拒绝，操作者先 `diff` 检查，然后显式选择 `merge`（按审阅收养这些写入，`waiting_unknown`／`blocked` 作业也可 merge）或 `reset`（把副本整体重置为父工作区当前确认状态并重写基线，等同于重新 fork）；`reset` 在 `waiting_unknown`／`blocked` 以及中断结果已落库的 paused 状态可用。`pause` 暂停运行中的作业，但被中断尝试的结果从未记录时该作业不能 `resume` 重排——只能经同一道 `resolve` 门显式重排或 `cancel` 终结。`soyo task` 的 `pause`/`resume`/`cancel` 对持久子 Agent 行明确拒绝。完整边界见[受控子 Agent](subagents.md#持久子-agentd-110)。

## 原生隔离与 MCP

默认 Auto 在 macOS 选择 Seatbelt，在 Linux 选择 Bubblewrap 与 Seccomp。Linux 代理网络使用 socat 与宿主 NetworkBroker。缺少依赖或必需能力时，Run 返回明确启动错误。`config check` 验证配置，实际隔离能力在 Run 开始时探测。

工作区默认进入原生视图，默认不暴露用户主目录工具链、CA 证书或 `/proc`；若需在受控隔离内运行 `cargo`、`python`、`node` 或 Homebrew 工具，可在 `[sandbox]` 中显式启用 `ca_certs = true` 与 `toolchain_presets = ["auto"]`（或按需枚举具体预设），或通过 `sandbox.read_roots` 手动指定只读目录，原生文件工具的逻辑权限仍由工作区与 `permissions.additional_roots` 控制。默认网络为 `deny`，代理 origin、资源限额、预设枚举和显式 Host 兼容模式见[配置](configuration.md#n2-原生隔离配置)。已有凭据存储或活动 `credential_ref` 会使 Host 启动失败。

MCP 的 stdio 启动、HTTP 服务、宿主只读分类和凭据管理见[MCP 使用说明](mcp.md)。配置文件中的服务默认仅是待连接项，运行实际连接并完成目录发现后，TUI 侧栏才显示 Connected 和真实工具数。结束时清理服务，JSONL 可看到 `mcp.status` 生命周期事件。

```sh
soyo --config /path/to/config.toml mcp credentials list
soyo --config /path/to/config.toml mcp login remote --scope files:read --open-browser
soyo --config /path/to/config.toml mcp credentials revoke RETURNED_REFERENCE
soyo --config /path/to/config.toml module list
soyo --config /path/to/config.toml module browser enable
soyo --config /path/to/config.toml module vm enable
```

通过 `soyo module <browser|vm> enable|disable|status` 与 `soyo module list` 管理浏览器和专用 VM 运行时能力开关；开关状态保存在 `data_dir/modules/modules.sqlite3` 中且不会改写 `config.toml`，未显式覆盖时沿用 `config.toml` 的对应 `enabled` 默认值，并参与 `soyo config check` 与 Goal 指纹校验。

登录在宿主交互终端中完成，运行期缺失授权时返回 `needs_auth`。凭据引用绑定服务器、精确 endpoint、批准 scope 以及 OAuth 的 issuer／canonical resource，令牌刷新与撤销由宿主处理。工具已执行但无法确认完成时保留 `unknown`，恢复与重连继续遵守执行记录，原始工具调用保持单次派发。

## 远程接入（SSH 隧道）

`soyo helper` 默认只监听当前配置指纹对应的 Unix socket。远程场景可显式让 helper 监听回环 TCP 端口，再经 SSH 本地转发接入（多用户主机上建议改用下文的 OpenSSH streamlocal 转发）；NDJSON 帧格式、协议版本握手与全部已发布方法保持不变，SSH 隧道只替换承载的字节流。该路径不引入 TLS 或令牌认证，访问控制完全由 SSH 承担；需要 helper 自己认证远程客户端时使用下一节的 HTTP(S) + bearer token 传输（见[决策记录](decisions.md) D-113）。

在运行 helper 的机器上（示例端口 7100）：

```sh
soyo --config /path/to/config.toml helper --listen tcp:127.0.0.1:7100
```

`--listen` 接受 `unix[:<path>]`（默认，配置指纹 socket）或 `tcp:<host>:<port>`（也可省略 `tcp:` 直接写 `host:port`，即 D-113 的 `--listen 127.0.0.1:7100` 形式）；TCP 只接受回环地址（`127.0.0.1`、`::1`、`localhost`），`0.0.0.0` 等可路由地址会被拒绝。也可在配置中设置 `[helper] listen`（见[配置](configuration.md)），或用环境变量 `SOYO_HELPER_LISTEN` 临时覆盖；优先级为 `--listen` > 环境变量 > 配置 > 默认 Unix socket。

在客户端机器上建立转发并连接（转发目标始终是本机回环）：

```sh
ssh -N -L 7100:127.0.0.1:7100 user@helper-host
SOYO_HELPER_LISTEN=tcp:127.0.0.1:7100 soyo --config /path/to/config.toml run '...'
```

客户端解析到 `tcp:` 端点时只拨号，绝不在本机拉起 helper；`unix:` 端点保持原有的私目录与对端 uid 校验，TCP 传输不具备这两项，访问控制由回环绑定与 SSH 自身认证承担。

多用户主机上不建议使用回环 TCP 监听（风险见下文限制清单）。更稳妥的远程路径是 OpenSSH streamlocal 转发：helper 保持默认的 Unix socket 监听，SSH 转发直接指向 socket 文件，连接在 helper 一侧仍以 Unix socket 到达，保留 0600 socket 权限与对端 uid 校验（以运行 helper 的同一账号 SSH 登录即可通过校验）：

```sh
ssh -N -L 7100:/path/to/helper.sock user@helper-host
SOYO_HELPER_LISTEN=tcp:127.0.0.1:7100 soyo --config /path/to/config.toml run '...'
```

其中 `/path/to/helper.sock` 为 helper 的默认 socket 路径 `<state_dir>/helper/<配置指纹>.sock`（见[配置](configuration.md)）。

限制与安全说明：

- TCP 监听仅限回环地址；隧道远端流量经 `ssh -L` 到达 helper 时呈现为回环连接。不要通过端口转发或防火墙把该端口暴露到非回环地址。
- 当前 TCP 传输没有认证层：能连接到该回环端口的进程，其权限等同本机用户。需要认证时改用 HTTP(S) + bearer token 传输（见下节）。
- 回环绑定不区分本地用户：多用户主机上同机其他本地用户同样能连接并驱动 helper；端口被他人抢先监听时，只拨号的客户端无法识别冒充者，会把提示、审批答复与附件发给占用端口的进程。多用户主机请改用上文 streamlocal 转发，或带认证的 HTTP(S) + bearer token 传输。
- helper 仍按配置指纹独占（flock）：同一配置的 Unix 与 TCP 实例不能同时运行；`soyo kill` 在客户端解析到同一端点时照常生效。

## 远程接入（HTTP(S) + bearer token）

D-113 的第二条增量：helper 额外暴露一个 opt-in 的 HTTP(S) 监听，同一条 NDJSON wire 契约（`PROTOCOL_VERSION`、已发布方法、事件流、取消帧）原样承载在一条长连接 `POST /rpc` 里。请求体是客户端帧流、响应体是服务端帧流，两端均为 `Transfer-Encoding: chunked`，因此流式事件、请求多路复用与「断线≠取消」语义不变——关闭连接不会取消 Run。重连后，客户端用 `read_session_snapshot` 重放已持久化的 schema-v1 事件前缀，再经内部方法 `subscribe_run { run_id }`（未冻结）跟随仍在跑的 Run 的实时事件尾部；Run 已结束则只能读取持久化终态。本地 Unix socket / TCP 端点继续可用。

### 服务端（helper 主机）

```toml
[remote]
enabled = true
bind = "0.0.0.0:8443"       # 或 127.0.0.1:8443
token_ttl_days = 30          # 1..=365
[remote.tls]
cert_path = "/etc/soyo/server.crt"
key_path  = "/etc/soyo/server.key"
```

- 默认 `enabled = false`；没有 `[remote]` 时行为与以前完全一致（零漂移）。
- 非回环 `bind` 必须配置 `[remote.tls]`（证书与私钥 PEM），否则配置加载即 `invalid_config`；回环地址允许纯 HTTP，仅用于本机测试，helper 启动时在标准错误打印实际监听地址与 scheme。
- 启用后 helper 同时服务本地端点与远程监听；远程绑定失败会让 helper 启动失败，不会静默降级为仅本地。
- 自签证书可用：客户端通过 `[remote.client] ca_path` 或 `SOYO_REMOTE_CA` 显式信任该根证书。

### 签发与撤销 token（helper 主机）

```sh
soyo --config /path/to/config.toml credentials token issue --ttl-days 30
```

输出一次 `token`（`soyo_rt_…`）、`reference`、`grant_id`、`expires_at` 与 `endpoint`。token 是 256-bit 随机值，凭据层只保存其 SHA-256 摘要（作为 `Secret` 记录的 material）和一条 `run_kinds = ["remote"]`、带同一过期时间的 grant；明文不落盘、不写日志。`--endpoint` 默认取 `[remote] bind`（配置了 TLS 用 `https`，否则 `http`）。撤销走既有路径：

```sh
soyo --config /path/to/config.toml credentials revoke <reference>
```

撤销写入 tombstone、删除摘要 material 并删除同名 grant，旧 token 立即失效（之后表现为未知 token，返回 401）。过期由 grant 的 `expires_at` 判定，同样 fail closed。每次远程认证成功或失败都会向 `<credentials>/audit.log` 追加一行脱敏 `credential.event`（`remote_auth_ok`／`remote_auth_denied`，含 peer 与原因码，绝不含 token）。

### 客户端

```toml
[remote.client]
endpoint = "https://helper.example:8443"
token_env = "MY_REMOTE_TOKEN"
ca_path = "/etc/soyo/server.crt"   # 自签或私有 CA 时
```

或者不写配置，直接用环境变量：

```sh
SOYO_HELPER_LISTEN=https://helper.example:8443 \
SOYO_REMOTE_TOKEN=soyo_rt_... \
SOYO_REMOTE_CA=/etc/soyo/server.crt \
soyo --config /path/to/config.toml run '...'
```

解析顺序：`SOYO_HELPER_LISTEN` > `[remote.client] endpoint` > `[helper] listen` > 默认 Unix socket；token 取 `SOYO_REMOTE_TOKEN`，否则取 `token_env` 命名的环境变量；CA 取 `SOYO_REMOTE_CA`，否则 `[remote.client] ca_path`，都未设置时使用平台根证书。客户端未配置 token 是 `invalid_config`；服务端拒绝（未知／撤销／过期）是 `helper_unauthorized`；连接或 TLS 失败是 `helper_unavailable`；响应不是 chunked 隧道时是 `helper_protocol`。远程端点只拨号，绝不 spawn helper，`restart` 也会拒绝（远程 daemon 只能在其主机上重启）。

### 边界

- 非回环端点强制 TLS；`http://` 只接受回环地址。
- token 只授予「可以连上这个 helper」这一件事；连上后的权限仍由该 helper 的权限模式、sandbox 与预授权决定，远程 token 不是提权通道。
- token 明文只在签发时显示一次；helper 收到的 token 会注册进脱敏集合，不进入日志或事件。
- 传输依赖 HTTP/1.1 chunked；中间代理若终结或重写 chunked 会破坏隧道，客户端会以 `helper_protocol` 明确失败。

## 远程 worker（内容寻址同步）

D-113 的第三条增量：`soyo remote-worker` 在另一台机器执行已派发的任务。worker 经上一节的 HTTPS + bearer token 传输**出站**连接属主 helper，远端不需要开放入站端口；工作区输入以 `(path, sha256, size)` 清单加 blob 同步，产物只在属主侧显式 `apply` 后才会写入本地工作区。完整协议、租约语义与信任模型见[远程 worker](remote-worker.md)（D-117）。

属主侧：

```sh
# 签发一次远程 token（明文只显示一次，交予 worker 机器）
soyo --config /path/to/config.toml credentials token issue --ttl-days 30
# 提交任务并绑定到一个稳定 worker id
soyo --config /path/to/config.toml task submit '为仓库补齐 CHANGELOG'
soyo --config /path/to/config.toml remote workers
soyo --config /path/to/config.toml remote assign TASK_ID build-01
# 查看暂存结果并显式合入
soyo --config /path/to/config.toml remote show TASK_ID
soyo --config /path/to/config.toml remote apply TASK_ID [--path src/lib.rs]
```

远端机器（需要自己的模型配置、凭据与原生 sandbox；可与属主使用不同 profile）：

```sh
export SOYO_REMOTE_TOKEN=soyo_rt_...
export SOYO_REMOTE_CA=/etc/soyo/server.crt   # 自签或私有 CA 时
soyo --config /path/to/worker.toml --data-dir /var/lib/soyo-worker \
  remote-worker --endpoint https://helper.example:8443 \
  --workspace ~/soyo-worker --worker-id build-01
```

语义与边界：

- `remote assign` 只接受 `queued` 任务，且拒绝 `Manual Approval`（远端没有交互式审批人）与 `bypass`（远端不受属主实时审计，不执行无审核权限）；要远程执行的任务以 `auto` 权限提交。worker 以自己的模式与权限执行任务，token 只证明可以连接，不改变权限或 sandbox。
- 同步的是任务工作区内的普通文件（`.git`／符号链接／gitignore 排除项除外）；属主凭据不下发，但工作区里的机密文件会随任务到达 worker 机器，请先用 `.gitignore` 排除。
- worker 每 10 秒心跳续租。未确认启动的派发在租约过期后回到 `queued`（无副作用，可安全重派）；已确认启动的尝试过期后进入 `waiting_unknown`，只由 `soyo task resolve TASK_ID --retry` 显式重排，绝不自动重放。
- 同步上限：10000 文件／64 MiB 总量／单文件 16 MiB、改动 256 文件；遵循 `.gitignore`，不传输 `.git`、符号链接与特殊文件。超限明确失败。
- 结果只入库：`remote apply` 做三方检查，本地文件在派发后被改动即整体拒绝（退出码 2）并列出冲突；重复 apply 幂等。
- blob 与派发快照存放在属主 `<data_dir>/remote/`，首版没有自动回收；worker 注册表在 helper 进程内，daemon 重启后 worker 重连即恢复。

## 项目上下文、持久化与用量

Soyo 发现用户级及工作区的约定项目指令与 Skill 元数据，工作区同名项优先；加载范围及信任边界见[项目上下文](project-context.md)。`--preferences-file PATH`、`--memory-file PATH` 可显式提供本次调用的 UTF-8 偏好和记忆文本，各限 64 KiB；内容会发送给模型，不会自动发现或作为持久记忆维护。文件含当前配置的已知凭据时，在模型请求前拒绝，检测包括完整 JSON、Markdown 围栏和普通正文中的嵌套 JSON 转义与 Unicode 转义。检测视图最多解码256层，累计扫描上限64 MiB，超限沿用失败关闭边界。通过检测的个人文本按原文发送给模型。

会话数据库默认在 `$XDG_DATA_HOME/soyo/sessions.sqlite3`，未设置时在 `~/.local/share/soyo/sessions.sqlite3`；`--data-dir` 可选择数据目录。警告和错误日志默认在 `$XDG_STATE_HOME/soyo/soyo.log` 或 `~/.local/state/soyo/soyo.log`，按 10 MiB 轮转并保留 5 个备份。PLAN 要求数据、状态及缓存目录不落在工作区内；相关 XDG 变量须为绝对路径。[存储说明](storage.md)介绍锁、WAL、迁移备份与故障恢复。

恢复会话沿用历史和工作模式，`run --session` 和 `resume` 均可通过显式 `--mode` 覆盖并保存工作模式；切入 PLAN 前先检查存储目录边界。恢复重新读取项目上下文，采用本次启动的权限；不恢复历史授权或自动重放。模型／协议改变需要新会话，其他配置变化需显式 `--accept-config-change`；工作区迁移可通过 `--cwd` 指定。运行详情中的 `run_metrics` 区分执行及审核用量，服务未报告时为 null。只有显式配置费率且用量完整才估算成本，结果不是账单；`artifacts` 仅列出已确认成功的 Soyo 文件写入。

已知配置凭据会在相关输出、记录和日志中遮蔽；不能安全修改的不透明签名内容会使保存失败。未知秘密不会被保证识别，使用者仍应避免把敏感信息放入任务和项目文件。

## 故障处理

- **配置校验失败**：检查默认 profile、协议、API 根地址、模型、上下文窗口和全部引用的环境变量；不要在求助信息中附上密钥。`config check` 成功不证明网络或鉴权成功。
- **连接或协议失败**：检查服务是否运行、根地址及接口是否支持所选协议；查看脱敏后的 CLI 错误和本地日志。示例服务地址本身只是占位。
- **需要确认或澄清**：交互环境可使用 `run --interactive`；脚本可按需提供精确预授权文件，或处理退出码 3／4。预授权不放宽规则或 PLAN 限制。
- **PLAN 存储路径冲突**：将数据、状态和缓存目录放在工作区之外后重试，包括通过 XDG 变量选择的目录。
- **会话正在使用、配置改变或恢复失败**：先确认是否有另一 Soyo 进程持有会话锁；核对 profile 和工作区。不要删除数据库或 WAL 来强行解锁；涉及损坏时先保留原文件及备份，再调查错误。
- **日志不可写**：检查状态目录权限与剩余空间；日志路径不应指向不安全的符号链接。
- **环境与依赖自检（`soyo doctor`）**：运行 `soyo doctor` 可离线非破坏地检查当前操作系统／架构、`execution::probe_host_environment` 原生沙箱（Seatbelt／Bubblewrap／socat）、配置文件与模型 profile、`SOYO_RUNTIME_DIR` 运行目录覆盖（相对路径或位于受保护目录内时提示会回退到平台临时目录）、`.soyo`/`.saya` 与 XDG 私有目录权限（拒绝符号链接与过宽权限）、`git`、`js_repl`、启用状态 LSP（含 `rust-analyzer`）及明确平台支持矩阵（含各目标平台定制遮蔽 `headless_shell` 分发覆盖：仅 `linux-arm64` 已分发，`linux-x86_64` 待构建，macOS 双架构因引擎为 Linux ELF 显式不覆盖）；支持 `--output text|json|jsonl` 与 `--strict`（将告警或未支持项记为退出码 1），输出经过 `SecretRegistry` 脱敏：

```sh
./target/release/soyo --config "$config_path" doctor
./target/release/soyo --config "$config_path" --output json doctor --strict
```

插件安装与更新除本地目录外，现支持 `.tar`/`.tar.gz`/`.tgz` 归档及强制携带 `--sha256` 或 Ed25519 `--pubkey`＋`--signature` 的 HTTPS URL（仅限公网解析结果与最多 3 次安全重定向）：

```sh
./target/release/soyo plugin validate ./plugin.tar.gz --sha256 <hex-sha256>
./target/release/soyo plugin install --url https://releases.example.com/plugin.tar.gz --sha256 <hex-sha256>
```

原生隔离与 MCP 已完成 N2 固定源码验收；可执行插件、自动／手动上下文压缩、检查点和全局记忆已接入共享入口并完成 N3 固定源码验收。N4 Goal 已完成本机受控验收。Browser 的 DEV-079 至 DEV-082 已按范围实现并取得对应离线／专用 VM 证据，DEV-083 联合验收与 GUI 继续按[能力路线图](capability-roadmap.md)推进；后续增量的验证范围以[开发进度](progress.md)为准。

## 会话导出

当前开发线可离线导出已保存会话，父目录须已存在，目标使用独占创建和0600权限。默认 Markdown、transcript 和省略工具正文，可显式选择完整范围与工具正文。

```sh
soyo session export SESSION_ID --file ./session.md
soyo --output json session export SESSION_ID --format json --scope full --include-tools --file ./session.json
```

相对导出路径以本次配置的工作区cwd为基准。当前调用显式使用PLAN时，目标须同时位于本次工作区和被导出会话保存的工作区外。JSON／JSONL 的确认包含文件路径、字节数、SHA256及快照水位。取消退出130，其他导出错误退出2，错误码及文件发布保证见[导出说明](session-export.md)。

## 本地日志查询

当前开发线支持 trace、debug、info、warn、error 五级诊断，默认阈值为warn。优先级为命令行、SOYO_LOG_LEVEL、默认值。日志与运行JSON／JSONL的stdout分别处理。

```sh
soyo --log-level debug run "Inspect this project"
soyo logs show --session SESSION_ID --level info --limit 50
soyo --output jsonl logs tail --session SESSION_ID
```

show支持text／json／jsonl，tail支持text／jsonl并以Ctrl-C退出。查询支持run、时间范围、offset和limit，具体字段与轮转边界见[日志说明](observability.md)。

## 只读观测与回放

当前开发线提供四条只读观测命令，全部经 `read_snapshot` 不可变快照投影持久化数据，绝不派发模型请求、执行工具或访问网络；除跨会话 `usage` 经活动存储做只读 SELECT 外，均不打开可写存储，会话持锁时仍可使用。

```sh
soyo usage --session SESSION_ID --by run
soyo usage --since 30 --by profile
soyo replay SESSION_ID --run RUN_ID --step 3
soyo diagnose SESSION_ID
soyo session report SESSION_ID --run RUN_ID --file ./run-report.md
```

`usage` 聚合 run_metrics 的 token、费用与 profile 归因，`--by` 选 run／profile／day 分组（day 按 UTC 日界，仅跨会话路径可用），`--since` 限制近 N 天（默认30）。`replay` 按因果序重建时间线——user 文本在其 run 之前、assistant 文本在产生它的模型活动之后、tool 行留在 run 内部，`--step` 输出该步完整输入输出；`--run` 过滤只保留归属于该 run 的文本，无法归因的文本宁可缺失也不混入。`diagnose` 定位第一个 failed／denied／cancelled 步骤并给出最近健康步骤与错误码。`session report` 把指定 run 的元数据、结果、metrics、时间线与诊断发布为 Markdown 或 JSON 文件（独占创建、0600，与 `session export` 同约定）。交互式 run 与任务队列／Goal／远程 worker 驱动的 run 写入同一 events 底座，四者对两者同样可见。四者均支持 text／json／jsonl，取消退出130、其他错误退出2，细节见[日志说明](observability.md)。

固定任务集版本回归评估读取目录下的录制快照 fixture，离线投影并与期望逐项比对；任一用例不匹配时退出码 2，便于 CI 捕获版本回归：

```sh
soyo eval fixtures/observe-eval
soyo --output json eval fixtures/observe-eval > eval-report.json
```

fixture 格式（`name`／可选 `description`／可选 `run`／`expect`／内嵌 `snapshot`）与样例见[日志说明](observability.md#固定任务集回归评估)；样例目录 `fixtures/observe-eval/` 覆盖失败工具、干净完成、权限拒绝与无事件 run 四例。TUI 等价入口为 `/usage`、`/replay`、`/diagnose`、`/session-report` 观测模态，桌面端为 Settings「Observe」页。

### 凭据检测边界

已知凭据按原文及逐字符JSON／Unicode混合转义检测。无法安全清除的残留正文整体扣留。重复键或超范围数字构成的无凭据JSON文本保持原文，含凭据且无法无损处理时失败关闭。无反斜杠纯文本不占用转义解码预算。

### 流式正文完成

文本模式按每次模型请求跟踪已显示的正文前缀。完成事件独立提供回答或补充后缀时，终端显示缺失内容。少数合法交错输出使最终正文顺序与已显示增量不一致时，会换行展示完整已校验回答，可能再次显示部分内容。协议原生thinking及opaque字段不进入该正文输出。
