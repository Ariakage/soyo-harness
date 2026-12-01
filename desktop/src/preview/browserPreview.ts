import type { Channel } from "@tauri-apps/api/core";
import { mockIPC } from "@tauri-apps/api/mocks";
import type {
  ActiveSessionDto_Serialize,
  ApprovalRequestDto_Deserialize,
  BootstrapStateDto_Serialize,
  CredentialRecordDto_Serialize,
  DesktopStreamEnvelope_Deserialize,
  ExportFormatDto,
  ExportScopeDto,
  InputRequestDto,
  McpServerDto_Serialize,
  ModuleStatusDto_Serialize,
  PermissionModeDto,
  SandboxBackendDto,
  SessionItemDto_Serialize,
  SessionPageDto_Serialize,
  StagedAttachmentDto,
  WorkModeDto,
} from "../bindings";

export type PreviewScene =
  | "home"
  | "conversation"
  | "markdown"
  | "approval"
  | "clarification"
  | "peripheral"
  | "usage"
  | "effort"
  | "model"
  | "browser"
  | "subagent"
  | "settings"
  | "error";

let installed = false;
let currentScene: PreviewScene = "conversation";
let activeAbort: { cancelled: boolean } | null = null;
let sequenceCounter = 1;

const BASE_TIMESTAMP = Math.floor(Date.now() / 1000);

