import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionItemDto_Serialize } from "../bindings";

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

import { SessionBrowserDialog } from "./SessionBrowserDialog";

function row(id: string, archived: boolean): SessionItemDto_Serialize {
  return {
    id,
    workspace: "/workspace/demo",
    work_mode: "work",
    profile: "default",
    title: `Session ${id}`,
    updated_at: 1_760_000_000,
    last_status: null,
    archived_at: archived ? 1_760_000_001 : undefined,
  };
}

function page(items: SessionItemDto_Serialize[]) {
  return { page: 1, page_size: 20, items };
}

describe("SessionBrowserDialog visibility filtering", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("requests the exact archived row class server-side for the archived view", async () => {
    const calls: Record<string, unknown>[] = [];
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "list_sessions") {
        calls.push(args ?? {});
        return page([row("arch-1", true)]);
      }
      if (cmd === "get_desktop_prefs") {
        return { nickname: null, avatar_data: null };
      }
      return null;
    });

    render(
      <SessionBrowserDialog
        open
        activeSessionId={null}
        runActive={false}
        configChangeSessionId={null}
        onClose={() => {}}
        onResume={async () => "ok"}
        onClearConfigChange={() => {}}
      />
    );

    // Default view is active-only: exact filter false, no widening boolean.
    await waitFor(() => {
      expect(calls.length).toBeGreaterThan(0);
    });
    expect(calls[0]).toMatchObject({
      page: 1,
      includeArchived: null,
      archivedFilter: false,
    });
  });

  it("uses the legacy widening path for the all view and exact filter for archived", async () => {
    const calls: Record<string, unknown>[] = [];
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "list_sessions") {
        calls.push(args ?? {});
        return page([row("arch-1", true), row("act-1", false)]);
      }
      return null;
    });

    render(
      <SessionBrowserDialog
        open
        activeSessionId={null}
        runActive={false}
        configChangeSessionId={null}
        onClose={() => {}}
        onResume={async () => "ok"}
        onClearConfigChange={() => {}}
      />
    );

    await waitFor(() => {
      expect(calls.length).toBeGreaterThan(0);
    });

    // Switch to the archived visibility filter and confirm the exact filter
    // goes out on the wire (archivedFilter: true) instead of a mixed page
    // the client used to narrow afterwards (X-04).
    const { fireEvent } = await import("@testing-library/react");
    fireEvent.change(screen.getByLabelText("Filter sessions by archive state"), {
      target: { value: "archived" },
    });
    await waitFor(() => {
      expect(
        calls.some(
          (c) => c.archivedFilter === true && c.includeArchived === null
        )
      ).toBe(true);
    });

    // Switch to "all": widening includeArchived must be true and the exact
    // filter absent — both classes is precisely what the unfiltered view shows.
    fireEvent.change(screen.getByLabelText("Filter sessions by archive state"), {
      target: { value: "all" },
    });
    await waitFor(() => {
      expect(
        calls.some(
          (c) => c.includeArchived === true && c.archivedFilter === null
        )
      ).toBe(true);
    });
  });
});
