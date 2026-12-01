# 模型协议接入

**状态：共享 HTTP／SSE、三种协议适配器及 profile 核查接线已通过本地夹具验证；指定模型的三协议小规模联调通过。**

`crates/soyo-core/src/provider/transport.rs` 为适配器提供异步 JSON 请求、完整 JSON 响应和增量 SSE 事件读取。它保留 `base_url` 的自定义路径前缀；接口路径由适配器固定提供。配置需要显式提供鉴权方式、额外请求头的环境变量引用及连接／空闲／总超时。密钥不进入错误信息。

默认验证 HTTPS 证书；HTTP 仅在本机回环地址可用，访问远端 HTTP 需要明确启用。客户端使用系统代理环境配置，不自动跟随重定向，也不自行重试；重试由运行时负责计数。额外请求头不得覆盖鉴权、版本、连接或 HTTP 消息边界字段。流式解析按行处理跨块 UTF-8、CR／LF、注释和多行 data；事件及完整 JSON 有大小限制，EOF 本身不表示模型响应成功。

`crates/soyo-core/tests/transport.rs` 启动临时本地 HTTP 服务并验证路径、鉴权、版本、环境变量引用、SSE 分片、格式错误、限额、状态映射、取消、空闲／总超时及不跟随重定向；系统代理使用单独进程验证。该自动测试不连接真实模型；其他平台的代理及 TLS 行为尚未验证。

## 多模态内容

profile 的显式模态能力决定用户媒体是否进入模型请求。新会话输入在持久化前打开一次本地文件，在同一文件描述符上执行 `上限 + 1` 的有界读取，计算原始字节的 SHA-256，并把二进制快照保存为带 Session 归属的 OutputStore 对象。历史中的 `[Image N]`、`[Audio N]` 或 `[Video N]` 标记随后携带 `soyo-media://` 持久引用；重放和恢复从该引用读取并核验内容，不再依赖原路径，因此源文件之后被修改、移动或删除不会改变已保存输入。缺少能力、文件不可读、格式不支持、超限、对象缺失、跨会话引用或摘要不一致均返回明确错误，不丢弃附件后继续调用。

