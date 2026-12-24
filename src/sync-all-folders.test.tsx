// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { beforeEach, afterEach, describe, it, expect, vi } from "vitest";
import App from "./App";
import { setInterfaceLanguage } from "./lib/i18n";
import { enterDemo, leaveDemo, snapshot } from "./lib/api";
import * as api from "./lib/api";
import type { Query } from "./lib/types";
import { toast } from "sonner";
import { resetThemeForTest } from "./lib/theme";

vi.mock("./hooks/use-notification-mail", () => ({
  useNotificationMail: () => {},
}));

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

async function mountNonDemoApp(
  callImpl: (
    command: string,
    args?: Record<string, unknown>,
  ) => Promise<unknown>,
) {
  enterDemo();
  const seed = await snapshot(localQuery);
  leaveDemo();

  const mailPageSpy = vi.spyOn(api, "mailPage").mockResolvedValue({
    ...seed,
    messages: seed.messages.slice(0, 2),
    nextCursor: null,
    revision: 1,
    reset: false,
    bodyCoverage: { known: 2, unknown: 0 },
  });

  const callSpy = vi
    .spyOn(api, "call")
    .mockImplementation(
      async <T,>(command: string, args?: Record<string, unknown>): Promise<T> =>
        (await callImpl(command, args)) as T,
    );

  root = createRoot(host);
  await act(async () => {
    root.render(<App />);
  });
  await vi.waitFor(() => {
    expect(host.querySelector('button[title="全部文件夹同步"]')).not.toBeNull();
  });

  return { callSpy, mailPageSpy, seed };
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

describe("topbar full-folder sync (R08/R12)", () => {
  it("invokes sync_all_folders once instead of looping INBOX-only sync_mail", async () => {
    const successSpy = vi.spyOn(toast, "success");
    const errorSpy = vi.spyOn(toast, "error");
    const { callSpy } = await mountNonDemoApp(async (command) => {
      if (command === "sync_all_folders") {
        return {
          added: 2,
          rounds: 1,
          status: "completed",
          errors: [],
          totalsPending: false,
        };
      }
      if (command === "sync_mail") {
        return 0;
      }
      return [];
    });

    await click(host.querySelector('button[title="全部文件夹同步"]'));

    await vi.waitFor(() => {
      expect(
        callSpy.mock.calls.filter(([cmd]) => cmd === "sync_all_folders"),
      ).toHaveLength(1);
    });
    expect(
      callSpy.mock.calls.filter(([cmd]) => cmd === "sync_mail"),
    ).toHaveLength(0);
    expect(successSpy).toHaveBeenCalledWith(
      expect.stringContaining("已收到对齐"),
    );
    expect(errorSpy).not.toHaveBeenCalled();
  });

  it("does not show allDone success toast when stopped midway", async () => {
    const successSpy = vi.spyOn(toast, "success");
    const infoSpy = vi.spyOn(toast, "info");
    let resolveSync!: (value: unknown) => void;
    const syncGate = new Promise((resolve) => {
      resolveSync = resolve;
    });

    const { callSpy } = await mountNonDemoApp(async (command) => {
      if (command === "sync_all_folders") {
        return syncGate;
      }
      if (command === "sync_mail") {
        return syncGate;
      }
      return [];
    });

    await click(host.querySelector('button[title="全部文件夹同步"]'));
    await vi.waitFor(() => {
      expect(host.querySelector('button[title="停止收取"]')).not.toBeNull();
    });

    await click(host.querySelector('button[title="停止收取"]'));
    expect(callSpy.mock.calls.some(([cmd]) => cmd === "cancel_sync")).toBe(
      true,
    );

    await act(async () => {
      resolveSync({
        added: 1,
        rounds: 1,
        status: "cancelled",
        errors: [],
        totalsPending: true,
      });
    });

    await vi.waitFor(() => {
      expect(
        host.querySelector('button[title="全部文件夹同步"]'),
      ).not.toBeNull();
    });
    expect(successSpy).not.toHaveBeenCalled();
    expect(infoSpy).toHaveBeenCalled();
  });

  it("reports incomplete outcome as error and never shows allDone", async () => {
    const successSpy = vi.spyOn(toast, "success");
    const errorSpy = vi.spyOn(toast, "error");

    await mountNonDemoApp(async (command) => {
      if (command === "sync_all_folders") {
        return {
          added: 3,
          rounds: 1,
          status: "incomplete",
          errors: ["a@example.com：本轮收取未完成：同轮重连额度用尽"],
          totalsPending: true,
        };
      }
      if (command === "sync_mail") {
        return 0;
      }
      return [];
    });

    await click(host.querySelector('button[title="全部文件夹同步"]'));

    await vi.waitFor(() => {
      expect(errorSpy).toHaveBeenCalled();
    });
    expect(successSpy).not.toHaveBeenCalled();
  });

  it("shows pending-totals info instead of allDone when some folder totals remain pending", async () => {
    const successSpy = vi.spyOn(toast, "success");
    const infoSpy = vi.spyOn(toast, "info");

    await mountNonDemoApp(async (command) => {
      if (command === "sync_all_folders") {
        return {
          added: 1,
          rounds: 1,
          status: "completed",
          errors: [],
          totalsPending: true,
        };
      }
      return [];
    });

    await click(host.querySelector('button[title="全部文件夹同步"]'));

    await vi.waitFor(() => {
      expect(infoSpy).toHaveBeenCalledWith(
        expect.stringContaining("部分目录统计待更新"),
      );
    });
    expect(successSpy).not.toHaveBeenCalled();
  });

  it("keeps account context-menu inbox check separate from sync_all_folders", async () => {
    const { callSpy } = await mountNonDemoApp(async (command) => {
      if (command === "sync_remote_folder") return 0;
      return [];
    });

    const row =
      host.querySelector(".flat-account-fallback") ??
      host.querySelector(".remote-folder-list .folder-item")!;
    await act(async () => {
      row.dispatchEvent(
        new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          button: 2,
          clientX: 20,
          clientY: 20,
        }),
      );
    });
    const subTrigger = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-slot="context-menu-sub-trigger"]',
      ),
    ].find((item) => item.textContent?.includes("账号"));
    if (subTrigger) {
      await act(async () => {
        subTrigger.dispatchEvent(
          new MouseEvent("pointermove", { bubbles: true }),
        );
        subTrigger.focus();
        subTrigger.dispatchEvent(
          new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }),
        );
      });
    }
    const inboxItem = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-slot="context-menu-item"]',
      ),
    ].find((item) => item.textContent?.trim() === "立即检查收件箱");
    await click(inboxItem ?? null);

    await vi.waitFor(() => {
      expect(
        callSpy.mock.calls.some(
          ([cmd, args]) =>
            cmd === "sync_remote_folder" &&
            (args as Record<string, unknown>)?.folder === "INBOX",
        ),
      ).toBe(true);
    });
    expect(callSpy.mock.calls.some(([cmd]) => cmd === "sync_all_folders")).toBe(
      false,
    );
  });
});