const CONVERSATION_SESSION: ActiveSessionDto_Serialize = {
  id: "01930000-0000-7000-8000-000000000001",
  title: "Implement desktop UI preview with Vite HMR",
  workspace: "/workspace/soyo-harness",
  work_mode: "code",
  profile: "anthropic-official",
  model: "claude-sonnet-4-5",
  history_omitted: false,
  last_usage: {
    input_tokens: 1420,
    output_tokens: 380,
    cached_input_tokens: 512,
    estimated: false,
  },
  todos: [
    {
      id: "todo-1",
      content: "Wire Channel streaming in soyo-desktop",
      status: "completed",
    },
    {
      id: "todo-2",
      content: "Verify Streamdown + Mermaid budget fallback",
      status: "in_progress",
    },
    {
      id: "todo-3",
      content: "Add approval dialog round-trip (Stage 4)",
      status: "pending",
    },
  ],
  messages: [
    {
      id: "m-user-1",
      role: "user",
      label: "You",
      text: "Check the runtime boundary for soyo-desktop.",
      streaming: false,
      truncated: false,
      ordinal: 0,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
    {
      id: "m-tool-1",
      role: "tool",
      label: "Tool · read_file",
      text: "crates/soyo-app/src/lib.rs (lines 1-90): spawn_build_runtime + Launch",
      streaming: false,
      truncated: false,
      tool_call_id: "call_read_1",
      tool_name: "read_file",
      tool_summary: "crates/soyo-app/src/lib.rs · 90 lines",
      tool_ok: true,
      media_refs: [],
    },
    {
      id: "m-ast-1",
      role: "assistant",
      label: "Assistant",
      text: `In-process linking directly invokes \`soyo_app::spawn_build_runtime\`[^runtime] over \`Channel<DesktopStreamEnvelope>\`:

- Blocking SQLite reads stay isolated in \`offload_boundary\`.
- No remote assets or keyring plugins are loaded.

\`\`\`rust
pub async fn cancel_run(&self) -> bool {
    self.runtime.cancel_run()
}
\`\`\`

Type any prompt below to watch live **Channel** streaming and cancellation in your browser!

[^runtime]: Implemented in \`desktop/src-tauri/src/runtime_bridge.rs\`.`,
      streaming: false,
      truncated: false,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
    {
      id: "m-tool-2",
      role: "tool",
      label: "Tool · edit_file",
      text: `--- a/desktop/src/App.tsx
+++ b/desktop/src/App.tsx
@@ -855,7 +855,10 @@ export function App()
 const [copiedId, setCopiedId] = useState<string | null>(null);
+const [editDraft, setEditDraft] = useState<Draft | null>(null);
 const [forceHome, setForceHome] = useState(false);
@@ -912,4 +915,6 @@ function MessageRow()
-<Pencil className="h-3 w-3 opacity-50" />
+<button onClick={() => setEditDraft(msg.text)} title="Edit">
+  <Pencil className="h-3 w-3" />
+</button>`,
      streaming: false,
      truncated: false,
      tool_call_id: "call_edit_1",
      tool_name: "edit_file",
      tool_summary: "desktop/src/App.tsx",
      tool_ok: true,
      media_refs: [],
    },
    {
      id: "m-user-2",
      role: "user",
      label: "You",
      text: "Now verify the desktop build and summarize the result. [Image 1]",
      streaming: false,
      truncated: false,
      ordinal: 6,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [
        "soyo-media://media_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      ],
    },
    {
      id: "m-ast-2",
      role: "assistant",
      label: "Assistant",
      text: "Build passed. One caveat: the rewind fork cannot carry the screenshot below into the new session.",
      streaming: false,
      truncated: false,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
    {
      id: "m-tool-3",
      role: "tool",
      label: "Tool · browser_screenshot · call_shot_1",
      text: "Screenshot captured to the session media store.",
      streaming: false,
      truncated: false,
      tool_call_id: "call_shot_1",
      tool_name: "browser_screenshot",
      tool_summary: "screenshot.png · 214.6 KiB",
      tool_ok: true,
      media_refs: [
        "soyo-media://media_cccccccccccccccccccccccccccccc_dddddddddddddddddddddddddddddddddddddddddddddddddddddd",
      ],
    },
    {
      id: "m-user-3",
      role: "user",
      label: "You",
      text: "Refine the diff and re-run the checks with the page open.",
      streaming: false,
      truncated: false,
      ordinal: 8,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
  ],
};

const MARKDOWN_SHOWCASE_SESSION: ActiveSessionDto_Serialize = {
  ...CONVERSATION_SESSION,
  id: "01930000-0000-7000-8000-000000000009",
  title: "Markdown, Math & Mermaid Budget Showcase",
  work_mode: "plan",
  messages: [
    {
      id: "md-user-1",
      role: "user",
      label: "You",
      text: "Render syntax highlighting, GFM tables, math, Mermaid diagrams, and fallback cards.",
      streaming: false,
      truncated: false,
      ordinal: 0,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
    {
      id: "md-ast-1",
      role: "assistant",
      label: "Assistant",
      text: `### 1. Syntax Highlighting & Tables

| Capability | Engine | Budget |
| --- | --- | --- |
| Code Highlight | Shiki \`github-dark\` | 32 KiB / block |
| Math | KaTeX inline & block | 16 KiB / block |
| Diagrams | Mermaid strict | 8 KiB, <= 128 lines |

### 2. Math & HTML Safety

Inline energy $E = mc^2$ and literal HTML preservation: \`<script>alert('xss')</script>\` stays inert.

\\[
\\frac{\\partial L}{\\partial \\theta} = \\sum_{i=1}^{n} w_i x_i
\\]

### 3. Mermaid Diagram & Budget Fallback[^budget]

\`\`\`mermaid
flowchart LR
  User[Prompt] --> Bridge[RuntimeBridge]
  Bridge --> Stream[Channel Stream]
  Stream --> UI[Streamdown]
\`\`\`

\`\`\`mermaid
mindmap
  root((Disallowed type))
    fallback
\`\`\`

[^budget]: Disallowed diagram types (like \`mindmap\`) degrade safely into a **source fallback** card.`,
      streaming: false,
      truncated: false,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
  ],
};

const SUBAGENT_SHOWCASE_SESSION: ActiveSessionDto_Serialize = {
  ...CONVERSATION_SESSION,
  id: "01930000-0000-7000-8000-000000000010",
  title: "Find session restore & wire preview mode",
  work_mode: "code",
  messages: [
    {
      id: "sub-user-1",
      role: "user",
      label: "You",
      text: "Find where session restore is implemented, then wire preview mode.",
      streaming: false,
      truncated: false,
      ordinal: 0,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
    {
      id: "sub-tool-1",
      role: "tool",
      label: "subagent_explore",
      text: "grep restore_session -> done\nread_file session_store.rs -> done\nread_file runtime_bridge.rs -> running",
      streaming: false,
      truncated: false,
      tool_call_id: "call_sub_1",
      tool_name: "subagent_explore",
      tool_summary: "3 tool calls · 4.2k tok",
      tool_ok: true,
      media_refs: [],
    },
    {
      id: "sub-ast-1",
      role: "assistant",
      label: "Assistant",
      text: "Dispatched read-only `subagent_explore` to locate the session restore path while wiring preview scenes across `desktop/src/preview/browserPreview.ts`.",
      streaming: false,
      truncated: false,
      tool_call_id: null,
      tool_name: null,
      tool_summary: null,
      tool_ok: null,
      media_refs: [],
    },
  ],
};

export function isBrowserPreview(): boolean {
  return (
    typeof window !== "undefined" &&
    import.meta.env.DEV &&
    (!("__TAURI_INTERNALS__" in window) ||
      new URLSearchParams(window.location.search).get("preview") === "1")
  );
}

export const PREVIEW_APPROVAL_REQUEST: ApprovalRequestDto_Deserialize = {
  approval_id: "appr_preview_01",
  call_id: "call_exec_preview_01",
  run_id: "preview-run",
  tool: "exec",
  operation_summary: "Run workspace verification tests with cargo",
  arguments: { command: "cargo test -p soyo-core --locked" },
  formatted_call: "exec $ cargo test -p soyo-core --locked",
  action: "shell.exec",
  cwd: "/workspace/soyo-harness",
  work_mode: "code",
};

export const PREVIEW_INPUT_REQUEST: InputRequestDto = {
  input_id: "input_preview_01",
  question: "Which target bundle format should we inspect first?",
  options: ["macOS (.dmg / .app.tar.gz)", "Windows (NSIS setup)", "Linux (AppImage)"],
};

export function getPreviewScene(): PreviewScene {
  if (typeof window !== "undefined") {
    const param = new URLSearchParams(window.location.search).get("scene");
    if (
      param === "home" ||
      param === "markdown" ||
      param === "conversation" ||
      param === "approval" ||
      param === "clarification" ||
      param === "peripheral" ||
      param === "usage" ||
      param === "effort" ||
      param === "model" ||
      param === "browser" ||
      param === "subagent" ||
      param === "settings" ||
      param === "error"
    ) {
      currentScene = param;
    }
  }
  return currentScene;
}

export function getPreviewTab(): string | null {
  if (typeof window === "undefined") return null;
  return new URLSearchParams(window.location.search).get("tab");
}

export function setPreviewScene(scene: PreviewScene): void {
  currentScene = scene;
  if (typeof window !== "undefined") {
    const url = new URL(window.location.href);
    url.searchParams.set("scene", scene);
    window.history.replaceState({}, "", url.toString());
  }
}

function buildBootstrap(scene: PreviewScene): BootstrapStateDto_Serialize {
  // The home scene is a draft that exists only in the window: sessions are
  // created lazily on the first prompt, so the helper reports no session.
  const session =
    scene === "home" || scene === "model"
      ? null
      : scene === "subagent"
        ? SUBAGENT_SHOWCASE_SESSION
        : scene === "markdown"
          ? MARKDOWN_SHOWCASE_SESSION
          : CONVERSATION_SESSION;
  return {
    version: "0.3.0",
    config_ready: true,
    config_path: "~/.config/soyo/config.toml",
    config_error: null,
    workspace: "/workspace/soyo-harness",
    selected_profile: "anthropic-official",
    selected_model: "claude-sonnet-4-5",
    context_window_tokens: 200000,
    thinking_effort: "medium",
    work_mode: session?.work_mode ?? "work",
    pending_mode: null,
    permission_mode: "auto",
    sandbox_backend: "seatbelt",
    auto_compact: true,
    auto_compact_trigger_tokens: 160000,
    auto_compact_trigger_percent: 80,
    profiles: [
      {
        name: "anthropic-official",
        model: "claude-sonnet-4-5",
        protocol: "anthropic",
        context_window_tokens: 200000,
        thinking_effort: "medium",
      },
      {
        name: "openai-responses",
        model: "gpt-5.2",
        protocol: "openai_responses",
        context_window_tokens: 128000,
        thinking_effort: "high",
      },
    ],
    session,
    run_active: activeAbort !== null && !activeAbort.cancelled,
    active_run_id: activeAbort ? "preview-run" : null,
    pending_approval: null,
    pending_input: null,
  };
}

function simulateRunStream(
  prompt: string,
  channel: Channel<DesktopStreamEnvelope_Deserialize>,
  abortToken: { cancelled: boolean },
  targetSessionId?: string
) {
  const sessionId =
    targetSessionId ??
    (currentScene === "markdown"
      ? MARKDOWN_SHOWCASE_SESSION.id
      : CONVERSATION_SESSION.id);
  const runId = `run_preview_${Date.now()}`;
  const reqId = `req_${Date.now()}`;
  const callId = `call_exec_${Date.now()}`;

  const emit = (payload: DesktopStreamEnvelope_Deserialize) => {
    channel.onmessage(payload);
  };

  const makeSchema = (
    payload: Extract<
      DesktopStreamEnvelope_Deserialize,
      { kind: "schema_event" }
    >["data"]["payload"]
  ): DesktopStreamEnvelope_Deserialize => ({
    kind: "schema_event",
    data: {
      schema_version: 1,
      session_id: sessionId,
      run_id: runId,
      seq: sequenceCounter++,
      timestamp: new Date().toISOString(),
      payload,
    },
  });

  const steps: Array<{ delay: number; run: () => void }> = [
    {
      delay: 20,
      run: () =>
        emit(
          makeSchema({
            type: "run.started",
            data: {
              work_mode: "code",
              permissions: "auto",
              profile: "anthropic-official",
            },
          })
        ),
    },
    {
      delay: 60,
      run: () =>
        emit({
          kind: "context",
          data: {
            entries: [
              { label: "System Prompt", tokens: 1850 },
              { label: "Project Rules", tokens: 920 },
              { label: "Skills", tokens: 640 },
              { label: "Messages", tokens: 2410 },
              { label: "Tool Outputs", tokens: 530 },
            ],
            skills_count: 4,
            estimated: true,
          },
        }),
    },
    {
      delay: 90,
      run: () =>
        emit({
          kind: "thinking",
          data: [
            {
              request_id: reqId,
              text: `Analyzing request: "${prompt.slice(0, 80)}"\nInspecting workspace context...`,
              active: true,
              truncated: false,
              available: true,
            },
          ],
        }),
    },
    {
      delay: 140,
      run: () =>
        emit(
          makeSchema({
            type: "tool.requested",
            data: {
              call_id: callId,
              name: "exec",
              args: { cmd: "git status -s" },
              summary: "git status -s",
              formatted: "$ git status -s",
            },
          })
        ),
    },
    {
      delay: 200,
      run: () =>
        emit(
          makeSchema({
            type: "tool.finished",
            data: {
              call_id: callId,
              name: "exec",
              result: {
                ok: true,
                data: { exit_code: 0 },
                error: null,
                truncated: false,
                summary: "exit 0 · 14ms",
                formatted: "M desktop/src/App.tsx",
                media_refs: [],
              },
            },
          })
        ),
    },
    {
      delay: 250,
      run: () =>
        emit({
          kind: "thinking",
          data: [
            {
              request_id: reqId,
              text: `Analyzing request: "${prompt.slice(0, 80)}"\nPreparing structured response.`,
              active: false,
              truncated: false,
              available: true,
            },
          ],
        }),
    },
    {
      delay: 290,
      run: () =>
        emit(
          makeSchema({
            type: "model.text_delta",
            data: {
              request_id: reqId,
              text: `Processed **"${prompt.slice(0, 48)}"** in preview mode.\n\n`,
            },
          })
        ),
    },
    {
      delay: 360,
      run: () =>
        emit(
          makeSchema({
            type: "model.text_delta",
            data: {
              request_id: reqId,
              text: `\`\`\`ts\nconst channelReady = true;\n\`\`\`\n`,
            },
          })
        ),
    },
    {
      delay: 420,
      run: () => {
        emit(
          makeSchema({
            type: "model.finished",
            data: {
              request_id: reqId,
              purpose: "execution",
              ok: true,
              usage: {
                input_tokens: 1580,
                output_tokens: 46,
                cached_input_tokens: 512,
                estimated: true,
              },
              error: null,
            },
          })
        );
        activeAbort = null;
        emit({
          kind: "run_completed",
          data: {
            status: "completed",
            summary_line: "claude-sonnet-4-5 · 0.42s · ↑1.6k ↓46",
            todos: CONVERSATION_SESSION.todos,
            error: null,
          },
        });
      },
    },
  ];

  for (const step of steps) {
    setTimeout(() => {
      if (abortToken.cancelled) {
        return;
      }
      step.run();
    }, step.delay);
  }
}

export function installBrowserPreviewMock(): boolean {
  if (!isBrowserPreview() || installed) {
    return installed;
  }
  installed = true;
  currentScene = getPreviewScene();

  const samplePage: SessionPageDto_Serialize = {
    page: 1,
    page_size: 20,
    items: [
      {
        id: CONVERSATION_SESSION.id,
        workspace: CONVERSATION_SESSION.workspace,
        work_mode: CONVERSATION_SESSION.work_mode,
        profile: CONVERSATION_SESSION.profile,
        title: CONVERSATION_SESSION.title,
        updated_at: BASE_TIMESTAMP - 180,
        last_status: "completed",
      },
      {
        id: MARKDOWN_SHOWCASE_SESSION.id,
        workspace: MARKDOWN_SHOWCASE_SESSION.workspace,
        work_mode: MARKDOWN_SHOWCASE_SESSION.work_mode,
        profile: "openai-responses",
        title: MARKDOWN_SHOWCASE_SESSION.title,
        updated_at: BASE_TIMESTAMP - 3600,
        last_status: "completed",
      },
      {
        id: SUBAGENT_SHOWCASE_SESSION.id,
        workspace: "/workspace/AkaMemo",
        work_mode: "code",
        profile: "anthropic-official",
        title: "项目 AGENTS.md 与文档规范 (fork)",
        updated_at: BASE_TIMESTAMP - 7200,
        last_status: "completed",
      },
      {
        id: "01930000-0000-7000-8000-000000000011",
        workspace: "/workspace/ai-gateway",
        work_mode: "work",
        profile: "anthropic-official",
        title: "导出会话到 HANDOFF 文档",
        updated_at: BASE_TIMESTAMP - 18000,
        last_status: "completed",
      },
      {
        id: "01930000-0000-7000-8000-000000000012",
        workspace: "/workspace/ai-gateway",
        work_mode: "plan",
        profile: "anthropic-official",
        title: "调研沙箱隔离方案 (已归档)",
        updated_at: BASE_TIMESTAMP - 86400,
        last_status: "completed",
        archived_at: BASE_TIMESTAMP - 3600,
      },
    ],
  };

  let lastChannel: Channel<DesktopStreamEnvelope_Deserialize> | null = null;
  let previewWorkspace = CONVERSATION_SESSION.workspace;
  let previewProfile = "anthropic-official";
  let previewEffort: string | null = "medium";
  let previewBackend: SandboxBackendDto = "seatbelt";
  let previewAutoCompact = true;
  let previewTriggerTokens: number | null = 160000;
  let previewExperimental = {
    js_repl_enabled: false,
    subagents_enabled: false,
    routing_enabled: false,
    code_intel_enabled: false,
  };

  let previewModules: ModuleStatusDto_Serialize[] = [
    {
      module: "mcp",
      description: "Managed MCP tool bridges with credential injection",
      enabled: true,
      configured_enabled: true,
      override_enabled: null,
      source: "config",
      active: true,
      issue: null,
    },
    {
      module: "memory",
      description: "Global memory store with two-phase mutation review",
      enabled: true,
      configured_enabled: true,
      override_enabled: null,
      source: "config",
      active: true,
      issue: null,
    },
    {
      module: "browser",
      description: "Isolated headless browser automation module",
      enabled: false,
      configured_enabled: false,
      override_enabled: false,
      source: "session_override",
      active: false,
      issue: null,
    },
  ];

  let previewMcpServers: McpServerDto_Serialize[] = [
    {
      name: "filesystem",
      transport: "stdio",
      enabled: true,
      target: "soyo-fs-mcp --readonly",
      scopes: ["read:workspace"],
      credential_ref: null,
    },
    {
      name: "remote-docs",
      transport: "http",
      enabled: true,
      target: "https://docs.example.internal/mcp",
      scopes: ["docs:read"],
      credential_ref: "cred_docs_01",
    },
  ];

  let previewCredentials: CredentialRecordDto_Serialize[] = [
    {
      reference: "cred_docs_01",
      server: "remote-docs",
      audience: "https://docs.example.internal",
      scopes: ["docs:read"],
      kind: "bearer_env",
      revision: 1,
      revoked: false,
      oauth_resource: null,
    },
  ];

  const initialThemeParam =
    typeof window !== "undefined"
      ? new URLSearchParams(window.location.search).get("theme")
      : null;
  let previewPrefs = {
    nickname: "ariakage" as string | null,
    avatar_data: null as string | null,
    theme: (initialThemeParam === "light" || initialThemeParam === "dark"
      ? initialThemeParam
      : "system") as string | null,
    font_size: 14 as number | null,
    conversation_font: "default" as string | null,
    reduce_motion: false as boolean | null,
    inspector_open: true as boolean | null,
    recent_workspaces: [
      "/workspace/AkaMemo",
      "/workspace/ai-gateway",
    ] as string[],
  };
  let previewGlobalPrompt = "# Workspace Instructions\nFollow AGENTS.md and keep design tokens centralized.";

  const previewMemoryEntries = [
    {
      id: "mem_001",
      topic: "desktop-ui",
      text: "Lucide icons (lucide-react) are required for all desktop UI controls.",
      revision: 1,
    },
  ];
  const pendingPreviewActions = new Map<string, string>();

  const previewCheckpoints = [
    {
      token: { id: "019a0000-0000-7000-8000-0000000000a1", sha256: "a".repeat(64) },
      parent: null,
      workspace: { path: "/workspace/soyo-harness" },
      workspace_kind: "git_worktree",
      source: {
        session_id: "01930000-0000-7000-8000-000000000001",
        run_id: "run-preview",
        revision: 1,
        label: "cli",
      },
      files: 3,
      bytes: 18432,
    },
    {
      token: { id: "019a0000-0000-7000-8000-0000000000b2", sha256: "b".repeat(64) },
      parent: { id: "019a0000-0000-7000-8000-0000000000a1", sha256: "a".repeat(64) },
      workspace: { path: "/workspace/soyo-harness" },
      workspace_kind: "git_worktree",
      source: {
        session_id: "01930000-0000-7000-8000-000000000001",
        run_id: "run-preview",
        revision: 2,
        label: "auto:write_file",
      },
      files: 1,
      bytes: 4096,
    },
  ];
  const previewCheckpointDiff = {
    checkpoint: previewCheckpoints[1].token,
    source: previewCheckpoints[1].source,
    preview_truncated: false,
    files: [
      {
        path: "desktop/src/components/CheckpointsDialog.tsx",
        change: "modified",
        baseline: { kind: "file", sha256: "c".repeat(64), bytes: 3900, mode: 420 },
        current: {
          state: { kind: "file", sha256: "d".repeat(64), bytes: 4096, mode: 420 },
          observation: "sha256:d…",
        },
        unified_diff:
          "--- a/desktop/src/components/CheckpointsDialog.tsx\n+++ b/desktop/src/components/CheckpointsDialog.tsx\n@@ -1,4 +1,6 @@\n import { Check } from \"lucide-react\";\n+import { History } from \"lucide-react\";\n export function CheckpointsDialog() {\n+  // two-phase review panel\n   return null;\n }",
        preview_truncated: false,
      },
    ],
  };
  const pendingCheckpointActions = new Map<string, string>();

  // Sessions created lazily by submitting a draft with no session id; the
  // mock mirrors the helper by materializing the session at first submit and
  // carrying it in subsequent bootstraps.
  const createdSessions = new Map<string, ActiveSessionDto_Serialize>();

  const currentBootstrapState = (): BootstrapStateDto_Serialize => {
    const base = buildBootstrap(currentScene);
    const chosenProfile =
      base.profiles.find((p) => p.name === previewProfile) ?? base.profiles[0];
    const latestCreated =
      createdSessions.size > 0
        ? [...createdSessions.values()][createdSessions.size - 1]
        : null;
    return {
      ...base,
      workspace: previewWorkspace,
      selected_profile: previewProfile,
      selected_model: chosenProfile?.model ?? base.selected_model,
      context_window_tokens:
        chosenProfile?.context_window_tokens ?? base.context_window_tokens,
      thinking_effort: previewEffort,
      sandbox_backend: previewBackend,
      auto_compact: previewAutoCompact,
      auto_compact_trigger_tokens: previewTriggerTokens,
      ...(latestCreated && currentScene === "home"
        ? { session: latestCreated }
        : {}),
    };
  };

  mockIPC((cmd, args) => {
    switch (cmd) {
      case "list_sessions": {
        const payload = args as
          | {
              page?: number;
              includeArchived?: boolean | null;
              archivedFilter?: boolean | null;
            }
          | undefined;
        const page = payload?.page ?? 1;
        const createdItems: SessionItemDto_Serialize[] = [
          ...createdSessions.values(),
        ].map((session) => ({
          id: session.id,
          workspace: session.workspace,
          work_mode: session.work_mode,
          profile: session.profile,
          title: session.title,
          updated_at: Math.floor(Date.now() / 1000),
          last_status: "completed",
        }));
        const all: SessionItemDto_Serialize[] = [
          ...createdItems,
          ...samplePage.items,
        ];
        // Mirror the helper's precedence: `archivedFilter` (exact row class)
        // wins over the legacy `includeArchived` widening boolean.
        let items = all;
        if (payload?.archivedFilter === true) {
          items = all.filter((item) => item.archived_at != null);
        } else if (
          payload?.archivedFilter === false ||
          (payload?.archivedFilter == null && payload?.includeArchived !== true)
        ) {
          items = all.filter((item) => item.archived_at == null);
        }
        return {
          ...samplePage,
          items,
          page: page ?? 1,
        };
      }
      case "archive_session":
      case "unarchive_session": {
        const payload = args as { sessionId?: string } | undefined;
        const stamped = BASE_TIMESTAMP;
        samplePage.items = samplePage.items.map((item) =>
          item.id === payload?.sessionId
            ? {
                ...item,
                archived_at: cmd === "archive_session" ? stamped : undefined,
              }
            : item
        );
        return null;
      }
      case "release_session":
        return null;
      case "delete_session": {
        const payload = args as { sessionId?: string } | undefined;
        samplePage.items = samplePage.items.filter(
          (item) => item.id !== payload?.sessionId
        );
        return null;
      }
      case "get_bootstrap_state":
        return currentBootstrapState();
      case "new_session":
        return {
          id: `01930000-0000-7000-8000-${String(Date.now()).slice(-12)}`,
          title: "New preview session",
          workspace: "/workspace/soyo-harness",
          work_mode: "work",
          profile: "anthropic-official",
          model: "claude-sonnet-4-5",
          messages: [],
          todos: [],
          history_omitted: false,
          last_usage: null,
        };
      case "submit_prompt": {
        const payload = args as {
          prompt: string;
          sessionId?: string | null;
          onEvent: Channel<DesktopStreamEnvelope_Deserialize>;
        };
        const createNew = (payload as { createNew?: boolean }).createNew === true;
        const activeSid = payload.sessionId ?? CONVERSATION_SESSION.id;
        if (activeAbort && !activeAbort.cancelled && !createNew) {
          payload.onEvent.onmessage({
            kind: "schema_event",
            data: {
              schema_version: 1,
              session_id: activeSid,
              run_id: "preview-run",
              seq: sequenceCounter++,
              timestamp: new Date().toISOString(),
              payload: {
                type: "model.text_delta",
                data: {
                  request_id: `steer_${Date.now()}`,
                  text: `\n> Steered: ${payload.prompt}\n`,
                },
              },
            },
          });
          return {
            action: "steered",
            session_id: activeSid,
            run_id: "preview-run",
          };
        }
        const abortToken = { cancelled: false };
        activeAbort = abortToken;
        lastChannel = payload.onEvent;
        if (!payload.sessionId && !createdSessions.has(activeSid)) {
          createdSessions.set(activeSid, {
            ...CONVERSATION_SESSION,
            id: activeSid,
            title: payload.prompt.slice(0, 60),
            messages: [
              {
                id: `m-user-created-${Date.now()}`,
                role: "user",
                label: "You",
                text: payload.prompt,
                streaming: false,
                truncated: false,
                tool_call_id: null,
                tool_name: null,
                tool_summary: null,
                tool_ok: null,
                media_refs: [],
              },
              ...CONVERSATION_SESSION.messages.filter(
                (m) => m.role !== "user"
              ),
            ],
          });
        }
        simulateRunStream(payload.prompt, payload.onEvent, abortToken, activeSid);
        return {
          action: "started",
          session_id: activeSid,
          run_id: "preview-run",
        };
      }
      case "cancel_run": {
        if (!activeAbort || activeAbort.cancelled) {
          return false;
        }
        activeAbort.cancelled = true;
        activeAbort = null;
        lastChannel?.onmessage({
          kind: "run_completed",
          data: {
            status: "cancelled",
            summary_line: "claude-sonnet-4-5 · cancelled",
            todos: CONVERSATION_SESSION.todos,
            error: null,
          },
        });
        return true;
      }
      case "compact_session": {
        const payload = args as {
          onEvent: Channel<DesktopStreamEnvelope_Deserialize>;
        };
        setTimeout(() => {
          payload.onEvent.onmessage({
            kind: "run_completed",
            data: {
              status: "completed",
              summary_line: "compacted · claude-sonnet-4-5 · 0.08s",
              todos: CONVERSATION_SESSION.todos,
              error: null,
            },
          });
        }, 80);
        return {
          action: "compacting",
          session_id: CONVERSATION_SESSION.id,
          run_id: `compact_${Date.now()}`,
        };
      }
      case "reply_approval":
        return null;
      case "reply_input":
        return null;
      case "set_work_mode": {
        const mode = (args as { mode: WorkModeDto }).mode;
        return {
          current: activeAbort ? CONVERSATION_SESSION.work_mode : mode,
          pending: activeAbort ? mode : null,
          active_run: Boolean(activeAbort),
        };
      }
      case "set_permission_mode":
        return (args as { permissions: PermissionModeDto }).permissions;
      case "resume_session": {
        const req = args as { sessionId: string; acceptConfigChange?: boolean };
        const chosen =
          req.sessionId === MARKDOWN_SHOWCASE_SESSION.id
            ? MARKDOWN_SHOWCASE_SESSION
            : CONVERSATION_SESSION;
        return {
          bootstrap: {
            ...buildBootstrap(
              req.sessionId === MARKDOWN_SHOWCASE_SESSION.id
                ? "markdown"
                : "conversation"
            ),
            session: chosen,
          },
          recovered_runs: 0,
          recovered_tools: 0,
        };
      }
      case "fork_session_at": {
        const req = args as { sessionId: string; ordinal: number };
        const source =
          createdSessions.get(req.sessionId) ??
          (req.sessionId === MARKDOWN_SHOWCASE_SESSION.id
            ? MARKDOWN_SHOWCASE_SESSION
            : CONVERSATION_SESSION);
        // Mirror the helper: the fork keeps every message strictly before
        // the clicked user turn (`ordinal` marks those turns in the fixture).
        const cut = source.messages.findIndex(
          (m) => m.role === "user" && m.ordinal === req.ordinal
        );
        const kept = cut >= 0 ? source.messages.slice(0, cut) : source.messages;
        const forked: ActiveSessionDto_Serialize = {
          ...source,
          id: crypto.randomUUID(),
          title:
            kept.find((m) => m.role === "user")?.text.slice(0, 60) ??
            "New session",
          messages: kept,
          todos: [],
          last_usage: null,
        };
        createdSessions.set(forked.id, forked);
        return {
          bootstrap: { ...currentBootstrapState(), session: forked },
          recovered_runs: 0,
          recovered_tools: 0,
        };
      }
      case "set_workspace": {
        previewWorkspace = (args as { path: string }).path;
        return currentBootstrapState();
      }
      case "select_profile": {
        previewProfile = (args as { profile: string }).profile;
        return currentBootstrapState();
      }
      case "set_thinking_effort": {
        previewEffort = (args as { effort: string | null }).effort;
        return currentBootstrapState();
      }
      case "set_sandbox_backend": {
        previewBackend = (args as { backend: SandboxBackendDto }).backend;
        return currentBootstrapState();
      }
      case "set_autocompact": {
        const payload = args as {
          enabled: boolean;
          triggerTokens: number | null;
        };
        previewAutoCompact = payload.enabled;
        previewTriggerTokens = payload.triggerTokens;
        return currentBootstrapState();
      }
      case "list_extensions":
        return [
          {
            kind: "skill",
            id: "skill:lucide-guidelines",
            name: "lucide-icons",
            description: "Workspace UI icon conventions using lucide-react",
            scope: "workspace",
            version: "1.0.0",
            active: true,
          },
        ];
      case "list_jobs":
        return [];
      case "cancel_background_job":
        return false;
      case "list_modules":
        return previewModules;
      case "set_module_enabled": {
        const payload = args as { module: string; enabled: boolean };
        previewModules = previewModules.map((m) =>
          m.module === payload.module
            ? {
                ...m,
                enabled: payload.enabled,
                active: payload.enabled,
                override_enabled: payload.enabled,
                source: "desktop_override",
              }
            : m
        );
        return previewModules;
      }
      case "get_experimental_settings":
        return { ...previewExperimental };
      case "set_js_repl_enabled": {
        const payload = args as { enabled: boolean };
        previewExperimental = { ...previewExperimental, js_repl_enabled: payload.enabled };
        return { ...previewExperimental };
      }
      case "set_subagents_enabled": {
        const payload = args as { enabled: boolean };
        previewExperimental = { ...previewExperimental, subagents_enabled: payload.enabled };
        return { ...previewExperimental };
      }
      case "set_routing_enabled": {
        const payload = args as { enabled: boolean };
        previewExperimental = { ...previewExperimental, routing_enabled: payload.enabled };
        return { ...previewExperimental };
      }
      case "set_code_intel_enabled": {
        const payload = args as { enabled: boolean };
        previewExperimental = { ...previewExperimental, code_intel_enabled: payload.enabled };
        return { ...previewExperimental };
      }
      case "goal_list":
        return [];
      case "goal_jobs":
        return [];
      case "goal_status":
      case "goal_plan":
      case "goal_confirm":
      case "goal_pause":
      case "goal_resume":
      case "goal_cancel":
      case "goal_verify":
      case "goal_resolve":
      case "goal_replan":
      case "goal_continue":
      case "goal_start":
      case "goal_set_verifier":
      case "goal_report":
      case "goal_create":
        throw {
          code: "not_found",
          message: "No goals exist in browser preview.",
        };
      case "list_mcp_servers":
        return previewMcpServers;
      case "toggle_mcp_server": {
        const payload = args as { name: string; enabled: boolean };
        previewMcpServers = previewMcpServers.map((s) =>
          s.name === payload.name ? { ...s, enabled: payload.enabled } : s
        );
        return previewMcpServers;
      }
      case "list_credentials":
        return previewCredentials;
      case "import_credential": {
        const payload = args as {
          server: string;
          envVar: string;
          scopes: string[];
          approveScopes: boolean;
        };
        const record: CredentialRecordDto_Serialize = {
          reference: `cred_${payload.server}_${Date.now()}`,
          server: payload.server,
          audience: `env://${payload.envVar}`,
          scopes: payload.scopes,
          kind: payload.approveScopes ? "bearer_env" : "pending_approval",
          revision: 1,
          revoked: false,
          oauth_resource: null,
        };
        previewCredentials = [...previewCredentials, record];
        return record;
      }
      case "revoke_credential": {
        const { reference } = args as { reference: string };
        previewCredentials = previewCredentials.map((c) =>
          c.reference === reference ? { ...c, revoked: true } : c
        );
        return true;
      }
      case "query_memory": {
        const { command } = args as { command: string };
        return {
          settings: { enabled: true, root: "~/.soyo/memory" },
          data: { command, entries: previewMemoryEntries },
        };
      }
      case "prepare_memory_action": {
        const { command } = args as { command: string };
        const actionId = `act_${Date.now()}`;
        pendingPreviewActions.set(actionId, command);
        return {
          action_id: actionId,
          operation_id: "op_preview_1",
          expected_revision: "1",
          review: { command, effect: "preview staged mutation" },
        };
      }
      case "confirm_memory_action": {
        const { actionId } = args as { actionId: string };
        const command = pendingPreviewActions.get(actionId) ?? "unknown";
        pendingPreviewActions.delete(actionId);
        return {
          result: { applied: true, action_id: actionId, command },
        };
      }
      case "checkpoint_list": {
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            workspace: { path: "/workspace/soyo-harness" },
            page: 1,
            total: previewCheckpoints.length,
            next_page: null,
            checkpoints: previewCheckpoints,
          },
        };
      }
      case "checkpoint_diff": {
        return { data: previewCheckpointDiff };
      }
      case "checkpoint_recover": {
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            recovered: 1,
            outcomes: [
              {
                operation_id: "op_preview_recover_1",
                checkpoint: previewCheckpoints[0].token,
                status: "unknown",
                files: [{ path: "src/lib/i18n.ts", status: "unknown" }],
                error: null,
              },
            ],
          },
        };
      }
      case "observe_usage":
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            since_unixepoch: null,
            totals: {
              runs: 2,
              requests: 7,
              input_tokens: 12840,
              output_tokens: 3120,
              cached_input_tokens: 2048,
              cost: { USD: 42000 },
              estimated: false,
            },
            groups: [
              {
                dimension: "run",
                key: "01930000-0000-7000-8000-000000000101",
                totals: {
                  runs: 1,
                  requests: 4,
                  input_tokens: 7200,
                  output_tokens: 1800,
                  cached_input_tokens: 1024,
                  cost: { USD: 24000 },
                  estimated: false,
                },
              },
              {
                dimension: "profile",
                key: "anthropic-official",
                totals: {
                  runs: 2,
                  requests: 7,
                  input_tokens: 12840,
                  output_tokens: 3120,
                  cached_input_tokens: 2048,
                  cost: { USD: 42000 },
                  estimated: false,
                },
              },
            ],
          },
        };
      case "observe_timeline":
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            runs: ["01930000-0000-7000-8000-000000000101"],
            steps: [
              {
                index: 0,
                seq: 0,
                kind: "user_text",
                run_id: null,
                label: "user",
                input: { text: "Inspect the failing build" },
                output: null,
                status: "ok",
                error_code: null,
              },
              {
                index: 1,
                seq: 1,
                kind: "tool_call",
                run_id: "01930000-0000-7000-8000-000000000101",
                label: "tool read_file",
                input: { call_id: "call-1", name: "read_file", args: {} },
                output: null,
                status: "ok",
                error_code: null,
              },
              {
                index: 2,
                seq: 2,
                kind: "tool_call",
                run_id: "01930000-0000-7000-8000-000000000101",
                label: "tool exec finished",
                input: { call_id: "call-2", name: "exec" },
                output: { result: { ok: false, error: { code: "tool_error" } } },
                status: "failed",
                error_code: "tool_error",
              },
            ],
          },
        };
      case "observe_diagnose":
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            run_id: null,
            failed_step: 2,
            last_ok_step: 1,
            error_code: "tool_error",
            summary: "first failure at step 2 (ToolCall tool exec finished): tool_error",
            run_result: { status: "failed", stop_reason: "tool_error" },
            step_count: 3,
          },
        };
      case "observe_report":
        return {
          data: {
            session_id: "01930000-0000-7000-8000-000000000001",
            run_id: "01930000-0000-7000-8000-000000000101",
            run: { run_id: "01930000-0000-7000-8000-000000000101" },
            result: { status: "failed" },
            metrics: null,
            timeline: { session_id: "01930000-0000-7000-8000-000000000001", steps: [], runs: [] },
            diagnosis: {
              session_id: "01930000-0000-7000-8000-000000000001",
              run_id: "01930000-0000-7000-8000-000000000101",
              failed_step: 2,
              last_ok_step: 1,
              error_code: "tool_error",
              summary: "first failure at step 2 (ToolCall tool exec finished): tool_error",
              run_result: { status: "failed" },
              step_count: 3,
            },
          },
          markdown:
            "# Soyo run report\n\n- Session: `01930000-0000-7000-8000-000000000001`\n- Run: `01930000-0000-7000-8000-000000000101`\n- Steps: 3 | Failure: tool_error\n\n## Diagnosis\n\nfirst failure at step 2 (ToolCall tool exec finished): tool_error\n",
        };
      case "prepare_checkpoint_action": {
        const p = args as {
          action: string;
          paths: string[];
          label?: string | null;
        };
        const actionId = `ck_${Date.now()}`;
        pendingCheckpointActions.set(actionId, p.action);
        const kind =
          p.action === "restore"
            ? "restore"
            : p.action === "accept"
              ? "accept"
              : "capture";
        const review =
          kind === "restore"
            ? {
                operation_id: "op_preview_ck_1",
                journal_id: "journal_preview_1",
                kind: "restore",
                checkpoint: previewCheckpoints[0].token,
                changes: p.paths.map((path) => ({ path })),
                source: previewCheckpoints[0].source,
              }
            : {
                operation_id: "op_preview_ck_1",
                kind,
                checkpoint:
                  kind === "accept" ? previewCheckpoints[1].token : undefined,
                paths: p.paths,
                observations: p.paths.map((path) => ({
                  path,
                  current: { state: { kind: "file" }, observation: "obs" },
                })),
                source: previewCheckpoints[1].source,
              };
        return {
          action_id: actionId,
          operation_id: "op_preview_ck_1",
          review,
        };
      }
      case "confirm_checkpoint_action": {
        const p = args as { actionId: string; approvedPaths?: string[] | null };
        const action = pendingCheckpointActions.get(p.actionId) ?? "create";
        pendingCheckpointActions.delete(p.actionId);
        const isRestore = action === "restore";
        return {
          result: {
            operation_id: "op_preview_ck_1",
            status: isRestore ? "completed" : "captured",
            checkpoint: previewCheckpoints[0].token,
            files: (p.approvedPaths ?? []).map((path) => ({
              path,
              status: "applied",
              publication_observed: true,
              observed: null,
              error: null,
            })),
            error: null,
          },
        };
      }
      case "export_session": {
        const payload = args as {
          targetPath: string;
          format: ExportFormatDto;
          scope: ExportScopeDto;
        };
        return {
          path: `${previewWorkspace}/${payload.targetPath}`,
          format: payload.format,
          scope: payload.scope,
          bytes: 2048,
          receipt: { verified: true, preview: true },
        };
      }
      case "stage_attachments": {
        const { paths } = args as { paths: string[] };
        return paths.map((p, idx): StagedAttachmentDto => {
          const filename = p.split("/").pop() || `attachment-${idx + 1}`;
          const isImg = /\.(png|jpe?g|webp|gif)$/i.test(filename);
          return {
            id: `draft_${Date.now()}_${idx}`,
            token: `tok_${Date.now()}_${idx}`,
            path: p,
            filename,
            mime: isImg ? "image/png" : "text/plain",
            size_bytes: 4096,
            kind: isImg ? "image" : "file",
            preview_url: `soyo-attachment://localhost/draft/draft_${idx}`,
          };
        });
      }
      case "get_usage_stats": {
        const req = args as { days?: number; utcOffsetMinutes?: number | null };
        const rangeDays = req.days ?? 30;
        const offsetSecs = (req.utcOffsetMinutes ?? 0) * 60;
        const daySec = 86400;
        const now = Math.floor(Date.now() / 1000);
        const shift = (ts: number) => ts + offsetSecs;
        const todayStart =
          shift(now) - ((shift(now) % daySec) + daySec) % daySec - offsetSecs;
        return {
          range_days: rangeDays,
          generated_at: now,
          totals: {
            input_tokens: 18420,
            output_tokens: 6140,
            cached_input_tokens: 4800,
            runs: 7,
            requests: 19,
            estimated: true,
          },
          by_purpose: [
            {
              purpose: "execution",
              totals: {
                input_tokens: 15200,
                output_tokens: 5100,
                cached_input_tokens: 4200,
                runs: 7,
                requests: 14,
                estimated: true,
              },
            },
            {
              purpose: "review",
              totals: {
                input_tokens: 2100,
                output_tokens: 640,
                cached_input_tokens: 400,
                runs: 3,
                requests: 3,
                estimated: false,
              },
            },
            {
              purpose: "compaction",
              totals: {
                input_tokens: 1120,
                output_tokens: 400,
                cached_input_tokens: 200,
                runs: 2,
                requests: 2,
                estimated: false,
              },
            },
          ],
          days: [
            { day_start: todayStart - 13 * daySec, input_tokens: 3400, output_tokens: 1100, cached_input_tokens: 600, estimated: false },
            { day_start: todayStart - 12 * daySec, input_tokens: 4900, output_tokens: 1620, cached_input_tokens: 1100, estimated: false },
            { day_start: todayStart - 11 * daySec, input_tokens: 2800, output_tokens: 940, cached_input_tokens: 450, estimated: false },
            { day_start: todayStart - 10 * daySec, input_tokens: 6800, output_tokens: 2210, cached_input_tokens: 1800, estimated: false },
            { day_start: todayStart - 9 * daySec, input_tokens: 5100, output_tokens: 1680, cached_input_tokens: 1300, estimated: false },
            { day_start: todayStart - 8 * daySec, input_tokens: 4200, output_tokens: 1350, cached_input_tokens: 900, estimated: false },
            { day_start: todayStart - 7 * daySec, input_tokens: 7900, output_tokens: 2640, cached_input_tokens: 2100, estimated: true },
            { day_start: todayStart - 6 * daySec, input_tokens: 6400, output_tokens: 2050, cached_input_tokens: 1550, estimated: false },
            { day_start: todayStart - 5 * daySec, input_tokens: 3900, output_tokens: 1290, cached_input_tokens: 820, estimated: false },
            { day_start: todayStart - 4 * daySec, input_tokens: 8500, output_tokens: 2890, cached_input_tokens: 2400, estimated: true },
            { day_start: todayStart - 3 * daySec, input_tokens: 5700, output_tokens: 1920, cached_input_tokens: 1400, estimated: false },
            { day_start: todayStart - 2 * daySec, input_tokens: 5200, output_tokens: 1800, cached_input_tokens: 1200, estimated: false },
            { day_start: todayStart - daySec, input_tokens: 7100, output_tokens: 2340, cached_input_tokens: 1900, estimated: true },
            { day_start: todayStart, input_tokens: 6120, output_tokens: 2000, cached_input_tokens: 1700, estimated: false },
          ],
        };
      }
      case "get_helper_status":
        return {
          connected: true,
          version: "0.3.0",
          pid: 42100,
          active_runs: activeAbort && !activeAbort.cancelled ? 1 : 0,
          active_clients: 1,
          detail: null,
        };
      case "get_user_name":
        return "ariakage";
      case "get_desktop_prefs":
        return previewPrefs;
      case "update_desktop_prefs": {
        const req = (args as { params?: Partial<typeof previewPrefs> }).params ?? {};
        previewPrefs = {
          ...previewPrefs,
          ...(req.theme !== undefined ? { theme: req.theme } : {}),
          ...(req.font_size !== undefined ? { font_size: req.font_size } : {}),
          ...(req.conversation_font !== undefined
            ? { conversation_font: req.conversation_font }
            : {}),
          ...(req.reduce_motion !== undefined
            ? { reduce_motion: req.reduce_motion }
            : {}),
          ...(req.inspector_open !== undefined
            ? { inspector_open: req.inspector_open }
            : {}),
          ...(req.recent_workspaces !== undefined
            ? { recent_workspaces: req.recent_workspaces ?? [] }
            : {}),
        };
        return previewPrefs;
      }
      case "set_nickname": {
        const req = args as { nickname?: string | null };
        previewPrefs = { ...previewPrefs, nickname: req.nickname ?? null };
        return previewPrefs;
      }
      case "set_avatar": {
        const req = args as { sourcePath?: string | null };
        previewPrefs = {
          ...previewPrefs,
          avatar_data: req.sourcePath ? "data:image/png;base64," : null,
        };
        return previewPrefs;
      }
      case "get_global_prompt":
        return {
          content: previewGlobalPrompt,
          path: "~/.soyo/AGENTS.md",
          source_path: null,
        };
      case "set_global_prompt": {
        const req = args as { content: string };
        previewGlobalPrompt = req.content;
        return {
          content: previewGlobalPrompt,
          path: "~/.soyo/AGENTS.md",
          source_path: null,
        };
      }
      default:
        throw {
          code: "preview_unimplemented",
          message: `Command '${cmd}' is not mocked in browser preview yet.`,
        };
    }
  });

  return true;
}
