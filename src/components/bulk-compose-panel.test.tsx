// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BulkComposePanel } from "./bulk-compose-panel";
import { SidebarProvider } from "./ui/sidebar";
import { SYSTEM_COMPOSE_DEFAULTS } from "./compose-defaults-settings";
import type { Account, BulkSendPreset, Compose } from "@/lib/types";

const mockCall = vi.fn();

vi.mock("@/lib/api", () => ({
  call: (...args: unknown[]) => mockCall(...args),
  native: false,
  isDemo: () => false,
  publicPreview: false,
}));

vi.mock("@/lib/theme", () => ({
  useTheme: () => ({ dark: false, appearance: "light", palette: "default" }),
}));

vi.mock("@/hooks/use-ai-preference", () => ({
  useAiEnabled: () => false,
}));

vi.mock("./rich-editor", () => ({
  RichEditor: ({
    body,
    onChange,
  }: {
    body: string;
    onChange: (b: string, h: string) => void;
  }) => (
    <textarea
      aria-label="MockRichEditor"
      value={body}
      onChange={(e) => onChange(e.target.value, `<p>${e.target.value}</p>`)}
    />
  ),
}));

const testAccount: Account = {
  id: "acc-1",
  name: "Russo",
  email: "russo@winpax.cn",
  provider: "custom",
  protocol: "imap",
  incomingHost: "imap.example.com",
  incomingPort: 993,
  incomingTls: "tls",
  smtpHost: "smtp.example.com",
  smtpPort: 465,
  smtpTls: "tls",
  username: "russo@winpax.cn",
  smtpUsername: "",
  auth: "password",
  oauthClientId: "",
  enabled: true,
  lastSync: null,
  error: null,
};

const defaultPreset: BulkSendPreset = {
  id: "preset-1",
  name: "Europe Agents",
  accountId: "acc-1",
  globalCc: "ops@winpax.cn",
  isDefault: true,
  updatedAt: "2026-12-25T00:00:00Z",
  groups: [
    {
      id: "g-1",
      name: "Poland",
      to: "pl1@example.com, pl2@example.com",
      cc: "",
    },
    {
      id: "g-2",
      name: "Turkey",
      to: "tr@example.com",
      cc: "mgr-tr@example.com",
    },
  ],
};

let root: Root;
let host: HTMLDivElement;

async function flush(ticks = 6) {
  for (let i = 0; i < ticks; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function waitFor(predicate: () => boolean, timeoutMs = 6000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    if (predicate()) return;
    await act(async () => {
      await new Promise((r) => setTimeout(r, 25));
    });
  }
  throw new Error("Timed out waiting for condition");
}

function findButton(
  label: string,
  root: ParentNode = document,
): HTMLButtonElement | undefined {
  return [...root.querySelectorAll("button")].find(
    (b) =>
      b.textContent?.trim() === label || b.getAttribute("aria-label") === label,
  );
}

async function clickButton(label: string, root: ParentNode = document) {
  await waitFor(() => !!findButton(label, root));
  const btn = findButton(label, root)!;
  await act(async () => {
    btn.click();
  });
  await flush(4);
}

async function setValue(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const proto =
    el.tagName === "TEXTAREA"
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  await act(async () => {
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await flush(2);
}

async function renderPanel(onSent = vi.fn()) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root.render(
      <SidebarProvider>
        <BulkComposePanel
          accounts={[testAccount]}
          defaultAccountId="acc-1"
          composeDefaults={SYSTEM_COMPOSE_DEFAULTS}
          englishQuoteHeader={false}
          onSent={onSent}
          onOpenAccountDialog={vi.fn()}
        />
      </SidebarProvider>,
    );
  });
  await flush(8);
  return onSent;
}

