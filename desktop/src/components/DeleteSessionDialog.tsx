import { Trash2 } from "lucide-react";
import { useState } from "react";
import { getMessages } from "../lib/i18n";
import { useAppStore } from "../store/useAppStore";
import { SquaresLoader } from "./SquaresLoader";
import { Button } from "./ui/Button";
import { DialogShell } from "./ui/DialogShell";

export interface DeleteSessionTarget {
  sessionId: string;
  title: string;
}

export interface DeleteSessionDialogProps {
  target: DeleteSessionTarget | null;
  onCancel: () => void;
  onConfirm: (sessionId: string) => Promise<boolean>;
}

/**
 * One-shot destructive confirmation for `delete_session`. Deletion is
 * irreversible (the backend hard-deletes every dependent row in a single
 * transaction), so unlike archive this never collapses into the context
 * menu's click path — the dialog restates the session title and requires an
 * explicit destructive press.
 */
export function DeleteSessionDialog({
  target,
  onCancel,
  onConfirm,
}: DeleteSessionDialogProps) {
  const locale = useAppStore((s) => s.locale);
  const t = getMessages(locale);
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  if (!target) return null;

  const handleConfirm = async () => {
    setBusy(true);
    setErrorMsg(null);
    const ok = await onConfirm(target.sessionId);
    setBusy(false);
    if (!ok) {
      setErrorMsg(t.sessionMenu.deleteFailed);
    }
  };

  return (
    <DialogShell
      open={target !== null}
      onClose={busy ? undefined : onCancel}
      ariaLabel={t.sessionMenu.deleteConfirmTitle}
      testId="delete-session-dialog"
      size="sm"
    >
      <div className="flex items-center gap-2 border-b border-[var(--border-subtle)] px-4 py-3">
        <Trash2 className="h-4 w-4 text-[var(--danger)]" strokeWidth={1.75} />
        <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">
          {t.sessionMenu.deleteConfirmTitle}
        </h2>
      </div>

      <div className="space-y-3 px-4 py-4 text-[13px]">
        <p className="text-[var(--text-secondary)]">
          {t.sessionMenu.deleteConfirmBody}
        </p>
        <div className="rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--surface-raised)] px-3 py-2">
          <div className="truncate font-medium text-[var(--text-primary)]">
            {target.title}
          </div>
          <div className="truncate font-mono text-[11px] text-[var(--text-tertiary)]">
            {target.sessionId}
          </div>
        </div>
        <p className="text-[12px] text-[var(--danger)]">
          {t.sessionMenu.deleteConfirmWarning}
        </p>
        {errorMsg && (
          <div className="rounded-[var(--radius-md)] border border-[var(--danger)] bg-[var(--danger-surface)] px-3 py-2 text-[12px] text-[var(--danger)]">
            {errorMsg}
          </div>
        )}
      </div>

      <div className="flex justify-end gap-2 border-t border-[var(--border-subtle)] px-4 py-3 text-xs">
        <Button variant="secondary" size="sm" disabled={busy} onClick={onCancel}>
          {t.sessionMenu.cancel}
        </Button>
        <Button
          variant="danger"
          size="sm"
          disabled={busy}
          onClick={() => void handleConfirm()}
        >
          {busy && <SquaresLoader size={12} />}
          {busy ? t.sessionMenu.deleting : t.sessionMenu.deleteConfirmButton}
        </Button>
      </div>
    </DialogShell>
  );
}
