import { Channel, isTauri } from "@tauri-apps/api/core";
import { create } from "zustand";
import {
  commands,
  type ActiveSessionDto_Serialize,
  type ApprovalRequestDto_Deserialize,
  type AttachmentTokenDto,
  type BootstrapStateDto_Serialize,
  type ContextEntryDto,
  type DesktopError,
  type DesktopStreamEnvelope_Deserialize,
  type ErrorInfoDto,
  type InputRequestDto,
  type McpStatusBadgeDto,
  type MessageRoleDto,
  type PermissionModeDto,
  type RestoredMessageDto_Serialize,
  type SchemaEnvelopeDto_Deserialize,
  type SessionItemDto_Serialize,
  type PastedAttachmentItem,
  type StagedAttachmentDto,
  type ThinkingSnapshotDto,
  type TodoItemDto,
  type UsageDto_Serialize,
  type WorkModeDto,
} from "../bindings";
import {
  DEFAULT_LOCALE,
  type LocaleId,
} from "../lib/i18n";
import { sameError } from "../lib/errorPresentation";
import { sanitizeDisplayText } from "../lib/sanitize";
import { isBrowserPreview } from "../preview/browserPreview";

export type MarkdownDisplayMode = "render" | "source";
export type ThemePreference = "system" | "light" | "dark";
export type ResolvedTheme = "dark" | "light";
export type ConversationFont = "default" | "serif" | "system";
export type ConversationFontSize = 13 | 14 | 16;

/**
 * A thinking snapshot plus the transcript position it belongs to: the id of
 * the last message that existed when this request's card first arrived.
 * Rendering places the card right after that message, so a request that only
 * produced a tool call keeps its reasoning above that tool card.
 */
export interface DesktopThinkingEntry extends ThinkingSnapshotDto {
  anchor_id: string | null;
}

export interface DesktopMessage {
  id: string;
  role: MessageRoleDto;
  label: string;
  text: string;
  streaming: boolean;
  truncated: boolean;
  /** Durable history ordinal for restored user turns; the edit affordance
   * rewinds by forking at exactly this boundary. Absent for streamed/local
   * messages until the next bootstrap rehydrates them. */
  ordinal?: number | null;
  toolCallId?: string | null;
  toolName?: string | null;
  toolSummary?: string | null;
  toolOk?: boolean | null;
  toolState?: "requested" | "running" | "ok" | "error";
  toolRequestFormatted?: string;
  toolReviewNote?: string;
  toolError?: ErrorInfoDto | null;
  mediaRefs: string[];
  /** True when this user turn was submitted with attachments (live) or the
   * restored message carried media refs. The rewind edit cannot re-stage
   * them, so the composer hints that attachments are not carried over. */
  hadAttachments?: boolean;
}

export interface AppState {
  initialized: boolean;
  loading: boolean;
  bootstrap: BootstrapStateDto_Serialize | null;
  sessionId: string | null;
  sessionTitle: string;
  historyOmitted: boolean;
  workMode: WorkModeDto;
  pendingMode: WorkModeDto | null;
  permissionMode: PermissionModeDto;
  messages: DesktopMessage[];
  thinkingEntries: DesktopThinkingEntry[];
  contextEntries: ContextEntryDto[];
  contextSkillsCount: number | null;
  contextEstimated: boolean;
  mcpServers: McpStatusBadgeDto[];
  todos: TodoItemDto[];
  lastUsage: UsageDto_Serialize | null;
  recentSessions: SessionItemDto_Serialize[];
  runActive: boolean;
  cancelling: boolean;
  /** A compaction request is queued behind the active run. */
  compactionPending: boolean;
  activeRunId: string | null;
  summaryLine: string | null;
  markdownMode: MarkdownDisplayMode;
  locale: LocaleId;
  /** Hide per-step thinking cards and tool cards behind one summary row. */
  activityCollapsed: boolean;
  pendingApproval: ApprovalRequestDto_Deserialize | null;
  pendingInput: InputRequestDto | null;
  stagedAttachments: StagedAttachmentDto[];
  ultracodeEnabled: boolean;
  submitMode: "steer" | "queue";
  queuedPrompt: { prompt: string; attachments: AttachmentTokenDto[] } | null;
  /** True while a streaming channel owned by this window is attached to the
   * active run; false for runs started elsewhere (polled via get_run_state). */
  streamOwned: boolean;
  configChangeSessionId: string | null;
  recoveryBanner: string | null;
  userName: string | null;
  nickname: string | null;
  avatarData: string | null;
  theme: ThemePreference;
  resolvedTheme: ResolvedTheme;
  fontSize: ConversationFontSize;
  conversationFont: ConversationFont;
  reduceMotion: boolean;
  inspectorOpenPref: boolean | null;
  helperReconnecting: boolean;
  /** Command/IPC failures surfaced in the top banner. */
  error: DesktopError | null;
  /**
   * Terminal run failure shown inline in the conversation. Kept apart from
   * `error` so a bootstrap refresh cannot erase it before the user reads it.
   */
  runError: DesktopError | null;
  /** Recently used workspace directories (most recent first), persisted
   * user-level by the helper. */
  recentWorkspaces: string[];
  /** One-shot composer seed for text that must survive the home→conversation
   * remount — e.g. a first submission that failed before creating the
   * session, or the text of a message being edited after a rewind fork.
   * Consumed (cleared) as soon as a composer adopts it. */
  restoredDraft:
    | { text: string; nonce: number; attachmentsDropped?: boolean }
    | null;