describe("BulkComposePanel", () => {
  beforeEach(() => {
    (globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
    mockCall.mockReset();
    document.body.innerHTML = "";
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: false,
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });
  });

  afterEach(async () => {
    if (root) {
      await act(async () => {
        root.unmount();
      });
    }
    host?.remove();
  });

  it("auto-loads the default preset on mount", async () => {
    mockCall.mockImplementation(async (cmd: string) => {
      if (cmd === "get_bulk_send_presets") return [defaultPreset];
      if (cmd === "contact_suggestions") return [];
      if (cmd === "mail_signature")
        return {
          enabled: false,
          useHtml: false,
          text: "",
          fileName: "",
          fileText: "",
          fileHtml: "",
        };
      return null;
    });

    await renderPanel();

    await waitFor(() => host.textContent!.includes("Poland"));
    expect(host.textContent).toContain("Turkey");
    expect(host.textContent).toContain("已识别 2 组 · 共 3 个收件人");
    expect(host.textContent).toContain("pl1@example.com");
    expect(host.textContent).toContain("tr@example.com");
  });

  it("parses pasted Excel HTML cells into separate groups and saves a new preset", async () => {
    mockCall.mockImplementation(async (cmd: string) => {
      if (cmd === "get_bulk_send_presets") return [];
      if (cmd === "contact_suggestions") return [];
      if (cmd === "mail_signature")
        return {
          enabled: false,
          useHtml: false,
          text: "",
          fileName: "",
          fileText: "",
          fileHtml: "",
        };
      if (cmd === "save_bulk_send_presets") return undefined;
      return null;
    });

    await renderPanel();

    const pasteBox = host.querySelector<HTMLTextAreaElement>("textarea")!;
    expect(pasteBox).toBeTruthy();

    await act(async () => {
      const pasteEvent = new Event("paste", {
        bubbles: true,
        cancelable: true,
      }) as ClipboardEvent;
      Object.defineProperty(pasteEvent, "clipboardData", {
        value: {
          getData: (type: string) =>
            type === "text/html"
              ? "<table><tr><td>a@one.com<br>b@one.com</td></tr><tr><td>c@two.com</td></tr></table>"
              : '"a@one.com\nb@one.com"\nc@two.com',
        },
      });
      pasteBox.dispatchEvent(pasteEvent);
    });
    await flush(6);

    expect(host.textContent).toContain("已识别 2 组 · 共 3 个收件人");
    expect(host.textContent).toContain("a@one.com");
    expect(host.textContent).toContain("b@one.com");
    expect(host.textContent).toContain("c@two.com");

    await clickButton("另存为");
    await waitFor(
      () => !!document.querySelector<HTMLInputElement>("#bulk-preset-name"),
    );
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    const nameInput =
      dialog.querySelector<HTMLInputElement>("#bulk-preset-name")!;
    await setValue(nameInput, "Weekly Rates");
    await clickButton("保存预设", dialog);

    await waitFor(() =>
      mockCall.mock.calls.some(([cmd]) => cmd === "save_bulk_send_presets"),
    );
    const saveCall = mockCall.mock.calls.find(
      ([cmd]) => cmd === "save_bulk_send_presets",
    )!;
    const saved = (saveCall[1] as { presets: BulkSendPreset[] }).presets;
    expect(saved).toHaveLength(1);
    expect(saved[0].name).toBe("Weekly Rates");
    expect(saved[0].isDefault).toBe(true);
    expect(saved[0].groups).toHaveLength(2);
  });

  it("sends sequentially per group with suppressNotification, records failure, and retries only failed groups", async () => {
    const sentDrafts: Compose[] = [];
    let attempt = 0;

    mockCall.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) => {
        if (cmd === "get_bulk_send_presets") return [defaultPreset];
        if (cmd === "contact_suggestions") return [];
        if (cmd === "mail_signature")
          return {
            enabled: false,
            useHtml: false,
            text: "",
            fileName: "",
            fileText: "",
            fileHtml: "",
          };
        if (cmd === "send_mail") {
          attempt++;
          const draft = args!.draft as Compose;
          sentDrafts.push(draft);
          expect(args!.suppressNotification).toBe(true);
          if (attempt === 2) {
            throw new Error("SMTP 450 temporary error");
          }
          return "ok";
        }
        return null;
      },
    );

    const onSent = await renderPanel();

    await waitFor(() => host.textContent!.includes("Poland"));
    const subjectInput =
      host.querySelector<HTMLInputElement>("#bulk-subject")!;
    await setValue(subjectInput, "Rate Update {{组名}}");

    await waitFor(
      () =>
        !!host.querySelector<HTMLTextAreaElement>(
          'textarea[aria-label="MockRichEditor"]',
        ),
    );
    const editor = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="MockRichEditor"]',
    )!;
    await setValue(editor, "Dear team, see updated schedule.");

    await clickButton("群发给 2 组收件人");
    await waitFor(() => !!document.querySelector('[role="alertdialog"]'));
    await clickButton("开始群发", document.querySelector('[role="alertdialog"]')!);

    await waitFor(() => !!findButton("重发失败的 1 组"), 8000);

    expect(sentDrafts).toHaveLength(2);
    expect(sentDrafts[0].id).not.toBe(sentDrafts[1].id);
    expect(sentDrafts[0].to).toBe("pl1@example.com, pl2@example.com");
    expect(sentDrafts[0].cc).toBe("ops@winpax.cn");
    expect(sentDrafts[0].subject).toBe("Rate Update Poland");
    expect(sentDrafts[1].to).toBe("tr@example.com");
    expect(sentDrafts[1].cc).toBe("mgr-tr@example.com, ops@winpax.cn");
    expect(sentDrafts[1].subject).toBe("Rate Update Turkey");
    expect(onSent).toHaveBeenCalledTimes(1);

    await clickButton("重发失败的 1 组");
    await waitFor(() => !!document.querySelector('[role="alertdialog"]'));
    await clickButton("开始群发", document.querySelector('[role="alertdialog"]')!);

    await waitFor(
      () => host.textContent!.includes("群发完成：1 组成功，0 组失败"),
      5000,
    );
    expect(sentDrafts).toHaveLength(3);
    expect(sentDrafts[2].to).toBe("tr@example.com");
  }, 15000);
});
