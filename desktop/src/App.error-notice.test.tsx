import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  BootstrapStateDto_Serialize,
  DesktopStreamEnvelope_Deserialize,
  SessionPageDto_Serialize,
} from "./bindings";

const { invokeMock, MockChannel } = vi.hoisted(() => {
  class HoistedChannel<T> {
    id = Math.floor(Math.random() * 100000);
    onmessage: (message: T) => void = () => {};
  }
  return { invokeMock: vi.fn(), MockChannel: HoistedChannel };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  Channel: MockChannel,
  isTauri: () => false,
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: () => Promise.resolve(() => {}),
  }),
}));

vi.mock("@tauri-apps/plugin-updater", () => ({
  check: vi.fn(async () => null),
}));

vi.mock("@streamdown/mermaid", () => ({
  createMermaidPlugin: () => ({
    name: "mermaid",
    type: "diagram",
    language: "mermaid",
    getMermaid: () => ({
      initialize: () => {},
      render: async () => ({ svg: "<svg></svg>" }),
    }),
  }),
}));

import App from "./App";
import { useAppStore } from "./store/useAppStore";

const SESSION_ID = "01930000-0000-7000-8000-000000000001";

function sampleBootstrap(): BootstrapStateDto_Serialize {
  return {
    version: "0.3.0",
    config_ready: true,
    config_path: "/tmp/soyo/config.toml",
    config_error: null,
    workspace: "/workspace/demo",
    selected_profile: "default",
    selected_model: "claude-sonnet-4-5",
    context_window_tokens: 200000,
    thinking_effort: "medium",
    work_mode: "work",
    pending_mode: null,
    permission_mode: "auto",
    sandbox_backend: "seatbelt",
    auto_compact: true,
    auto_compact_trigger_tokens: 160000,
    auto_compact_trigger_percent: 80,
    profiles: [
      {
        name: "default",
        model: "claude-sonnet-4-5",
        protocol: "anthropic",
        context_window_tokens: 200000,
        thinking_effort: "medium",
      },
    ],
    session: {
      id: SESSION_ID,
      title: "Retry the failed run",
      workspace: "/workspace/demo",
      work_mode: "work",
      profile: "default",
      model: "claude-sonnet-4-5",
      messages: [
        {
          id: "restored-user-1",
          role: "user",
          label: "You",
          text: "Please fix the failing test",
          streaming: false,
          truncated: false,
          tool_call_id: null,
          tool_name: null,
          tool_summary: null,
          tool_ok: null,
          media_refs: [],
        },
        {
          id: "restored-assistant-1",
          role: "assistant",
          label: "Assistant",
          text: "Working on it.",
          streaming: false,
          truncated: false,
          tool_call_id: null,
          tool_name: null,
          tool_summary: null,
          tool_ok: null,
          media_refs: [],
        },
      ],
      todos: [],
      history_omitted: false,
      last_usage: null,
    },
    run_active: false,
    active_run_id: null,
    pending_approval: null,
    pending_input: null,
  };
}

function samplePage(): SessionPageDto_Serialize {
  return {
    page: 1,
    page_size: 20,
    items: [
      {
        id: SESSION_ID,
        workspace: "/workspace/demo",
        work_mode: "work",
        profile: "default",
        title: "Retry the failed run",
        updated_at: 1700000000,
        last_status: "failed",
      },
    ],
  };
}

function mockBackend(): void {
  invokeMock.mockImplementation(
    async (cmd: string, _args?: Record<string, unknown>) => {
      if (cmd === "get_bootstrap_state") return sampleBootstrap();
      if (cmd === "list_sessions") return samplePage();
      if (cmd === "get_user_name") return "ariakage";
      if (cmd === "get_desktop_prefs") {
        return { nickname: null, avatar_data: null };
      }
      if (cmd === "submit_prompt") {
        return { action: "started", session_id: SESSION_ID, run_id: "run_retry" };
      }
      return null;
    }
  );
}

describe("desktop error notices", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    mockBackend();
    document.documentElement.dataset.theme = "dark";
    useAppStore.setState({
      initialized: false,
      loading: false,
      bootstrap: null,
      sessionId: null,
      sessionTitle: "New session",
      messages: [],
      runActive: false,
      cancelling: false,
      activeRunId: null,
      summaryLine: null,
      pendingApproval: null,
      pendingInput: null,
      error: null,
      runError: null,
      helperReconnecting: false,
      locale: "en-US",
      theme: "system",
      resolvedTheme: "dark",
      configChangeSessionId: null,
      recoveryBanner: null,
      recentSessions: [],
      todos: [],
      lastUsage: null,
      workMode: "work",
      pendingMode: null,
      permissionMode: "auto",
      queuedPrompt: null,
      submitMode: "steer",
      streamOwned: false,
      compactionPending: false,
      stagedAttachments: [],
    });
  });

  it("retries a failed run through the existing prompt submission path", async () => {
    render(<App />);
    await waitFor(() => {
      expect(useAppStore.getState().messages.length).toBe(2);
    });

    act(() => {
      useAppStore.setState({
        runError: {
          code: "rate_limited",
          message: "provider returned HTTP 429",
        },
      });
    });

    expect(await screen.findByText("Usage limit reached")).toBeTruthy();
    const retry = await screen.findByRole("button", { name: "Try again" });
    fireEvent.click(retry);

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith(
        "submit_prompt",
        expect.objectContaining({ prompt: "Please fix the failing test" })
      );
    });
  });

  it("keeps run failures out of the global banner and records them once", () => {
    const completed: DesktopStreamEnvelope_Deserialize = {
      kind: "run_completed",
      data: {
        status: "failed",
        summary_line: "claude-sonnet-4-5 · failed",
        todos: [],
        error: {
          code: "rate_limited",
          message: "provider returned HTTP 429",
        },
      },
    };

    act(() => {
      useAppStore.getState().handleStreamEnvelope(completed);
    });

    expect(useAppStore.getState().runError?.code).toBe("rate_limited");
    expect(useAppStore.getState().error).toBeNull();
  });

  it("does not turn a cancelled run into an error notice", () => {
    act(() => {
      useAppStore.getState().handleStreamEnvelope({
        kind: "run_completed",
        data: {
          status: "cancelled",
          summary_line: "claude-sonnet-4-5 · cancelled",
          todos: [],
          error: { code: "cancelled", message: "run cancelled" },
        },
      });
    });

    expect(useAppStore.getState().runError).toBeNull();
  });

  it("shows an unknown command failure verbatim in the inline banner", async () => {
    render(<App />);
    await waitFor(() => {
      expect(useAppStore.getState().initialized).toBe(true);
    });

    act(() => {
      useAppStore.setState({
        error: {
          code: "mystery_failure",
          message: "something odd happened",
        },
      });
    });

    expect(screen.getByTestId("app-error-banner")).toBeTruthy();
    expect(screen.getByText("something odd happened")).toBeTruthy();
    expect(screen.queryByTestId("run-error-card")).toBeNull();
  });
});
