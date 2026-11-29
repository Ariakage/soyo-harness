import { Archive, ArchiveRestore, Download, Trash2 } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getMessages } from "../lib/i18n";
import { useAppStore } from "../store/useAppStore";

export interface SessionContextMenuState {
  sessionId: string;
  title: string;
  archived: boolean;
  x: number;
  y: number;
}

export interface SessionContextMenuProps {
  menu: SessionContextMenuState | null;
  /** True when the menu's session is the one currently open. */
  isActiveSession: boolean;
  onClose: () => void;
  onArchive: (sessionId: string) => void;
  onRestore: (sessionId: string) => void;
  onExport: (sessionId: string) => void;
  onDelete: (target: { sessionId: string; title: string }) => void;
}

const MENU_WIDTH = 188;
const MENU_ESTIMATED_HEIGHT = 150;

/**
 * Positioned right-click menu for one session entry. Renders into a fixed
 * overlay so it floats above the sidebar scroll container; outside press,
 * Escape and scroll close it. Archive/Delete stay disabled for the active
 * session — the backend refuses those too (`session_busy`), the menu just
 * never presents the dead end.
 */
export function SessionContextMenu({
  menu,
  isActiveSession,
  onClose,
  onArchive,
  onRestore,
  onExport,
  onDelete,
}: SessionContextMenuProps) {
  const locale = useAppStore((s) => s.locale);
  const t = getMessages(locale);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    if (!menu) {
      setPos(null);
      return;
    }
    const width = MENU_WIDTH;
    const height = MENU_ESTIMATED_HEIGHT;
    const left = Math.max(
      8,
      Math.min(menu.x, window.innerWidth - width - 8)
    );
    const top = Math.max(
      8,
      Math.min(menu.y, window.innerHeight - height - 8)
    );
    setPos({ left, top });
  }, [menu]);

  useEffect(() => {
    if (!menu) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    };
    const onDown = (event: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(event.target as Node)) {
        onClose();
      }
    };
    const onScroll = () => onClose();
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [menu, onClose]);

  if (!menu || !pos) return null;

  const itemClass =
    "flex w-full items-center gap-2 rounded-[var(--radius-sm)] px-2.5 py-1.5 text-left text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-[var(--text-secondary)]";
  const iconClass = "h-3.5 w-3.5 text-[var(--text-tertiary)]";

  return (
    <div
      ref={menuRef}
      role="menu"
      aria-label={t.sessionMenu.ariaLabel}
      data-testid="session-context-menu"
      style={{ left: pos.left, top: pos.top, width: MENU_WIDTH }}
      className="soyo-popover-down fixed z-[70] rounded-[var(--radius-lg)] border border-[var(--border)] bg-[var(--surface-overlay)] p-1.5 text-[13px] shadow-[var(--shadow-popover)]"
    >
      {menu.archived ? (
        <button
          type="button"
          role="menuitem"
          className={itemClass}
          onClick={() => {
            onClose();
            onRestore(menu.sessionId);
          }}
        >
          <ArchiveRestore className={iconClass} strokeWidth={1.75} />
          <span>{t.sessionMenu.restore}</span>
        </button>
      ) : (
        <button
          type="button"
          role="menuitem"
          disabled={isActiveSession}
          title={isActiveSession ? t.sessionMenu.activeDisabledHint : undefined}
          className={itemClass}
          onClick={() => {
            onClose();
            onArchive(menu.sessionId);
          }}
        >
          <Archive className={iconClass} strokeWidth={1.75} />
          <span>{t.sessionMenu.archive}</span>
        </button>
      )}
      <button
        type="button"
        role="menuitem"
        className={itemClass}
        onClick={() => {
          onClose();
          onExport(menu.sessionId);
        }}
      >
        <Download className={iconClass} strokeWidth={1.75} />
        <span>{t.sessionMenu.export}</span>
      </button>
      <div className="my-1 h-px bg-[var(--border-subtle)]" />
      <button
        type="button"
        role="menuitem"
        disabled={isActiveSession}
        title={isActiveSession ? t.sessionMenu.activeDisabledHint : undefined}
        className={`${itemClass} text-[var(--danger)] hover:text-[var(--danger)]`}
        onClick={() => {
          const target = { sessionId: menu.sessionId, title: menu.title };
          onClose();
          onDelete(target);
        }}
      >
        <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
        <span>{t.sessionMenu.delete}</span>
      </button>
    </div>
  );
}
