import type { DesktopError } from "../bindings";
import type { UiMessages } from "./i18n";

/** Friendly buckets for failures that reach the desktop. */
export type ErrorCategory =
  | "rate_limit"
  | "auth"
  | "network"
  | "helper"
  | "provider"
  | "request"
  | "unknown";

/** What the primary affordance should do, if anything. */
export type ErrorAction = "retry" | "reconnect" | "settings" | "none";

export interface ErrorPresentation {
  category: ErrorCategory;
  title: string;
  description: string;
  action: ErrorAction;
  retryable: boolean;
}

/**
 * Stable provider/runtime codes (`crates/soyo-contract/src/contract.rs`
 * `error_codes` plus the transport adapter's HTTP-derived codes and the
 * desktop IPC codes) grouped by the recovery they support.
 */
const RATE_LIMIT_CODES: ReadonlySet<string> = new Set([
  "rate_limited",
  "rate_limit_exceeded",
  "too_many_requests",
  "usage_limit",
  "usage_limit_reached",
  "limit_reached",
  "quota_exceeded",
  "insufficient_quota",
  "billing_hard_limit_reached",
]);

const AUTH_CODES: ReadonlySet<string> = new Set([
  "authentication_error",
  "needs_auth",
  "unauthorized",
  "invalid_api_key",
  "invalid_credential",
  "invalid_credential_ref",
  "credential_not_found",
  "credential_corrupt",
]);

const NETWORK_CODES: ReadonlySet<string> = new Set([
  "transient_connection",
  "provider_transport_error",
  "model_timeout",
  "model_connect_timeout",
  "network_error",
  "connection_error",
  "connection_reset",
  "dns_error",
  "offline",
  "timeout",
]);

const HELPER_CODES: ReadonlySet<string> = new Set([
  "helper_unavailable",
  "helper_disconnected",
  "helper_io",
  "helper_shutdown",
  "helper_spawn",
  "ipc_error",
]);

const PROVIDER_CODES: ReadonlySet<string> = new Set([
  "server_error",
  "provider_error",
  "model_error",
  "model_unavailable",
  "invalid_model_response",
  "incomplete_model_response",
  "run_task_failed",
]);

/**
 * Failures a plain retry cannot fix: the provider rejected the request
 * itself, or a runtime limit needs a different action (compact, reconfigure).
 */
const REQUEST_CODES: ReadonlySet<string> = new Set([
  "provider_request_error",
  "invalid_config",
  "context_limit",
  "context_budget",
  "output_limit",
  "budget_error",
  "cost_budget_exceeded",
  "goal_budget",
  "history_migration_required",
]);

export function classifyErrorCode(code: string): ErrorCategory {
  const normalized = code.trim().toLowerCase();
  if (RATE_LIMIT_CODES.has(normalized)) return "rate_limit";
  if (AUTH_CODES.has(normalized)) return "auth";
  if (NETWORK_CODES.has(normalized)) return "network";
  if (HELPER_CODES.has(normalized)) return "helper";
  if (PROVIDER_CODES.has(normalized)) return "provider";
  if (REQUEST_CODES.has(normalized)) return "request";
  return "unknown";
}

/**
 * Map a raw desktop error onto localized presentation. The raw code and
 * message always stay available to the caller; unknown codes fall back to
 * showing the message verbatim instead of hiding it.
 */
export function presentError(
  error: DesktopError,
  messages: UiMessages["errors"],
): ErrorPresentation {
  switch (classifyErrorCode(error.code)) {
    case "rate_limit":
      return {
        category: "rate_limit",
        title: messages.rateLimitTitle,
        description: messages.rateLimitDescription,
        action: "retry",
        retryable: true,
      };
    case "auth":
      return {
        category: "auth",
        title: messages.authTitle,
        description: messages.authDescription,
        action: "settings",
        retryable: false,
      };
    case "network":
      return {
        category: "network",
        title: messages.networkTitle,
        description: messages.networkDescription,
        action: "retry",
        retryable: true,
      };
    case "helper":
      return {
        category: "helper",
        title: messages.helperTitle,
        description: messages.helperDescription,
        action: "reconnect",
        retryable: true,
      };
    case "provider":
      return {
        category: "provider",
        title: messages.providerTitle,
        description: messages.providerDescription,
        action: "retry",
        retryable: true,
      };
    case "request":
      return {
        category: "request",
        title: messages.requestTitle,
        description: messages.requestDescription,
        action: "none",
        retryable: false,
      };
    default:
      return {
        category: "unknown",
        title: messages.unknownTitle,
        description: error.message,
        action: "none",
        retryable: false,
      };
  }
}

export function sameError(
  a: DesktopError | null | undefined,
  b: DesktopError | null | undefined,
): boolean {
  if (!a || !b) return false;
  return a.code === b.code && a.message === b.message;
}
