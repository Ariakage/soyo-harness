import {
  AlarmClock,
  ChevronRight,
  CircleAlert,
  KeyRound,
  ServerOff,
  TriangleAlert,
  WifiOff,
  X,
} from "lucide-react";
import { useEffect, useState } from "react";
import type { DesktopError } from "../bindings";
import type { UiMessages } from "../lib/i18n";
import { presentError, type ErrorCategory } from "../lib/errorPresentation";
import { Button } from "./ui/Button";

export type ErrorNoticeVariant = "card" | "inline";

export interface ErrorNoticeProps {
  error: DesktopError;
  variant: ErrorNoticeVariant;
  messages: UiMessages;
  /** Retry the failed request through the app's existing retry path. */
  onRetry?: () => void;
  /** Reconnect the background helper. */
  onReconnect?: () => void;
  /** Open the settings surface that owns provider credentials. */
  onOpenSettings?: () => void;
  onDismiss?: () => void;
  testId?: string;
  className?: string;
}

const CATEGORY_ICONS: Record<ErrorCategory, typeof AlarmClock> = {
  rate_limit: AlarmClock,
  auth: KeyRound,
  network: WifiOff,
  helper: ServerOff,
  provider: TriangleAlert,
  request: CircleAlert,
  unknown: CircleAlert,
};

export function ErrorNotice({
  error,
  variant,
  messages,
  onRetry,
  onReconnect,
  onOpenSettings,
  onDismiss,
  testId,
  className = "",
}: ErrorNoticeProps) {
  const [showDetails, setShowDetails] = useState(false);
  const presentation = presentError(error, messages.errors);
  const Icon = CATEGORY_ICONS[presentation.category];

  // A different failure is a different notice: collapse stale details.
  useEffect(() => {
    setShowDetails(false);
  }, [error.code, error.message]);

  const action =
    presentation.action === "retry"
      ? onRetry
        ? { label: messages.errors.retry, run: onRetry }
        : null
      : presentation.action === "reconnect"
        ? onReconnect
          ? { label: messages.errors.reconnect, run: onReconnect }
          : null
        : presentation.action === "settings"
          ? onOpenSettings
            ? { label: messages.errors.openSettings, run: onOpenSettings }
            : null
          : null;

  const details = (
    <div
      data-testid={testId ? `${testId}-details` : undefined}
      className="mt-2 rounded-[var(--radius-sm)] border border-[var(--border-subtle)] bg-[var(--surface-app)] px-2.5 py-2 font-mono text-[11px] leading-4 text-[var(--text-tertiary)]"
    >
      <div className="text-[var(--text-secondary)]">
        {messages.errors.errorCode}: {error.code}
      </div>
      {error.message && <div className="mt-1 break-words">{error.message}</div>}
    </div>
  );

  const detailsToggle = (
    <button
      type="button"
      onClick={() => setShowDetails((open) => !open)}
      aria-expanded={showDetails}
      className="inline-flex items-center gap-1 text-[12px] font-medium text-[var(--text-primary)] transition-colors hover:text-[var(--text-secondary)]"
    >
      {showDetails ? messages.errors.hideDetails : messages.errors.viewDetails}
      <ChevronRight
        className={`h-3.5 w-3.5 transition-transform duration-150 ${
          showDetails ? "rotate-90" : ""
        }`}
        strokeWidth={1.75}
      />
    </button>
  );

  const dismiss = onDismiss ? (
    <button
      type="button"
      onClick={onDismiss}
      aria-label={messages.a11y.dismissError}
      className="shrink-0 rounded p-1 text-[var(--text-tertiary)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
    >
      <X className="h-3.5 w-3.5" strokeWidth={1.75} />
    </button>
  ) : null;

  if (variant === "inline") {
    return (
      <div
        role="alert"
        data-testid={testId}
        className={`flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--border-subtle)] bg-[var(--surface-raised)] px-3 py-2 ${className}`.trim()}
      >
        <Icon
          className="mt-0.5 h-4 w-4 shrink-0 text-[var(--danger)]"
          strokeWidth={1.75}
        />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="text-[12px] font-semibold text-[var(--text-primary)]">
              {presentation.title}
            </span>
            {detailsToggle}
          </div>
          {presentation.category === "unknown" && (
            <p className="mt-0.5 break-words text-[12px] leading-5 text-[var(--text-tertiary)]">
              {presentation.description}
            </p>
          )}
          {showDetails && details}
        </div>
        {action && (
          <Button variant="secondary" size="sm" onClick={action.run}>
            {action.label}
          </Button>
        )}
        {dismiss}
      </div>
    );
  }

  return (
    <div
      role="alert"
      data-testid={testId}
      className={`flex items-start gap-3 rounded-[var(--radius-lg)] border border-[var(--border-subtle)] bg-[var(--surface-raised)] px-4 py-3.5 ${className}`.trim()}
    >
      <Icon
        className="mt-0.5 h-[18px] w-[18px] shrink-0 text-[var(--danger)]"
        strokeWidth={1.75}
      />
      <div className="min-w-0 flex-1">
        <p className="text-[13px] font-semibold text-[var(--text-primary)]">
          {presentation.title}
        </p>
        <p className="mt-1 break-words text-[12px] leading-5 text-[var(--text-secondary)]">
          {presentation.description}
        </p>
        {showDetails && details}
        <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2">
          {detailsToggle}
          {action && (
            <Button variant="primary" size="sm" onClick={action.run}>
              {action.label}
            </Button>
          )}
        </div>
      </div>
      {dismiss}
    </div>
  );
}
