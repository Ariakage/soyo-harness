import { isTauri } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Check, Folder, FolderOpen, X } from "lucide-react";
import { useMemo, useState } from "react";
import { getMessages } from "../lib/i18n";
import { useAppStore } from "../store/useAppStore";
import { DialogShell } from "./ui/DialogShell";

export interface WorkspacePickerDialogProps {
  open: boolean;
  onClose: () => void;
}

function dirName(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  return trimmed.split("/").pop() || path;
}

/**
 * Dedicated workspace switcher for the home composer pill. Lists the
 * user-level workspace history persisted by the helper and offers a native
 * directory picker for new entries. The helper scopes the switch to the
 * active session when one is bound, or to the default for new sessions on
 * the home screen — the hint under the list states which one applies.
 */
export function WorkspacePickerDialog({
  open,
  onClose,
}: WorkspacePickerDialogProps) {
  const locale = useAppStore((s) => s.locale);
  const t = getMessages(locale);
  const bootstrap = useAppStore((s) => s.bootstrap);
  const recentWorkspaces = useAppStore((s) => s.recentWorkspaces);
  const recentSessions = useAppStore((s) => s.recentSessions);
  const runActive = useAppStore((s) => s.runActive);
  const hasSession = useAppStore((s) => s.sessionId !== null);
  const switchWorkspace = useAppStore((s) => s.switchWorkspace);
  const removeRecentWorkspace = useAppStore((s) => s.removeRecentWorkspace);
  const [pendingPath, setPendingPath] = useState<string | null>(null);

  const currentWorkspace = bootstrap?.workspace ?? null;

  // Merge the persisted history with workspaces seen on stored sessions so
  // previously used folders show up even before the first recorded switch.
  // `removable` tracks whether the entry is backed by the persisted prefs —
  // session-only entries are informational (their sessions live there) and
  // cannot be forgotten from here.
  const entries = useMemo(() => {
    const ordered: Array<{ path: string; removable: boolean }> = [];
    const push = (path: string | null | undefined, removable: boolean) => {
      if (!path) return;
      const trimmed = path.replace(/\/+$/, "");
      if (!trimmed || trimmed === currentWorkspace?.replace(/\/+$/, "")) return;
      const existing = ordered.find((e) => e.path === trimmed);
      if (existing) {
        existing.removable = existing.removable || removable;
        return;
      }
      ordered.push({ path: trimmed, removable });
    };
    for (const path of recentWorkspaces) push(path, true);
    for (const item of recentSessions) push(item.workspace, false);
    return ordered;
  }, [recentWorkspaces, recentSessions, currentWorkspace]);

  if (!open) return null;

  const handlePick = async (path: string) => {
    if (pendingPath !== null) return;
    setPendingPath(path);
    try {
      const ok = await switchWorkspace(path);
      if (ok) onClose();
    } finally {
      setPendingPath(null);
    }
  };

  const handleBrowse = async () => {
    if (!isTauri() || pendingPath !== null) return;
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        defaultPath: currentWorkspace ?? undefined,
        title: t.workspacePicker.browseTitle,
      });
      const path = Array.isArray(picked) ? picked[0] : picked;
      if (!path) return;
      await handlePick(path);
    } catch {
      // Native dialog unavailable or cancelled; nothing to apply.
    }
  };

  const busy = pendingPath !== null;

  return (
    <DialogShell
      open={open}
      onClose={busy ? undefined : onClose}
      ariaLabel={t.workspacePicker.title}
      testId="workspace-picker-dialog"
      size="sm"
      panelClassName="flex max-h-[70vh] flex-col"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-4 py-3">
        <div className="flex items-center gap-2">
          <FolderOpen
            className="h-4 w-4 text-[var(--accent-text)]"
            strokeWidth={1.75}
          />
          <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
            {t.workspacePicker.title}
          </h2>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label={t.workspacePicker.closeAria}
          className="rounded-[var(--radius-sm)] p-1 text-[var(--text-tertiary)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
        >
          <X className="h-4 w-4" strokeWidth={1.75} />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {currentWorkspace && (
          <div className="mb-3">
            <div className="px-2 py-1 text-[11px] font-medium uppercase tracking-wider text-[var(--text-tertiary)]">
              {t.workspacePicker.currentSection}
            </div>
            <div className="flex items-center gap-3 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--surface-raised)] px-3 py-2">
              <Folder
                className="h-3.5 w-3.5 shrink-0 text-[var(--text-tertiary)]"
                strokeWidth={1.75}
              />
              <div className="min-w-0 flex-1">
                <div className="truncate text-[13px] font-medium text-[var(--text-primary)]">
                  {dirName(currentWorkspace)}
                </div>
                <div className="truncate font-mono text-[11px] text-[var(--text-tertiary)]">
                  {currentWorkspace}
                </div>
              </div>
              <Check
                className="h-4 w-4 shrink-0 text-[var(--accent-text)]"
                strokeWidth={2}
              />
            </div>
          </div>
        )}

        <div className="px-2 py-1 text-[11px] font-medium uppercase tracking-wider text-[var(--text-tertiary)]">
          {t.workspacePicker.recentsSection}
        </div>
        {entries.length === 0 ? (
          <div className="px-2 py-6 text-center text-xs text-[var(--text-tertiary)]">
            {t.workspacePicker.empty}
          </div>
        ) : (
          <ul className="space-y-1">
            {entries.map((entry) => (
              <li
                key={entry.path}
                className="group flex items-center gap-2 rounded-[var(--radius-md)] border border-transparent px-1 py-1 transition-colors hover:bg-[var(--surface-hover)]"
              >
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handlePick(entry.path)}
                  className="flex min-w-0 flex-1 items-center gap-3 rounded-[var(--radius-sm)] px-2 py-1 text-left disabled:opacity-50"
                >
                  <Folder
                    className="h-3.5 w-3.5 shrink-0 text-[var(--text-tertiary)]"
                    strokeWidth={1.75}
                  />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[13px] font-medium text-[var(--text-primary)]">
                      {dirName(entry.path)}
                    </span>
                    <span className="block truncate font-mono text-[11px] text-[var(--text-tertiary)]">
                      {entry.path}
                    </span>
                  </span>
                  {pendingPath === entry.path && (
                    <span className="text-[11px] text-[var(--text-tertiary)]">…</span>
                  )}
                </button>
                {entry.removable && (
                  <button
                    type="button"
                    aria-label={t.workspacePicker.remove}
                    title={t.workspacePicker.remove}
                    onClick={() => removeRecentWorkspace(entry.path)}
                    className="rounded-[var(--radius-sm)] p-1 text-[var(--text-tertiary)] opacity-0 transition-all hover:bg-[var(--surface-raised)] hover:text-[var(--text-primary)] group-hover:opacity-100"
                  >
                    <X className="h-3.5 w-3.5" strokeWidth={1.75} />
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </div>

      <div className="border-t border-[var(--border-subtle)] px-4 py-3">
        <button
          type="button"
          disabled={busy}
          onClick={() => void handleBrowse()}
          className="flex w-full items-center gap-3 rounded-[var(--radius-md)] border border-dashed border-[var(--border)] px-3 py-2 text-left text-[13px] text-[var(--text-secondary)] transition-colors hover:border-[var(--border-strong)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
        >
          <FolderOpen className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
          {t.workspacePicker.openOther}
        </button>
        <p className="mt-2 px-1 text-[11px] leading-relaxed text-[var(--text-tertiary)]">
          {hasSession
            ? runActive
              ? t.workspacePicker.activeSessionHint
              : t.workspacePicker.sessionHint
            : t.workspacePicker.newSessionsHint}
        </p>
      </div>
    </DialogShell>
  );
}
