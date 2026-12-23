// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { beforeEach, afterEach, describe, it, expect, vi } from "vitest";

vi.hoisted(() => {
  Object.defineProperty(globalThis, "isTauri", {
    value: true,
    configurable: true,
    writable: true,
  });
  Object.defineProperty(globalThis, "__TAURI_INTERNALS__", {
    value: { invoke: async () => undefined },
    configurable: true,
    writable: true,
  });
});

vi.mock("@tauri-apps/api/core", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tauri-apps/api/core")>();
  return {
    ...actual,
    isTauri: () => true,
  };
});

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

vi.mock("./hooks/use-notification-mail", () => ({
  useNotificationMail: () => {},
}));

import App from "./App";
import { setInterfaceLanguage } from "./lib/i18n";
import { enterDemo, leaveDemo, snapshot } from "./lib/api";
import * as api from "./lib/api";
import type { PreviewBackfillResult, Query } from "./lib/types";
import { toast } from "sonner";
import { resetThemeForTest } from "./lib/theme";

let root: Root;
let host: HTMLDivElement;

const localQuery: Query = {
  view: "local",
  accountId: "",
  folder: "",
  search: "",
  limit: 200,
  unreadOnly: false,
};

async function click(element: Element | null) {
  expect(element).not.toBeNull();
  await act(async () => {
    element!.dispatchEvent(
      new MouseEvent("mousedown", { bubbles: true, button: 0 }),
    );
    (element as HTMLElement).click();
  });
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  setInterfaceLanguage("zh-CN");
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: false,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  HTMLElement.prototype.scrollTo = vi.fn();
  HTMLElement.prototype.scrollIntoView = vi.fn();
  localStorage.clear();
  resetThemeForTest();
  host = document.createElement("div");
  document.body.append(host);
});

afterEach(async () => {
  await act(async () => toast.dismiss());
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 100));
  });
  if (root) {
    await act(async () => root.unmount());
  }
  host.remove();
  leaveDemo();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("R27 preview backfill busy-skip retry", () => {
  it("retries backfill after busy_skipped once cooldown passes, but does not re-call after no_pending", async () => {
    enterDemo();
    const seed = await snapshot(localQuery);
    leaveDemo();

    const mailPageSpy = vi.spyOn(api, "mailPage").mockResolvedValue({
      ...seed,
      accounts: seed.accounts.slice(0, 1),
      messages: seed.messages.slice(0, 2),
      nextCursor: null,
      revision: 1,
      reset: false,
      bodyCoverage: { known: 2, unknown: 0 },
    });

    let backfillAttempt = 0;
    const callSpy = vi
      .spyOn(api, "call")
      .mockImplementation(async <T,>(command: string): Promise<T> => {
        if (command === "backfill_folder_previews") {
          backfillAttempt += 1;
          const res: PreviewBackfillResult =
            backfillAttempt === 1
              ? { filled: 0, status: "busy_skipped" }
              : { filled: 4, status: "filled" };
          return res as T;
        }
        if (command === "sync_progress") {
          return {
            active: false,
            round: 0,
            folder: "",
            index: 0,
            folders: 0,
            fetched: 0,
            folder_total: 0,
            all_local_total: 0,
            all_server_total: 0,
            server_total: 0,
            totals_pending: false,
          } as T;
        }
        return [] as T;
      });

    let now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);

    root = createRoot(host);
    await act(async () => {
      root.render(<App />);
    });

    // 首次进入因忙跳过：不得永久锁死在 previewFilled。
    await vi.waitFor(() => {
      expect(
        callSpy.mock.calls.filter(
          ([cmd]) => cmd === "backfill_folder_previews",
        ),
      ).toHaveLength(1);
    });

    // 切到「星标」再切回「全部邮件」——冷却未到（15s 内）不抖动重发。
    const navButton = (label: string) =>
      [...host.querySelectorAll("button.nav-item")].find((b) =>
        [...b.querySelectorAll("span")].some(
          (span) => span.childNodes[0]?.textContent === label,
        ),
      ) ?? null;

    await click(navButton("星标邮件"));
    await click(navButton("全部邮件"));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 30));
    });
    expect(
      callSpy.mock.calls.filter(([cmd]) => cmd === "backfill_folder_previews"),
    ).toHaveLength(1);

    // 冷却过后重新进入：必须重试补齐并在 filled > 0 时触发刷新！
    now += 20_000;
    const refreshesBefore = mailPageSpy.mock.calls.length;
    await click(navButton("星标邮件"));
    await click(navButton("全部邮件"));

    await vi.waitFor(() => {
      expect(
        callSpy.mock.calls.filter(
          ([cmd]) => cmd === "backfill_folder_previews",
        ),
      ).toHaveLength(2);
    });
    await vi.waitFor(() => {
      expect(mailPageSpy.mock.calls.length).toBeGreaterThan(refreshesBefore);
    });

    // 补齐成功后已记入 previewFilled：再次切换回同一文件夹不再重复请求。
    now += 60_000;
    await click(navButton("星标邮件"));
    await click(navButton("全部邮件"));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 30));
    });
    expect(
      callSpy.mock.calls.filter(([cmd]) => cmd === "backfill_folder_previews"),
    ).toHaveLength(2);
  });
});