  initApp: () => Promise<void>;
  reconnectHelper: () => Promise<void>;
  applyBootstrap: (boot: BootstrapStateDto_Serialize) => void;
  setThinkingEffort: (effort: string | null, ultracode?: boolean) => Promise<boolean>;
  selectProfile: (profile: string) => Promise<boolean>;
  setSubmitMode: (mode: "steer" | "queue") => void;
  clearQueuedPrompt: () => void;
  refreshBootstrap: () => Promise<void>;
  syncRunState: () => Promise<void>;
  refreshSessions: (page?: number) => Promise<void>;
  archiveSession: (sessionId: string) => Promise<boolean>;
  unarchiveSession: (sessionId: string) => Promise<boolean>;
  deleteSession: (sessionId: string) => Promise<boolean>;
  startNewSession: () => Promise<void>;
  stageAttachments: (paths: string[]) => Promise<boolean>;
  stagePastedAttachments: (items: PastedAttachmentItem[]) => Promise<boolean>;
  removeStagedAttachment: (id: string) => void;
  submitPrompt: (
    prompt: string,
    attachments?: AttachmentTokenDto[]
  ) => Promise<boolean>;
  cancelActiveRun: () => Promise<void>;
  compactCurrentSession: () => Promise<boolean>;
  replyApproval: (approved: boolean) => Promise<boolean>;
  replyInput: (answer: string) => Promise<boolean>;
  setWorkMode: (mode: WorkModeDto) => Promise<boolean>;
  cycleWorkMode: () => Promise<boolean>;
  setPermissionMode: (permissions: PermissionModeDto) => Promise<boolean>;
  resumeSession: (
    sessionId: string,
    acceptConfigChange?: boolean
  ) => Promise<"ok" | "needs_confirm" | "error">;
  /** Fork the conversation at a restored user message and switch to the
   * fork, keeping the original session untouched. */
  forkSessionAt: (sessionId: string, ordinal: number) => Promise<boolean>;
  clearConfigChangePrompt: () => void;
  setMarkdownMode: (mode: MarkdownDisplayMode) => void;
  toggleMarkdownMode: () => void;
  setLocale: (locale: LocaleId) => void;
  toggleActivityCollapsed: () => void;
  setNickname: (nickname: string | null) => Promise<boolean>;
  setAvatar: (sourcePath: string | null) => Promise<boolean>;
  switchWorkspace: (path: string) => Promise<boolean>;
  removeRecentWorkspace: (path: string) => void;
  setTheme: (theme: ThemePreference) => Promise<void>;
  setFontSize: (fontSize: ConversationFontSize) => Promise<void>;
  setConversationFont: (conversationFont: ConversationFont) => Promise<void>;
  setReduceMotion: (reduceMotion: boolean) => Promise<void>;
  setInspectorOpenPref: (inspectorOpen: boolean) => Promise<void>;
  applySystemThemeChange: () => void;
  clearError: () => void;
  clearRunError: () => void;
  setRestoredDraft: (text: string, attachmentsDropped?: boolean) => void;
  clearRestoredDraft: () => void;
  handleStreamEnvelope: (envelope: DesktopStreamEnvelope_Deserialize) => void;
}

const VALID_THEMES: ReadonlySet<string> = new Set(["system", "light", "dark"]);
const VALID_FONTS: ReadonlySet<string> = new Set(["default", "serif", "system"]);
const DISCONNECT_CODES: ReadonlySet<string> = new Set([
  "helper_disconnected",
  "helper_io",
  "helper_shutdown",
]);

function readPreviewThemeParam(): ThemePreference | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = new URLSearchParams(window.location.search).get("theme");
    if (raw === "light" || raw === "dark" || raw === "system") {
      return raw;
    }
  } catch {
    // Ignore malformed URLs.
  }
  return null;
}

function getSystemTheme(): ResolvedTheme {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: light)").matches
      ? "light"
      : "dark";
  }
  return "dark";
}

function resolveTheme(pref: ThemePreference): ResolvedTheme {
  if (pref === "light" || pref === "dark") {
    return pref;
  }
  return getSystemTheme();
}

function applyAppearanceToDom(opts: {
  theme: ThemePreference;
  resolvedTheme: ResolvedTheme;
  fontSize: ConversationFontSize;
  conversationFont: ConversationFont;
  reduceMotion: boolean;
}) {
  if (typeof document !== "undefined") {
    const root = document.documentElement;
    root.dataset.theme = opts.resolvedTheme;
    root.style.colorScheme = opts.resolvedTheme;
    root.dataset.convSize = String(opts.fontSize);
    root.dataset.convFont = opts.conversationFont;
    root.dataset.reduceMotion = opts.reduceMotion ? "true" : "false";
  }
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem("soyo.theme", opts.resolvedTheme);
    } catch {
      // Storage may be unavailable in restricted frames.
    }
  }
  if (isTauri() && !isBrowserPreview()) {
    void import("@tauri-apps/api/window")
      .then((mod) =>
        mod.getCurrentWindow?.().setTheme(opts.theme === "system" ? null : opts.theme)
      )
      .catch(() => {});
  }
}

function normalizeThemePref(raw: string | null | undefined): ThemePreference {
  return raw && VALID_THEMES.has(raw) ? (raw as ThemePreference) : "system";
}

function normalizeLocale(raw: string | null | undefined): LocaleId {
  return raw === "zh-CN" || raw === "zh-TW" || raw === "en-US"
    ? raw
    : DEFAULT_LOCALE;
}

function normalizeFontSize(raw: number | null | undefined): ConversationFontSize {
  return raw === 13 || raw === 14 || raw === 16 ? raw : 14;
}

function normalizeConversationFont(raw: string | null | undefined): ConversationFont {
  return raw && VALID_FONTS.has(raw) ? (raw as ConversationFont) : "default";
}

const MAX_RENDERED_MESSAGES = 400;
const RUN_STATE_POLL_MS = 1500;

let runStatePollTimer: ReturnType<typeof setInterval> | null = null;

function stopRunStatePoll() {
  if (runStatePollTimer !== null) {
    clearInterval(runStatePollTimer);
    runStatePollTimer = null;
  }
}

/** Keep the helper's run state mirrored while a run owned by another client
 * (CLI/TUI) is active — this window has no event channel for it. */
function ensureRunStatePoll() {
  const state = useAppStore.getState();
  if (state.runActive && !state.streamOwned) {
    if (runStatePollTimer === null) {
      runStatePollTimer = setInterval(() => {
        void useAppStore.getState().syncRunState();
      }, RUN_STATE_POLL_MS);
    }
  } else {
    stopRunStatePoll();
  }
}

function trimMessages(messages: DesktopMessage[]): DesktopMessage[] {
  if (messages.length <= MAX_RENDERED_MESSAGES) {
    return messages;
  }
  return messages.slice(messages.length - MAX_RENDERED_MESSAGES);
}

function fromRestoredMessage(msg: RestoredMessageDto_Serialize): DesktopMessage {
  return {
    id: msg.id,
    role: msg.role,
    label: sanitizeDisplayText(msg.label),
    text: sanitizeDisplayText(msg.text),
    streaming: msg.streaming,
    truncated: msg.truncated,
    ordinal: msg.ordinal ?? null,
    toolCallId: msg.tool_call_id,
    toolName: msg.tool_name,
    toolSummary: msg.tool_summary ? sanitizeDisplayText(msg.tool_summary) : null,
    toolOk: msg.tool_ok,
    toolState:
      msg.tool_ok === true ? "ok" : msg.tool_ok === false ? "error" : undefined,
    mediaRefs: msg.media_refs,
    hadAttachments:
      msg.role === "user" ? msg.media_refs.length > 0 : undefined,
  };
}