快照沿用 OutputStore 的私有权限、对象租约、总库／对象数配额及显式 GC；调用方执行回收时必须 pin 所有仍被历史引用的媒体对象。捕获器对本次新建对象和已有引用都持有租约直到历史事务结束；捕获中途失败时只清理本次新建对象，已有引用不会被删除，残余孤儿仍由GC处理。工具输出的单对象和单 Run 捕获配额不替代媒体自身的 8MiB／32MiB／单消息64MiB 上限。即使关闭工具输出捕获，媒体快照仍使用 `data_dir/outputs/`。旧版本已经保存的纯本地路径历史没有可追溯的原始内容身份，继续按兼容路径读取；它无法追溯保证与原输入一致，新输入不受此限制。[保留与回收](context-management.md#长工具输出)

Compact、Review等非Execution请求不装载或展开媒体快照，也不访问原始媒体路径；历史标记仅投影为 `[Image N]`、`[Audio N]` 或 `[Video N]` 文本。只有当前Execution请求按profile能力和快照内容生成协议媒体部分，因此摘要或审核不会把内部分析用途变成一次新的媒体读取。

| 协议 | 图片 | 音频 | 视频 |
| --- | --- | --- | --- |
| OpenAI Chat Completions | `image_url` | `input_audio` | `file` + MIME data URL |
| OpenAI Responses | `input_image` | `input_audio` | `input_file` + MIME data URL |
| Anthropic Messages | base64 `image` block | 请求前失败 | 请求前失败 |

OpenAI 当前没有统一的原生视频content type，因此视频使用带 `video/*` MIME 的文件输入。此映射仍要求目标模型和网关实际支持视频文件，成功解析请求不代表已完成视频理解；服务拒绝时沿正常协议错误返回。真实模型、时长、帧率、音轨和采样行为尚未互操作验收。

DEV-082 起，宿主还按 `profile.multimodal.image` 把宿主工具产生的图片注入下一次 Execution 请求。只读取本次 request history 中未被 Compact／retirement 丢弃、由宿主写入 `ToolResult.media_refs` 且实际类型为 Image 的对象；File artifact 永不进入模型，工具产生的音频／视频也不注入。每个请求最多 8 张工具图片，聚合原始字节与 base64 均不超过 64 MiB；多个工具结果合并到 wire 后同样受该上限约束，不能按结果分别绕过。Chat Completions 在该 tool 消息之后附加一条仅含 `image_url` 的 user 内容；Responses 在 `function_call_output` 之后附加一条 `input_image` 的 user 内容；Anthropic Messages 把 base64 `image` block 放入同一 `tool_result` 的 content 数组。三种协议的 tool 文本都只序列化 `model_view()`（不含 `media_refs`），不把 base64 或内部分配引用写进文本或历史。图片能力关闭时不产生任何 image block，但截图结果仍以 `artifact_ref`、`mime`、`size`、`sha256`、`model_image_capability` 与 `model_image_status` 明确说明能力声明和未注入状态。Compact、Review 等非 Execution 请求不注入工具图片。逐图 8MiB 上限、输入预算和协议计数仍沿用现有检查。

## Chat Completions

`provider::chat::ChatModel` 使用明确的模型、profile、上下文窗口和输出上限。它以本地历史构造消息，显式发送 `store: false`，支持流式与完整 JSON、文本和多个工具调用，并在流完整结束后才返回完整调用；工具结果按原始 call ID 回传。usage 可用时保留 provider 数字。长度截断、拒绝、格式错误和缺少终止标志不会作为成功返回。收到非文本流事件后也不自动重试。

profile 明确选择 strict 时，无法在不改变工具语义的情况下转换的开放对象或可选字段会报配置错误；兼容网关可显式关闭 strict。兼容选项可改用 `max_tokens` 或省略流式 usage 请求。上下文保护使用本地估算加输出预留，不等同于供应商实际 token 计数，不自动删除历史。

当前开发线还支持兼容服务返回的 `reasoning_content`。完整 JSON 和 SSE 中的内容作为该轮 assistant 的协议项保存，后续请求将其回传到对应的 assistant 消息。流式片段按顺序组合，与文本和工具参数共用16MiB单轮聚合限额。历史投影仅接受 Chat 协议、单一字符串字段及紧邻的完整 assistant 语义项，孤立、畸形或跨协议项返回错误。已保存的协议项可在恢复后继续使用，用户可见文本、增量和会话导出使用原有语义投影。该字段的回传满足 DeepSeek 思考模式携带工具时的连续调用要求。[DeepSeek thinking mode](https://api-docs.deepseek.com/guides/thinking_mode/)

## Responses

`provider::responses::ResponsesModel` 显式发送 `store: false`，按本地历史回传原始 output items；不使用 `previous_response_id`。加密 reasoning、消息和函数调用按顺序保存，文本与工具调用作为独立运行时语义项关联到对应原始项；回传前会校验二者一致，避免重复或伪造调用。函数结果通过 `call_id` 与调用关联。

适配器支持完整 JSON 与 typed SSE，交叉检查分片参数、完成项和最终 output；响应完成且流结束后才返回工具调用。拒绝、截断、未完成流、冲突项及未支持的服务端工具不会被当作成功。可显式关闭 `reasoning.encrypted_content` 的 include 字段，以兼容不接受它的网关。

## Anthropic Messages

`provider::anthropic::AnthropicModel` 支持已选 `2026-10-21` 与 `2023-06-01` 两个版本的文本／本地工具子集（官方端点另有下文所述的原生 web 搜索），发送明确的版本头，不发送 `temperature`、`top_p` 或 `top_k`。默认仅当配置 `thinking_effort` 时附带 `output_config.effort`，不主动发送显式 `thinking` 参数，遇到 `max_tokens` 截断时按 `LimitReached` 收口而不自动续写。流式与完整响应均保留签名 thinking、redacted thinking 和原始内容块；thinking 不作为普通回答显示。

Prompt Caching 默认关闭以保持与兼容端点（例如 DeepSeek Anthropic 兼容服务）的互操作性；通过 `[profiles.<name>].prompt_cache = true` 或 CLI `--anthropic-prompt-cache` 显式开启后，适配器会在不超过 4 个 `ephemeral` 断点上限内依次标注静态 `system`、末尾工具定义以及至多 2 处滚动历史消息断点。若面对 Anthropic 官方端点（`api_version = "2026-10-21"`）需一次性启用全套官方特性，可在 profile 中设置 `anthropic_official_provider = true`（兼容 `anthropic_offical_provider` 别名）：系统将自动开启 Prompt Caching、随请求发送 `thinking: {"type": "adaptive", "display": "summarized"}`（可与 `thinking_effort` 的 `output_config.effort` 并存），并在执行期仅遇到纯文本／thinking 被 `max_tokens` 截断时，于同一 `Run` 预算内通过末尾追加 `user` 续写消息（不使用已废弃的 assistant prefill）最多自动续写 3 次；遇到不完整工具调用、Review/Compaction 请求或超过 3 次仍达 `max_tokens` 时继续返回 `output_limit`／`LimitReached`。

工具输入分片在内容块和消息完成后才形成调用。多个工具结果合并到紧随调用的 user 消息中，并分别关联 `tool_use_id`；截断、拒绝、签名缺失、未完成流与不支持的内容不会被视为成功。

## Provider 原生 web 搜索

D-122／D-123 的 provider 原生搜索由各协议适配器按 `[web] enabled` 与 `[web.search].mode` 声明，只用于 Execution 请求：

- `openai-chat-completions` 不支持原生搜索；宿主 endpoint 工具在线上声明为 `web_search_endpoint`，解析与历史重放恢复为 `web_search`。
- `openai-responses` 仅对官方 `https://api.openai.com/v1` 端点声明 builtin `{"type":"web_search"}`（自定义 `base_url` 默认不声明，profile 显式 `openai_official_provider = true` 方声明），声明固定 `search_context_size: "low"`。响应中的 `web_search_call` output item 与文本 `url_citation` 注解原样保存并在后续请求重放；`response.web_search_call.*` 与 `response.output_text.annotation.added` 流事件被接受。启用原生搜索时抑制宿主 endpoint 工具，端点工具在线上仍为 `web_search_endpoint`。
- `anthropic-messages` 仅当 `anthropic_official_provider = true` 时声明 server-side `web_search_20250305`，声明带 `max_uses`（默认 5，`[web.search].native_max_uses` 可调）。响应中的 `server_tool_use`、`web_search_tool_result`（结果或错误）和文本 `citations_delta` 被保留并重放；`stop_reason = "pause_turn"` 按续写处理：已接收内容块作为 assistant 前缀原样重放，立即发起下一次请求（计入共享模型请求预算与续写上限），配对校验仅在暂停时放行「最后一个 `server_tool_use` 尚无结果块」，流式与非流式一致。原生搜索启用时抑制宿主 endpoint 工具；endpoint 模式保持 `web_search` 名称。

两种原生搜索均不适用于 Manual Approval：服务端工具不经宿主派发、逐次审批无法约束，Manual 下不声明（`auto` 回退宿主 endpoint 或不注册，显式 `native` 不注册且不回退）。

原生搜索由 provider 执行，宿主不派发本地工具调用，也不经过宿主 web broker 的 DNS／私网／origin 防护；这些防护继续约束 `fetch_url` 与 endpoint 搜索。模式、回退顺序和费用边界见[配置](configuration.md#web-搜索来源websearch)。

## Profile 与独立核查

`provider::router::ProfileRouter`将执行请求固定到会话选定的profile。独立审核默认复用该profile，也可通过 `review.profile`指定另一个已注册的profile，甚至使用不同协议。审核使用空工具集合和独立操作数据，共享运行的模型请求／活跃时间预算。审核服务不可用、输出无效或指定profile不可用时退回人工确认，取消与预算耗尽仍终止运行。

Execution、Review和Compaction共用输出目标选择，当前以D-054覆盖D-053的旧缺省：最具体请求／用途显式值优先于profile显式max_output_tokens，其次为profile.limit.output声明值和适配器收到的上游output limit，最后回退65536；上限为1000000。审核省略review.max_output_tokens时继承所选核查profile，Compact省略用途覆盖时继承执行profile。每个适配器按最终wire输入计数和安全余量动态收缩实际输出，并在发送前重新验证。Chat发送max_completion_tokens或兼容max_tokens，Responses发送max_output_tokens，Messages发送max_tokens，counter与实际HTTP使用同一最终请求体。thinking／reasoning对输出额度的占用由实际模型协议决定，截断继续按output_limit处理。有限正文及JSON验证保持生效。[输出配置](configuration.md#模型输出-token-目标)、[完整请求预算](context-management.md#完整请求预算)

每个 profile 可独立设置 `thinking_effort`。Chat、Responses、Messages 分别使用 `reasoning_effort`、`reasoning.effort` 和 `output_config.effort`，未配置时省略字段，独立审核采用其目标 profile 的值。五档取值、模型兼容和指纹恢复规则见[配置说明](configuration.md#thinking-effort)。

## 后台工具映射

DEV-034 使用三种协议各自的本地 HTTP 夹具验证后台启动回执、查询与调用 ID 配对：受控命令仍在运行时，模型继续发出下一次请求；运行结束或触及预算时清理任务。模型、审核和后台控制共享运行预算。内存中的后台生命周期快照与完整对外事件输出的边界见[运行时接口](runtime.md)。真实服务联调不能由本地夹具代替。

## 真实服务抽样

2026-11-07，使用项目负责人提供的 `deepseek-flash` 测试配置，对其 Chat Completions、Responses 和 Anthropic Messages 接口分别完成流式文本、单次工具调用及工具结果回传。Anthropic 测试使用默认 `2026-10-21` 版本；工具为无本地副作用的测试替身。这是单一模型和服务的抽样，不证明其他模型、供应商或全部功能均已联调。Responses 在联调中发现并补充支持了 [reasoning 文本流事件](https://api-docs.deepseek.com/guides/responses_api/)；内容不作为普通答案展示。

可选探测程序为 `cargo run -p soyo-core --example protocol_probe -- 协议 API根路径 模型`；协议为 `chat`、`responses` 或 `anthropic`，凭据从标准输入读取，不写入项目配置。终端直接输入可能被回显，应通过关闭回显的安全输入方式提供。程序只输出检查阶段及状态，不执行本地工具或打印模型正文。不要将凭据写进命令行参数、示例或 Git。

## TUI可读推理投影

Responses 的 reasoning／summary 流校验输出索引、分段索引、可选 item ID、增量与 done 文本，并在完成前与最终输出对应。冲突或缺失返回 `invalid_model_response`，工具不会派发。兼容服务仅在流中提供明文、最终保留非空 encrypted_content 时仍可接入，该明文在恢复后无法从 opaque 内容重建。

开发线为适配器增加 `ModelUpdate::ThinkingDelta`，供应用层区分正文和服务返回的可读推理。Chat的 `reasoning_content`、Anthropic的thinking增量和Responses的reasoning／summary增量均经已有协议校验后投影。单个Chat事件同时包含正文和推理时保持二者顺序，签名、redacted与加密字段保持原有协议表示。

应用层ThinkingModel为TUI维护有界日志，并将已消费的推理增量转为Progress，沿用原有错误、重试与预算处理。完整JSON可从最终协议项提取允许的明文字段，TUI恢复时沿对应轮次重建。详细显示、凭据处理与限额见[TUI](tui.md#thinking任务清单与折叠)。
