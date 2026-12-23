// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { setInterfaceLanguage } from "@/lib/i18n";
import { makeDemo } from "@/lib/demo";
import * as api from "@/lib/api";
import { MailSignatures } from "@/components/mail-signatures";
import { RulesPanel } from "@/components/rules-panel";
import { SidebarProvider } from "@/components/ui/sidebar";
import type {
  AppleMailRuleCandidate,
  AppleMailSignaturePreview,
  MailSignature,
  Snapshot,
} from "@/lib/types";

let root: Root;
let host: HTMLDivElement;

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
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(async () => {
  await act(async () => toast.dismiss());
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("R05/R06 Apple Mail signature & rule import UI", () => {
  it("R05: previews Apple Mail signature with embedded image and loads HTML into editor", async () => {
    const accounts = makeDemo().accounts.slice(0, 1);
    const sigPreview: AppleMailSignaturePreview = {
      id: "SIG-1",
      name: "Work Sig",
      html: '<div><p>Regards</p><img src="data:image/png;base64,AAAA" /></div>',
      text: "Regards",
      hasImages: true,
      fileName: "SIG-1.mailsignature",
    };

    vi.spyOn(api, "call").mockImplementation(
      async <T,>(command: string): Promise<T> => {
        if (command === "mail_signature") {
          return {
            enabled: true,
            useHtml: false,
            text: "",
            fileName: "",
            fileText: "",
            fileHtml: "",
          } satisfies MailSignature as T;
        }
        if (command === "preview_apple_mail_signatures") {
          return [sigPreview] as T;
        }
        return undefined as T;
      },
    );

    await act(async () => {
      root.render(<MailSignatures accounts={accounts} />);
    });

    const importBtn = () =>
      [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
        b.textContent?.includes("从 Apple Mail 导入"),
      );
    await vi.waitFor(() => expect(importBtn()?.disabled).toBe(false));

    await act(async () => {
      importBtn()!.click();
    });

    await vi.waitFor(() => {
      expect(document.body.textContent).toContain("Work Sig");
      expect(document.body.textContent).toContain("含内嵌图片");
    });

    const loadBtn = [
      ...document.querySelectorAll<HTMLButtonElement>("button"),
    ].find((b) => b.textContent?.includes("载入此签名"))!;
    expect(loadBtn).toBeTruthy();
    await act(async () => {
      loadBtn.click();
    });

    const editor = host.querySelector<HTMLTextAreaElement>("#signature-text")!;
    expect(editor.value).toContain("data:image/png;base64,AAAA");
  });

  it("R06: previews Apple Mail rules in priority order, skips duplicates, and imports selected rules", async () => {
    const demo = makeDemo();
    const data: Snapshot = {
      accounts: demo.accounts,
      messages: [],
      rules: [],
      folders: [],
      tags: [],
      stats: { total: 0, unread: 0, saved: 0, bytes: 0, indexBytes: 0 },
      logs: [],
      dataDir: "",
      matched: 0,
      remoteFolders: [],
    };
    const candidates: AppleMailRuleCandidate[] = [
      {
        sourceId: "r1",
        order: 1,
        alreadyExists: false,
        importable: true,
        warnings: [],
        rule: {
          id: "apple-mail-r1",
          name: "VIP Quotes",
          accountId: "",
          enabled: true,
          mode: "all",
          conditions: [
            { field: "sender", operator: "contains", value: "@vip.example" },
          ],
          actions: [
            { action: "folder", destination: "Quotes", sourceFolder: "" },
          ],
          action: "folder",
          destination: "Quotes",
          sourceFolder: "",
          stop: true,
        },
      },
      {
        sourceId: "r2",
        order: 2,
        alreadyExists: true,
        importable: true,
        warnings: [],
        rule: {
          id: "apple-mail-r2",
          name: "Duplicate Rule",
          accountId: "",
          enabled: true,
          mode: "any",
          conditions: [
            { field: "subject", operator: "contains", value: "Digest" },
          ],
          actions: [{ action: "read", destination: "", sourceFolder: "" }],
          action: "read",
          destination: "",
          sourceFolder: "",
          stop: false,
        },
      },
    ];

    const callSpy = vi
      .spyOn(api, "call")
      .mockImplementation(async <T,>(command: string): Promise<T> => {
        if (command === "preview_apple_mail_rules") return candidates as T;
        if (command === "import_apple_mail_rules") return 1 as T;
        if (command === "folder_settings")
          return { folders: [], mappings: [] } as T;
        if (command === "rule_executions") return [] as T;
        if (command === "rule_runs") return [] as T;
        return [] as T;
      });
    const onChange = vi.fn();

    await act(async () => {
      root.render(
        <SidebarProvider>
          <RulesPanel data={data} onChange={onChange} onShowTasks={() => {}} />
        </SidebarProvider>,
      );
    });

    const importBtn = [
      ...host.querySelectorAll<HTMLButtonElement>("button"),
    ].find((b) => b.textContent?.includes("从 Apple Mail 导入"))!;
    expect(importBtn).toBeTruthy();

    await act(async () => {
      importBtn.click();
    });

    await vi.waitFor(() => {
      expect(document.body.textContent).toContain("VIP Quotes");
      expect(document.body.textContent).toContain("#01");
      expect(document.body.textContent).toContain("已存在");
    });

    const confirmBtn = [
      ...document.querySelectorAll<HTMLButtonElement>("button"),
    ].find((b) => b.textContent?.includes("导入所选（1）"))!;
    expect(confirmBtn).toBeTruthy();
    await act(async () => {
      confirmBtn.click();
    });

    await vi.waitFor(() => {
      expect(callSpy).toHaveBeenCalledWith("import_apple_mail_rules", {
        rules: [candidates[0].rule],
      });
    });
    expect(onChange).toHaveBeenCalled();
  });
});