function applySessionDto(
  session: ActiveSessionDto_Serialize | null
): Partial<AppState> {
  if (!session) {
    return {
      sessionId: null,
      sessionTitle: "New session",
      historyOmitted: false,
      messages: [],
      todos: [],
      lastUsage: null,
    };
  }
  return {
    sessionId: session.id,
    sessionTitle: sanitizeDisplayText(session.title || "Untitled session"),
    workMode: session.work_mode,
    historyOmitted: session.history_omitted,
    messages: trimMessages(session.messages.map(fromRestoredMessage)),
    todos: session.todos,
    lastUsage: session.last_usage,
  };
}

function normalizeError(err: unknown): DesktopError {
  if (
    typeof err === "object" &&
    err !== null &&
    "code" in err &&
    "message" in err
  ) {
    const e = err as { code: unknown; message: unknown };
    return {
      code: String(e.code),
      message: sanitizeDisplayText(String(e.message)),
    };
  }
  return {
    code: "ipc_error",
    message: sanitizeDisplayText(err instanceof Error ? err.message : String(err)),
  };
}

function applySchemaEvent(
  state: AppState,
  envelope: SchemaEnvelopeDto_Deserialize
): Partial<AppState> {
  const payload = envelope.payload;
  const runPrefix = envelope.run_id ?? envelope.session_id;

  switch (payload.type) {
    case "session.created":
    case "session.resumed":
      return {
        sessionId: envelope.session_id,
        workMode: payload.data.work_mode,
        permissionMode: payload.data.permissions,
      };
    case "run.started":
      return {
        runActive: true,
        activeRunId: envelope.run_id ?? state.activeRunId,
        workMode: payload.data.work_mode,
        permissionMode: payload.data.permissions,
        summaryLine: null,
        runError: null,
      };
    case "mode.change_requested":
      return {
        pendingMode: payload.data.to,
      };
    case "mode.changed":
      return {
        workMode: payload.data.to,
        pendingMode: null,
      };
    case "model.routed": {
      if (payload.data.purpose !== "execution" || !state.bootstrap) {
        return {};
      }
      const nextBootstrap = {
        ...state.bootstrap,
        selected_profile: payload.data.profile,
        selected_model: payload.data.model,
      };
      return {
        bootstrap: nextBootstrap,
        ...(payload.data.fallback_from
          ? {
              summaryLine: `${payload.data.fallback_from} -> ${payload.data.profile} (${payload.data.reason})`,
            }
          : {}),
      };
    }
    case "model.started":
      return {};
    case "model.text_delta": {
      const msgId = `model:${runPrefix}:${payload.data.request_id}`;
      const chunk = sanitizeDisplayText(payload.data.text);
      const idx = state.messages.findIndex((m) => m.id === msgId);
      if (idx >= 0) {
        const next = [...state.messages];
        next[idx] = {
          ...next[idx],
          text: next[idx].text + chunk,
          streaming: true,
        };
        return { messages: next };
      }
      return {
        messages: trimMessages([
          ...state.messages,
          {
            id: msgId,
            role: "assistant",
            label: "Assistant",
            text: chunk,
            streaming: true,
            truncated: false,
            mediaRefs: [],
          },
        ]),
      };
    }
    case "model.finished": {
      const msgId = `model:${runPrefix}:${payload.data.request_id}`;
      const next = state.messages.map((m) =>
        m.id === msgId ? { ...m, streaming: false } : m
      );
      return {
        messages: next,
        lastUsage: payload.data.usage
          ? {
              input_tokens: payload.data.usage.input_tokens ?? null,
              output_tokens: payload.data.usage.output_tokens ?? null,
              cached_input_tokens: payload.data.usage.cached_input_tokens ?? null,
              estimated: payload.data.usage.estimated,
            }
          : state.lastUsage,
        error:
          !payload.data.ok && payload.data.error
            ? {
                code: payload.data.error.code,
                message: sanitizeDisplayText(payload.data.error.message),
              }
            : state.error,
      };
    }
    case "tool.requested": {
      const msgId = `tool:${payload.data.call_id}`;
      const existing = state.messages.findIndex((m) => m.id === msgId);
      const formatted = sanitizeDisplayText(payload.data.formatted);
      const summary = payload.data.summary
        ? sanitizeDisplayText(payload.data.summary)
        : null;
      const entry: DesktopMessage = {
        id: msgId,
        role: "tool",
        label: `Tool · ${payload.data.name}`,
        text: formatted,
        toolRequestFormatted: formatted,
        streaming: true,
        truncated: false,
        toolCallId: payload.data.call_id,
        toolName: payload.data.name,
        toolSummary: summary,
        toolOk: null,
        toolState: "requested",
        mediaRefs: [],
      };
      if (existing >= 0) {
        const next = [...state.messages];
        next[existing] = { ...next[existing], ...entry };
        return { messages: next };
      }
      return {
        messages: trimMessages([...state.messages, entry]),
      };
    }
    case "permission.reviewed": {
      const msgId = `tool:${payload.data.call_id}`;
      const note = sanitizeDisplayText(
        `${payload.data.source}: ${payload.data.decision} (${payload.data.reason})`
      );
      return {
        messages: state.messages.map((m) =>
          m.id === msgId ? { ...m, toolReviewNote: note } : m
        ),
      };
    }
    case "tool.started": {
      const msgId = `tool:${payload.data.call_id}`;
      return {
        messages: state.messages.map((m) =>
          m.id === msgId ? { ...m, toolState: "running", streaming: true } : m
        ),
      };
    }
    case "tool.finished": {
      const msgId = `tool:${payload.data.call_id}`;
      const res = payload.data.result;
      const formatted = sanitizeDisplayText(res.formatted);
      const summary = res.summary ? sanitizeDisplayText(res.summary) : null;
      const idx = state.messages.findIndex((m) => m.id === msgId);
      if (idx >= 0) {
        const next = [...state.messages];
        next[idx] = {
          ...next[idx],
          text: formatted,
          streaming: false,
          truncated: res.truncated,
          toolSummary: summary ?? next[idx].toolSummary,
          toolOk: res.ok,
          toolState: res.ok ? "ok" : "error",
          toolError: res.error ?? null,
          mediaRefs: res.media_refs,
        };
        return { messages: next };
      }
      return {
        messages: trimMessages([
          ...state.messages,
          {
            id: msgId,
            role: "tool",
            label: `Tool · ${payload.data.name}`,
            text: formatted,
            streaming: false,
            truncated: res.truncated,
            toolCallId: payload.data.call_id,
            toolName: payload.data.name,
            toolSummary: summary,
            toolOk: res.ok,
            toolState: res.ok ? "ok" : "error",
            toolError: res.error ?? null,
            mediaRefs: res.media_refs,
          },
        ]),
      };
    }
    case "mcp.status":
      return { mcpServers: payload.data.servers };
    case "run.finished":
      return {
        lastUsage: payload.data.usage
          ? {
              input_tokens: payload.data.usage.input_tokens ?? null,
              output_tokens: payload.data.usage.output_tokens ?? null,
              cached_input_tokens: payload.data.usage.cached_input_tokens ?? null,
              estimated: payload.data.usage.estimated,
            }
          : state.lastUsage,
      };
    default:
      return {};
  }
}

