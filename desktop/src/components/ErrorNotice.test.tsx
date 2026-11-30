import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { getMessages } from "../lib/i18n";
import { classifyErrorCode, presentError } from "../lib/errorPresentation";
import { ErrorNotice } from "./ErrorNotice";

const messages = getMessages("en-US");

describe("error presentation mapping", () => {
  it("maps provider, runtime and IPC codes to recovery categories", () => {
    expect(classifyErrorCode("rate_limited")).toBe("rate_limit");
    expect(classifyErrorCode("usage_limit_reached")).toBe("rate_limit");
    expect(classifyErrorCode("authentication_error")).toBe("auth");
    expect(classifyErrorCode("needs_auth")).toBe("auth");
    expect(classifyErrorCode("transient_connection")).toBe("network");
    expect(classifyErrorCode("model_timeout")).toBe("network");
    expect(classifyErrorCode("helper_unavailable")).toBe("helper");
    expect(classifyErrorCode("helper_io")).toBe("helper");
    expect(classifyErrorCode("server_error")).toBe("provider");
    expect(classifyErrorCode("model_unavailable")).toBe("provider");
    expect(classifyErrorCode("provider_request_error")).toBe("request");
    expect(classifyErrorCode("context_limit")).toBe("request");
    expect(classifyErrorCode("not_a_real_code")).toBe("unknown");
  });

  it("only retries categories whose recovery is a retry", () => {
    const rate = presentError(
      { code: "rate_limited", message: "provider returned HTTP 429" },
      messages.errors
    );
    expect(rate.action).toBe("retry");
    expect(rate.retryable).toBe(true);
    expect(rate.title).toBe("Usage limit reached");
    expect(rate.description).toContain("Try again after your limit resets");

    const auth = presentError(
      { code: "authentication_error", message: "provider returned HTTP 401" },
      messages.errors
    );
    expect(auth.action).toBe("settings");
    expect(auth.retryable).toBe(false);

    const helper = presentError(
      { code: "helper_disconnected", message: "helper socket closed" },
      messages.errors
    );
    expect(helper.action).toBe("reconnect");

    const request = presentError(
      { code: "provider_request_error", message: "provider returned HTTP 400" },
      messages.errors
    );
    expect(request.action).toBe("none");
    expect(request.retryable).toBe(false);
  });
});

describe("ErrorNotice", () => {
  it("renders the expanded card and retries through the provided path", () => {
    const onRetry = vi.fn();
    render(
      <ErrorNotice
        error={{ code: "rate_limited", message: "provider returned HTTP 429" }}
        variant="card"
        messages={messages}
        onRetry={onRetry}
        onDismiss={vi.fn()}
        testId="run-error-card"
      />
    );

    expect(screen.getByTestId("run-error-card")).toBeTruthy();
    expect(screen.getByText("Usage limit reached")).toBeTruthy();
    expect(
      screen.getByText(/Try again after your limit resets/)
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("renders the inline variant and reveals the raw code and message", () => {
    const onOpenSettings = vi.fn();
    render(
      <ErrorNotice
        error={{
          code: "authentication_error",
          message: "provider returned HTTP 401",
        }}
        variant="inline"
        messages={messages}
        onOpenSettings={onOpenSettings}
        testId="app-error-banner"
      />
    );

    expect(screen.getByTestId("app-error-banner")).toBeTruthy();
    expect(screen.getByText("Authentication failed")).toBeTruthy();
    expect(screen.queryByText(/provider returned HTTP 401/)).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /view details/i }));
    expect(screen.getByText(/authentication_error/)).toBeTruthy();
    expect(screen.getByText(/provider returned HTTP 401/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Open settings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });

  it("falls back to the raw message for unknown codes and offers no retry", () => {
    render(
      <ErrorNotice
        error={{ code: "frobnicator_failed", message: "the widget broke" }}
        variant="card"
        messages={messages}
        onRetry={vi.fn()}
        testId="run-error-card"
      />
    );

    expect(screen.getByText("Something went wrong")).toBeTruthy();
    expect(screen.getByText("the widget broke")).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: "Try again" })
    ).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /view details/i }));
    expect(screen.getByText(/frobnicator_failed/)).toBeTruthy();
  });
});