export const useAppStore = create<AppState>((set, get) => {
  const createEventChannel = () => {
    const channel = new Channel<DesktopStreamEnvelope_Deserialize>();
    channel.onmessage = (envelope) => {
      get().handleStreamEnvelope(envelope);
    };
    return channel;
  };

  const initialTheme: ThemePreference = readPreviewThemeParam() ?? "system";
  const initialResolvedTheme: ResolvedTheme = resolveTheme(initialTheme);
  let reconnectInFlight = false;

  const persistPrefs = (patch: {
    theme?: string;
    font_size?: number;
    conversation_font?: string;
    reduce_motion?: boolean;
    inspector_open?: boolean;
    recent_workspaces?: string[];
    locale?: string;
  }) => {
    void commands
      .updateDesktopPrefs({
        theme: patch.theme ?? null,
        font_size: patch.font_size ?? null,
        conversation_font: patch.conversation_font ?? null,
        reduce_motion: patch.reduce_motion ?? null,
        inspector_open: patch.inspector_open ?? null,
        recent_workspaces: patch.recent_workspaces ?? null,
        locale: patch.locale ?? null,
      })
      .catch(() => {});
  };

  const reportError = (err: DesktopError) => {
    const isDisconnect = DISCONNECT_CODES.has(err.code);
    if (isDisconnect) {
      set({
        error: err,
        helperReconnecting: true,
        runActive: false,
        streamOwned: false,
        cancelling: false,
      });
      void get().reconnectHelper();
    } else {
      set({ error: err });
    }
  };

  return {
    initialized: false,
    loading: false,
    bootstrap: null,
    sessionId: null,
    sessionTitle: "New session",
    historyOmitted: false,
    workMode: "work",
    pendingMode: null,
    permissionMode: "auto",
    messages: [],
    thinkingEntries: [],
    contextEntries: [],
    contextSkillsCount: null,
    contextEstimated: true,
    mcpServers: [],
    todos: [],
    lastUsage: null,
    recentSessions: [],
    runActive: false,
    cancelling: false,
    compactionPending: false,
    activeRunId: null,
    summaryLine: null,
    markdownMode: "render",
    locale: DEFAULT_LOCALE,
    activityCollapsed: false,
    pendingApproval: null,
    pendingInput: null,
    stagedAttachments: [],
    ultracodeEnabled: false,
    submitMode: "steer",
    queuedPrompt: null,
    streamOwned: false,
    configChangeSessionId: null,
    recoveryBanner: null,
    userName: null,
    nickname: null,
    avatarData: null,
    theme: initialTheme,
    resolvedTheme: initialResolvedTheme,
    fontSize: 14,
    conversationFont: "default",
    reduceMotion: false,
    inspectorOpenPref: null,
    helperReconnecting: false,
    error: null,
    runError: null,
    recentWorkspaces: [],
    restoredDraft: null,

    applyBootstrap: (boot) => {
      set((state) => {
        // A null session id means a local draft that exists only in this
        // window; the helper does not know about it until the first prompt
        // is submitted. Bootstrap refreshes must not reset draft-local state
        // (work mode, title, empty stream) or clobber the in-flight stream
        // of the session being created right now.
        const draftLocal = state.sessionId === null;
        return {
          bootstrap: boot,
          ...(draftLocal
            ? {}
            : {
                workMode: boot.work_mode,
                pendingMode: boot.pending_mode,
                permissionMode: boot.permission_mode,
              }),
          runActive: boot.run_active,
          activeRunId: boot.active_run_id,
          helperReconnecting: false,
          error: null,
          ...(boot.session &&
          (boot.session.id !== state.sessionId || !state.runActive)
            ? applySessionDto(boot.session)
            : boot.session === null && !draftLocal
              ? applySessionDto(null)
              : {}),
        };
      });
      ensureRunStatePoll();
    },

    reconnectHelper: async () => {
      if (reconnectInFlight) return;
      reconnectInFlight = true;
      set({ helperReconnecting: true });
      try {
        for (let attempt = 0; attempt < 3; attempt += 1) {
          if (attempt > 0) {
            await new Promise((resolve) => setTimeout(resolve, 300 * attempt));
          }
          const [bootRes, listRes] = await Promise.all([
            commands.getBootstrapState(),
            commands.listSessions(1, null, null),
          ]);
          if (bootRes.status === "ok") {
            get().applyBootstrap(bootRes.data);
            if (listRes.status === "ok") {
              set({ recentSessions: listRes.data.items });
            }
            return;
          }
          if (!DISCONNECT_CODES.has(bootRes.error.code)) {
            set({ error: bootRes.error, helperReconnecting: false });
            return;
          }
        }
      } catch (err) {
        set({ error: normalizeError(err) });
      } finally {
        reconnectInFlight = false;
      }
    },

    setThinkingEffort: async (effort, ultracode = false) => {
      try {
        const res = await commands.setThinkingEffort(effort);
        if (res.status === "ok") {
          set({ ultracodeEnabled: ultracode });
          get().applyBootstrap(res.data);
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    selectProfile: async (profile) => {
      try {
        const res = await commands.selectProfile(profile);
        if (res.status === "ok") {
          get().applyBootstrap(res.data);
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    setSubmitMode: (mode) => set({ submitMode: mode }),

    clearQueuedPrompt: () => set({ queuedPrompt: null }),

    refreshBootstrap: async () => {
      try {
        const res = await commands.getBootstrapState();
        if (res.status === "ok") {
          get().applyBootstrap(res.data);
        } else {
          reportError(res.error);
        }
      } catch (err) {
        reportError(normalizeError(err));
      }
    },

    syncRunState: async () => {
      try {
        const res = await commands.getRunState();
        if (res.status !== "ok") {
          if (DISCONNECT_CODES.has(res.error.code)) {
            reportError(res.error);
          }
          return;
        }
        const wasActive = get().runActive;
        set({
          runActive: res.data.active_run,
          workMode: res.data.current,
          pendingMode: res.data.pending ?? null,
          compactionPending: res.data.compaction_pending,
          helperReconnecting: false,
          // A polled run (owned by another client or adopted after a
          // disconnect) has no local event stream, so the terminal frame that
          // normally settles these never arrives — settle them as soon as the
          // helper reports the run inactive.
          ...(res.data.active_run
            ? {}
            : { cancelling: false, pendingApproval: null, pendingInput: null }),
        });
        if (wasActive && !res.data.active_run) {
          stopRunStatePoll();
          await get().refreshBootstrap();
          await get().refreshSessions(1);
        }
      } catch {
        // Helper unreachable: leave the last known state untouched.
      }
    },

    initApp: async () => {
      set({ loading: true });
      try {
        const [bootRes, listRes, nameRes, prefsRes] = await Promise.all([
          commands.getBootstrapState(),
          commands.listSessions(1, null, null),
          commands.getUserName(),
          commands.getDesktopPrefs(),
        ]);
        const prefs = prefsRes.status === "ok" ? prefsRes.data : null;
        const previewTheme = isBrowserPreview() ? readPreviewThemeParam() : null;
        const nextTheme = previewTheme ?? normalizeThemePref(prefs?.theme);
        const nextResolved = resolveTheme(nextTheme);
        const nextFontSize = normalizeFontSize(prefs?.font_size);
        const nextConvFont = normalizeConversationFont(prefs?.conversation_font);
        const nextReduceMotion = prefs?.reduce_motion ?? false;
        const nextLocale = normalizeLocale(prefs?.locale);
        applyAppearanceToDom({
          theme: nextTheme,
          resolvedTheme: nextResolved,
          fontSize: nextFontSize,
          conversationFont: nextConvFont,
          reduceMotion: nextReduceMotion,
        });
        const updates: Partial<AppState> = {
          initialized: true,
          loading: false,
          userName:
            nameRes.status === "ok" && nameRes.data?.trim()
              ? nameRes.data.trim()
              : null,
          nickname: prefs?.nickname ?? null,
          avatarData: prefs?.avatar_data ?? null,
          theme: nextTheme,
          resolvedTheme: nextResolved,
          fontSize: nextFontSize,
          conversationFont: nextConvFont,
          reduceMotion: nextReduceMotion,
          inspectorOpenPref:
            typeof prefs?.inspector_open === "boolean"
              ? prefs.inspector_open
              : null,
          recentWorkspaces: Array.isArray(prefs?.recent_workspaces)
            ? prefs.recent_workspaces
            : [],
          locale: nextLocale,
          helperReconnecting: false,
        };
        if (typeof document !== "undefined") {
          document.documentElement.lang = nextLocale;
        }
        if (bootRes.status === "ok") {
          updates.bootstrap = bootRes.data;
          updates.workMode = bootRes.data.work_mode;
          updates.pendingMode = bootRes.data.pending_mode;
          updates.permissionMode = bootRes.data.permission_mode;
          updates.runActive = bootRes.data.run_active;
          updates.activeRunId = bootRes.data.active_run_id;
          Object.assign(updates, applySessionDto(bootRes.data.session));
        } else {
          updates.error = bootRes.error;
        }
        if (listRes.status === "ok") {
          updates.recentSessions = listRes.data.items;
        }
        set(updates);
        ensureRunStatePoll();
      } catch (err) {
        set({
          initialized: true,
          loading: false,
          error: normalizeError(err),
        });
      }
    },

    refreshSessions: async (page = 1) => {
      try {
        const res = await commands.listSessions(page, null, null);
        if (res.status === "ok") {
          set({ recentSessions: res.data.items });
        }
      } catch (err) {
        reportError(normalizeError(err));
      }
    },

    archiveSession: async (sessionId) => {
      try {
        const res = await commands.archiveSession(sessionId);
        if (res.status === "ok") {
          await get().refreshSessions(1);
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    unarchiveSession: async (sessionId) => {
      try {
        const res = await commands.unarchiveSession(sessionId);
        if (res.status === "ok") {
          await get().refreshSessions(1);
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    deleteSession: async (sessionId) => {
      try {
        const res = await commands.deleteSession(sessionId);
        if (res.status === "ok") {
          await get().refreshSessions(1);
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    startNewSession: async () => {
      // Lazy creation: the session only exists host-side once the first
      // prompt is submitted (`submit_prompt` with no session id creates it).
      // Until then this is a local draft — abandoning it must leave no trace
      // in the recents list, so no RPC is made here. The draft itself lives
      // in the Composer and is unmounted with the conversation view, so a
      // typed-but-unsent draft disappears with the session switch naturally.
      if (
        get().sessionId === null &&
        get().messages.length === 0 &&
        get().stagedAttachments.length === 0 &&
        !get().runActive
      ) {
        return;
      }
      // Release the helper's prepared handle for the session being left.
      // Without this every session the window ever opened stays tracked in
      // the helper, and archive/delete refuse them all with `session_busy`.
      // Best-effort: a refusal (e.g. `run_active` while the session's run is
      // still live) must never block entering the draft.
      const previousId = get().sessionId;
      if (previousId) {
        void commands.releaseSession(previousId).catch(() => {});
      }
      set({
        ...applySessionDto(null),
        thinkingEntries: [],
        contextEntries: [],
        contextSkillsCount: null,
        contextEstimated: false,
        summaryLine: null,
        pendingApproval: null,
        pendingInput: null,
        stagedAttachments: [],
        queuedPrompt: null,
        streamOwned: false,
        compactionPending: false,
        configChangeSessionId: null,
        recoveryBanner: null,
        error: null,
        runError: null,
        restoredDraft: null,
      });
    },

    stageAttachments: async (paths) => {
      const cleaned = paths.map((p) => p.trim()).filter(Boolean);
      if (cleaned.length === 0) {
        return false;
      }
      try {
        const res = await commands.stageAttachments(cleaned);
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        set((state) => {
          const existingIds = new Set(state.stagedAttachments.map((a) => a.id));
          const merged = [
            ...state.stagedAttachments,
            ...res.data.filter((item) => !existingIds.has(item.id)),
          ];
          return {
            stagedAttachments: merged,
            error: null,
          };
        });
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    stagePastedAttachments: async (items) => {
      if (items.length === 0) {
        return false;
      }
      try {
        const res = await commands.stagePastedAttachments(items);
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        set((state) => {
          const existingIds = new Set(state.stagedAttachments.map((a) => a.id));
          const merged = [
            ...state.stagedAttachments,
            ...res.data.filter((item) => !existingIds.has(item.id)),
          ];
          return {
            stagedAttachments: merged,
            error: null,
          };
        });
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    removeStagedAttachment: (id) => {
      const removed = get().stagedAttachments.find((a) => a.id === id);
      if (removed) {
        // Discarded drafts must not leave pasted clipboard bytes on disk;
        // file-picker attachments are not in the paste registry and are
        // ignored by the desktop cleanup.
        void commands
          .discardStagedAttachments([removed.path])
          .catch(() => {});
      }
      set((state) => ({
        stagedAttachments: state.stagedAttachments.filter((a) => a.id !== id),
      }));
    },

    submitPrompt: async (prompt, attachments = []) => {
      const trimmed = prompt.trim();
      const staged = get().stagedAttachments.map((a) => ({
        token: a.token,
        path: a.path,
      }));
      const mergedAttachments = [
        ...attachments,
        ...staged.filter((s) => !attachments.some((a) => a.token === s.token)),
      ];
      if (!trimmed && mergedAttachments.length === 0) {
        return false;
      }
      if (get().runActive && get().submitMode === "queue") {
        set({
          queuedPrompt: { prompt: trimmed, attachments: mergedAttachments },
          stagedAttachments: [],
        });
        return true;
      }
      const channel = createEventChannel();
      const targetSessionId = get().sessionId;
      // Insert the user bubble BEFORE awaiting the helper. The helper spawns
      // the runtime before answering the streaming RPC, so the first
      // model.text_delta can otherwise arrive ahead of the user bubble and
      // leave the reply visually above the question. Removing the bubble on
      // failure keeps the stream honest when nothing was actually sent.
      const optimisticId = `user:pending:${Date.now()}`;
      const optimisticUser: DesktopMessage = {
        id: optimisticId,
        role: "user",
        label: "You",
        text: sanitizeDisplayText(trimmed),
        streaming: false,
        truncated: false,
        mediaRefs: [],
        hadAttachments: mergedAttachments.length > 0,
      };
      set((state) => ({
        error: null,
        messages: trimMessages([...state.messages, optimisticUser]),
      }));
      try {
        const res = await commands.submitPrompt(
          trimmed,
          mergedAttachments,
          targetSessionId,
          targetSessionId === null,
          channel
        );
        if (res.status !== "ok") {
          set((state) => ({
            messages: state.messages.filter((m) => m.id !== optimisticId),
          }));
          reportError(res.error);
          return false;
        }
        const recoveryParts: string[] = [];
        if ((res.data.recovered_runs ?? 0) > 0) {
          recoveryParts.push(`${res.data.recovered_runs} interrupted run(s)`);
        }
        if ((res.data.recovered_tools ?? 0) > 0) {
          recoveryParts.push(`${res.data.recovered_tools} closed tool call(s)`);
        }
        // A "steered" submission attaches to a run this window may not own:
        // keep streamOwned untouched there so a foreign run keeps polling.
        const steered = res.data.action === "steered";
        const finalLabel = steered ? "Steer" : "You";
        const finalId = `user:${res.data.run_id}:${Date.now()}`;
        const createdSession = targetSessionId === null && !steered;
        if (createdSession) {
          // The helper created the session with its current config mode —
          // `session.created` / `run.started` envelopes carry the authoritative
          // `work_mode`; do not snapshot the pending (not yet effective) mode.
          set({ pendingMode: null });
        }
        set((state) => ({
          sessionId: res.data.session_id || state.sessionId,
          activeRunId: res.data.run_id,
          runActive: true,
          streamOwned: steered ? state.streamOwned : true,
          cancelling: false,
          stagedAttachments: [],
          error: null,
          summaryLine: steered ? state.summaryLine : null,
          recoveryBanner:
            recoveryParts.length > 0
              ? `Recovered ${recoveryParts.join(", ")}.`
              : state.recoveryBanner,
          messages: state.messages.map((m) =>
            m.id === optimisticId ? { ...m, id: finalId, label: finalLabel } : m
          ),
        }));
        ensureRunStatePoll();
        if (createdSession) {
          void get().refreshSessions(1);
        }
        return true;
      } catch (err) {
        set((state) => ({
          messages: state.messages.filter((m) => m.id !== optimisticId),
        }));
        reportError(normalizeError(err));
        return false;
      }
    },

    cancelActiveRun: async () => {
      set({ cancelling: true });
      try {
        // Pass the active run id so the helper can cancel a detached run
        // (its owning connection dropped, review A-01/D-107): without it the
        // empty-form `cancel_run` only matches runs this connection owns,
        // and the Stop button is a no-op against an orphan.
        const runId = get().activeRunId;
        const res = await commands.cancelRun(runId);
        if (res.status === "ok") {
          if (!res.data) {
            set({ cancelling: false, runActive: false, streamOwned: false });
          }
        } else {
          set({ cancelling: false, error: res.error });
        }
      } catch (err) {
        set({ cancelling: false, error: normalizeError(err) });
      }
    },

    compactCurrentSession: async () => {
      const channel = createEventChannel();
      try {
        const res = await commands.compactSession(channel);
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        const queued = res.data.action === "compaction_queued";
        set({
          activeRunId: res.data.run_id || null,
          runActive: !queued || get().runActive,
          streamOwned: !queued || get().streamOwned,
          compactionPending: queued,
          error: null,
        });
        if (!queued) {
          stopRunStatePoll();
        }
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    replyApproval: async (approved) => {
      const pending = get().pendingApproval;
      if (!pending) {
        return false;
      }
      try {
        const res = await commands.replyApproval(
          pending.approval_id,
          pending.call_id,
          approved
        );
        set({ pendingApproval: null });
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        return true;
      } catch (err) {
        set({ pendingApproval: null, error: normalizeError(err) });
        return false;
      }
    },

    replyInput: async (answer) => {
      const pending = get().pendingInput;
      if (!pending) {
        return false;
      }
      const trimmed = answer.trim();
      if (!trimmed) {
        return false;
      }
      try {
        const res = await commands.replyInput(pending.input_id, trimmed);
        set({ pendingInput: null });
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        return true;
      } catch (err) {
        set({ pendingInput: null, error: normalizeError(err) });
        return false;
      }
    },

    setWorkMode: async (mode) => {
      try {
        const res = await commands.setWorkMode(mode);
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        set((state) => ({
          workMode: res.data.current,
          pendingMode: res.data.pending,
          pendingApproval: res.data.active_run ? null : state.pendingApproval,
          error: null,
        }));
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    cycleWorkMode: async () => {
      const order: WorkModeDto[] = ["work", "code", "plan", "build"];
      const current = get().pendingMode ?? get().workMode;
      const next = order[(order.indexOf(current) + 1) % order.length];
      return get().setWorkMode(next);
    },

    setPermissionMode: async (permissions) => {
      try {
        const res = await commands.setPermissionMode(permissions);
        if (res.status !== "ok") {
          reportError(res.error);
          return false;
        }
        set({ permissionMode: res.data, error: null });
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    resumeSession: async (sessionId, acceptConfigChange = false) => {
      const previousId = get().sessionId;
      try {
        const res = await commands.resumeSession(sessionId, acceptConfigChange);
        if (res.status !== "ok") {
          if (res.error.code === "config_change_requires_confirmation") {
            set({ configChangeSessionId: sessionId });
            return "needs_confirm";
          }
          set({ error: res.error, configChangeSessionId: null });
          return "error";
        }
        // The switch succeeded: release the session being left so it stops
        // counting as tracked in the helper (see startNewSession). The helper
        // refuses with `run_active` if its run is still live, which is the
        // correct outcome — a live session must stay tracked.
        if (previousId && previousId !== sessionId) {
          void commands.releaseSession(previousId).catch(() => {});
        }
        const boot = res.data.bootstrap;
        const recoveryParts: string[] = [];
        if (res.data.recovered_runs > 0) {
          recoveryParts.push(`${res.data.recovered_runs} interrupted run(s)`);
        }
        if (res.data.recovered_tools > 0) {
          recoveryParts.push(`${res.data.recovered_tools} closed tool call(s)`);
        }
        set({
          bootstrap: boot,
          workMode: boot.work_mode,
          pendingMode: boot.pending_mode,
          permissionMode: boot.permission_mode,
          runActive: boot.run_active,
          activeRunId: boot.active_run_id,
          ...applySessionDto(boot.session),
          thinkingEntries: [],
          contextEntries: [],
          contextSkillsCount: null,
          contextEstimated: false,
          summaryLine: null,
          // A run left behind by a dropped connection can still be waiting on
          // an approval or input. Resume adopts it and replays that pending
          // interaction (D-107), so surface it instead of dropping the card.
          pendingApproval: boot.pending_approval ?? null,
          pendingInput: boot.pending_input ?? null,
          queuedPrompt: null,
          streamOwned: false,
          compactionPending: false,
          configChangeSessionId: null,
          recoveryBanner:
            recoveryParts.length > 0
              ? `Recovered ${recoveryParts.join(", ")}.`
              : null,
          error: null,
          runError: null,
        });
        await get().refreshSessions(1);
        return "ok";
      } catch (err) {
        reportError(normalizeError(err)); set({ configChangeSessionId: null });
        return "error";
      }
    },

    forkSessionAt: async (sessionId, ordinal) => {
      try {
        const res = await commands.forkSessionAt(sessionId, ordinal);
        if (res.status !== "ok") {
          set({ error: res.error });
          return false;
        }
        // The helper already released the source and bound this connection to
        // the fork; adopt the returned bootstrap exactly like a resume.
        const boot = res.data.bootstrap;
        set({
          bootstrap: boot,
          workMode: boot.work_mode,
          pendingMode: boot.pending_mode,
          permissionMode: boot.permission_mode,
          runActive: boot.run_active,
          activeRunId: boot.active_run_id,
          ...applySessionDto(boot.session),
          thinkingEntries: [],
          contextEntries: [],
          contextSkillsCount: null,
          contextEstimated: false,
          summaryLine: null,
          pendingApproval: null,
          pendingInput: null,
          queuedPrompt: null,
          streamOwned: false,
          compactionPending: false,
          configChangeSessionId: null,
          recoveryBanner: null,
          // Drop any older one-shot seed; the caller installs the edited
          // message's text once the fork is open.
          restoredDraft: null,
          error: null,
          runError: null,
        });
        await get().refreshSessions(1);
        return true;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    clearConfigChangePrompt: () => set({ configChangeSessionId: null }),

    setMarkdownMode: (mode) => set({ markdownMode: mode }),

    toggleMarkdownMode: () =>
      set((state) => ({
        markdownMode: state.markdownMode === "render" ? "source" : "render",
      })),

    toggleActivityCollapsed: () =>
      set((state) => ({ activityCollapsed: !state.activityCollapsed })),

    setLocale: (locale) => {
      if (typeof document !== "undefined") {
        document.documentElement.lang = locale;
      }
      set({ locale });
      persistPrefs({ locale });
    },

    setNickname: async (nickname) => {
      try {
        const res = await commands.setNickname(nickname);
        if (res.status === "ok") {
          set({ nickname: res.data.nickname });
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    setAvatar: async (sourcePath) => {
      try {
        const res = await commands.setAvatar(sourcePath);
        if (res.status === "ok") {
          set({ avatarData: res.data.avatar_data });
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    switchWorkspace: async (path) => {
      try {
        const res = await commands.setWorkspace(path);
        if (res.status === "ok") {
          get().applyBootstrap(res.data);
          // Keep the local recents in sync without waiting for a restart:
          // the helper prepends on every successful switch, so mirror that
          // ordering here.
          set((state) => {
            const key = res.data.workspace.replace(/\/+$/, "");
            return {
              recentWorkspaces: [
                res.data.workspace,
                ...state.recentWorkspaces.filter(
                  (w) => w.replace(/\/+$/, "") !== key
                ),
              ].slice(0, 12),
            };
          });
          return true;
        }
        set({ error: res.error });
        return false;
      } catch (err) {
        reportError(normalizeError(err));
        return false;
      }
    },

    removeRecentWorkspace: (path) => {
      const key = path.replace(/\/+$/, "");
      const next = get().recentWorkspaces.filter(
        (w) => w.replace(/\/+$/, "") !== key
      );
      set({ recentWorkspaces: next });
      persistPrefs({ recent_workspaces: next });
    },

    setTheme: async (theme) => {
      const state = get();
      const resolvedTheme = resolveTheme(theme);
      applyAppearanceToDom({
        theme,
        resolvedTheme,
        fontSize: state.fontSize,
        conversationFont: state.conversationFont,
        reduceMotion: state.reduceMotion,
      });
      set({ theme, resolvedTheme });
      persistPrefs({ theme });
    },

    setFontSize: async (fontSize) => {
      const state = get();
      applyAppearanceToDom({
        theme: state.theme,
        resolvedTheme: state.resolvedTheme,
        fontSize,
        conversationFont: state.conversationFont,
        reduceMotion: state.reduceMotion,
      });
      set({ fontSize });
      persistPrefs({ font_size: fontSize });
    },

    setConversationFont: async (conversationFont) => {
      const state = get();
      applyAppearanceToDom({
        theme: state.theme,
        resolvedTheme: state.resolvedTheme,
        fontSize: state.fontSize,
        conversationFont,
        reduceMotion: state.reduceMotion,
      });
      set({ conversationFont });
      persistPrefs({ conversation_font: conversationFont });
    },

    setReduceMotion: async (reduceMotion) => {
      const state = get();
      applyAppearanceToDom({
        theme: state.theme,
        resolvedTheme: state.resolvedTheme,
        fontSize: state.fontSize,
        conversationFont: state.conversationFont,
        reduceMotion,
      });
      set({ reduceMotion });
      persistPrefs({ reduce_motion: reduceMotion });
    },

    setInspectorOpenPref: async (inspectorOpen) => {
      set({ inspectorOpenPref: inspectorOpen });
      persistPrefs({ inspector_open: inspectorOpen });
    },

    applySystemThemeChange: () => {
      const state = get();
      if (state.theme !== "system") return;
      if (isBrowserPreview() && readPreviewThemeParam() !== null) return;
      const resolvedTheme = getSystemTheme();
      if (resolvedTheme === state.resolvedTheme) return;
      applyAppearanceToDom({
        theme: state.theme,
        resolvedTheme,
        fontSize: state.fontSize,
        conversationFont: state.conversationFont,
        reduceMotion: state.reduceMotion,
      });
      set({ resolvedTheme });
    },

    clearError: () => set({ error: null }),

    clearRunError: () => set({ runError: null }),

    setRestoredDraft: (text, attachmentsDropped) =>
      set({
        restoredDraft: attachmentsDropped
          ? { text, nonce: Date.now(), attachmentsDropped }
          : { text, nonce: Date.now() },
      }),

    clearRestoredDraft: () => set({ restoredDraft: null }),

    handleStreamEnvelope: (envelope) => {
      set((state) => {
        switch (envelope.kind) {
          case "schema_event":
            return applySchemaEvent(state, envelope.data);
          case "thinking": {
            // Each run streams a snapshot of its own thinking log. Merge by
            // request id instead of replacing so earlier replies keep their
            // reasoning cards when a new turn starts. A card is anchored to
            // the last message present when its request first appeared, so
            // reasoning that only led to a tool call stays above that call.
            const merged = new Map(
              state.thinkingEntries.map((entry) => [entry.request_id, entry])
            );
            const anchorId = state.messages.at(-1)?.id ?? null;
            for (const entry of envelope.data) {
              const prior = merged.get(entry.request_id);
              merged.set(entry.request_id, {
                ...entry,
                text: sanitizeDisplayText(entry.text),
                anchor_id: prior ? prior.anchor_id : anchorId,
              });
            }
            return { thinkingEntries: [...merged.values()] };
          }
          case "context":
            return {
              contextEntries: envelope.data.entries,
              contextSkillsCount: envelope.data.skills_count ?? null,
              contextEstimated: envelope.data.estimated,
            };
          case "mode_state":
            return {
              workMode: envelope.data.current,
              pendingMode: envelope.data.pending ?? null,
            };
          case "approval_needed":
            return {
              pendingApproval: envelope.data,
            };
          case "input_needed":
            return {
              pendingInput: envelope.data,
            };
          case "run_completed": {
            const question = envelope.data.needs_input_question?.trim();
            const summaryText = sanitizeDisplayText(
              question
                ? `${envelope.data.summary_line}\n\n${question}`
                : envelope.data.summary_line
            );
            const settled = state.messages.map((m) =>
              m.streaming ? { ...m, streaming: false } : m
            );
            const withSummary = trimMessages([
              ...settled,
              {
                id: `summary:${state.activeRunId ?? Date.now()}`,
                role: "run_summary",
                label: envelope.data.status.toUpperCase(),
                text: summaryText,
                streaming: false,
                truncated: false,
                mediaRefs: [],
              },
            ]);
            // A cancelled run is not a failure; keep the previous notice but
            // never let cancellation turn into an error card.
            const runFailed =
              envelope.data.status !== "cancelled" && envelope.data.error
                ? {
                    code: envelope.data.error.code,
                    message: sanitizeDisplayText(envelope.data.error.message),
                  }
                : null;
            return {
              messages: withSummary,
              todos: envelope.data.todos,
              summaryLine: summaryText,
              runActive: false,
              streamOwned: false,
              cancelling: false,
              compactionPending: envelope.data.compaction_pending === true,
              pendingApproval: null,
              pendingInput: null,
              runError: runFailed ?? state.runError,
              // The same failure is rendered once, as the run notice.
              error: sameError(state.error, runFailed) ? null : state.error,
            };
          }
          default:
            return {};
        }
      });

      if (envelope.kind === "run_completed") {
        const followUpCompaction = envelope.data.compaction_pending === true;
        const queued = get().queuedPrompt;
        // Fire the compaction that was queued mid-run before replaying a
        // queued prompt, so the prompt lands on the compacted history.
        if (followUpCompaction) {
          setTimeout(() => {
            void get().compactCurrentSession();
          }, 0);
        } else if (queued) {
          set({ queuedPrompt: null });
          setTimeout(() => {
            void get().submitPrompt(queued.prompt, queued.attachments);
          }, 0);
        }
        // Reconcile authoritative session state (title, history, usage) and
        // the session list once the stream settles.
        void get().refreshBootstrap();
        void get().refreshSessions(1);
      }
    },
  };
});
