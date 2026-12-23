// @vitest-environment jsdom
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { AiEnabledContext } from "@/hooks/use-ai-preference";
import { setInterfaceLanguage } from "@/lib/i18n";
import { makeDemo } from "@/lib/demo";
import * as api from "@/lib/api";
import { ComposeDialog } from "@/components/compose-dialog";
import { ConversationReader } from "@/components/conversation-reader";
import type { Account, Compose, Detail, MailSignature } from "@/lib/types";

let root: Root;
let host: HTMLDivElement;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  setInterfaceLanguage("zh-CN");
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    value: () => {},
    writable: true,
    configurable: true,
  });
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

describe("R14 compose translation & R24/R25 QuickReply signature", () => {
  it("R14: shows toast error on empty body, translates body without breaking signature or attachments, and preserves original on error", async () => {
    const accounts: Account[] = makeDemo().accounts.slice(0, 1);
    const errorToast = vi.spyOn(toast, "error");
    const callSpy = vi
      .spyOn(api, "call")
      .mockImplementation(async <T,>(command: string): Promise<T> => {
        if (command === "open_compose_session") return { leaseId: "l1" } as T;
        if (command === "close_compose_session") return undefined as T;
        if (command === "mail_signature")
          return {
            enabled: true,
            useHtml: true,
            text: "Best regards",
            fileName: "sig.html",
            fileText: "Best regards",
            fileHtml: "<p>Best regards</p>",
          } satisfies MailSignature as T;
        if (command === "contact_suggestions") return [] as T;
        if (command === "get_translation_settings")
          return { revision: "rev-1", targetLanguage: "en" } as T;
        if (command === "translate_compose_parts") {
          return [
            { id: "p0_t0", text: "Dear partner, please see attached." },
          ] as T;
        }
        return undefined as T;
      });

    const draft: Compose = {
      id: "draft-r14",
      accountId: accounts[0].id,
      to: "partner@example.com",
      cc: "",
      bcc: "",
      subject: "Quote",
      body: "",
      html: "",
      format: "plain",
      attachments: ["/tmp/quote.pdf"],
      signature: {
        accountId: accounts[0].id,
        included: true,
        body: "Best regards",
        html: "<p>Best regards</p>",
      },
    };

    await act(async () => {
      root.render(
        <AiEnabledContext.Provider value={true}>
          <ComposeDialog
            draft={draft}
            accounts={accounts}
            dark={false}
            onClose={() => {}}
            onSent={() => {}}
          />
        </AiEnabledContext.Provider>,
      );
    });

    const translateBtn = () =>
      document.querySelector<HTMLButtonElement>(
        'button[aria-label="把正文翻译成目标语言"]',
      );
    await vi.waitFor(() => expect(translateBtn()).not.toBeNull());

    // 1) 空正文点击翻译：必须给出可见 toast 提示，不再静默无反应。
    await act(async () => {
      translateBtn()!.click();
    });
    expect(errorToast).toHaveBeenCalled();

    // 2) 填入正文后翻译：替换正文，保留签名与附件。
    const textarea = document.querySelector<HTMLTextAreaElement>(
      "textarea#body, .compose-dialog textarea, [role='dialog'] textarea",
    )!;
    expect(textarea).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!.call(textarea, "您好，请查收附件报价。");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      translateBtn()!.click();
    });
    await vi.waitFor(() => {
      expect(textarea.value).toBe("Dear partner, please see attached.");
    });
    expect(
      callSpy.mock.calls.some(([cmd]) => cmd === "translate_compose_parts"),
    ).toBe(true);
    // 附件与签名保留在界面中。
    expect(document.body.textContent).toContain("quote.pdf");

    // 3) 翻译失败时保留原文并弹出错误提示。
    callSpy.mockImplementation(async <T,>(command: string): Promise<T> => {
      if (command === "get_translation_settings")
        return { revision: "rev-1", targetLanguage: "en" } as T;
      if (command === "translate_compose_parts") {
        throw new Error("模型请求超时");
      }
      return undefined as T;
    });
    errorToast.mockClear();
    await act(async () => {
      translateBtn()!.click();
    });
    await vi.waitFor(() => {
      expect(errorToast).toHaveBeenCalledWith(
        expect.stringContaining("模型请求超时"),
      );
    });
    expect(textarea.value).toBe("Dear partner, please see attached.");
  });

  it("R24/R25: QuickReply defaults to Reply-All and keeps account signature across consecutive replies without duplicating", async () => {
    const demo = makeDemo();
    const account: Account = {
      ...demo.accounts[0],
      email: "me@example.com",
      enabled: true,
    };
    const mail = {
      ...demo.messages[0],
      id: "m-reply-target",
      accountId: account.id,
      accountEmail: account.email,
      sender: "Alice <alice@example.com>",
      recipients: "Me <me@example.com>, Bob <bob@example.com>",
      cc: "Carol <carol@example.com>, alice@example.com",
      conversationCount: 2,
      trashed: false,
    };
    const detail: Detail = {
      mail,
      html: "",
      attachments: [],
    };
    const signature: MailSignature = {
      enabled: true,
      useHtml: false,
      text: "Best regards,\nSpencer",
      fileName: "",
      fileText: "",
      fileHtml: "",
    };

    const queuedDrafts: Compose[] = [];
    vi.spyOn(api, "call").mockImplementation(
      async <T,>(
        command: string,
        args?: Record<string, unknown>,
      ): Promise<T> => {
        if (command === "mail_conversation") return [mail] as T;
        if (command === "mail_detail") return detail as T;
        if (command === "list_drafts") return [] as T;
        if (command === "mail_signature") return signature as T;
        if (command === "save_draft") return undefined as T;
        if (command === "queue_send") {
          queuedDrafts.push(args?.draft as Compose);
          return {
            id: `send-${queuedDrafts.length}`,
            accountId: account.id,
            to: (args?.draft as Compose)?.to ?? "",
            subject: (args?.draft as Compose)?.subject ?? "",
            sendAfter: Date.now() + 5000,
          } as T;
        }
        return undefined as T;
      },
    );

    const scrollRef = createRef<HTMLDivElement>();
    const onSent = vi.fn();
    await act(async () => {
      root.render(
        <ConversationReader
          selected={detail}
          revision={1}
          accounts={[account]}
          demo={false}
          editorOpen={false}
          scrollRef={scrollRef}
          translationActions={null}
          onReply={() => {}}
          onReedit={() => {}}
          onEdit={() => {}}
          onSent={onSent}
          onExport={() => {}}
          onAttachment={async () => {}}
          onAction={() => {}}
          onLink={() => {}}
        />,
      );
    });

    const input = () =>
      host.querySelector<HTMLTextAreaElement>(
        'textarea[aria-label="对话回复正文"]',
      );
    await vi.waitFor(() => expect(input()?.disabled).toBe(false));

    const sendBtn = () =>
      [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
        b.textContent?.includes("发送回复"),
      )!;

    // 第一次快捷回复
    await act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!.call(input()!, "First reply body");
      input()!.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      sendBtn().click();
    });
    await vi.waitFor(() => expect(queuedDrafts).toHaveLength(1));

    // 默认全部回复（To 包含 Alice 与原收件人 Bob，CC 包含 Carol，去重且不含自己），签名只出现一次！
    expect(queuedDrafts[0].to).toContain("alice@example.com");
    expect(queuedDrafts[0].to).toContain("bob@example.com");
    expect(queuedDrafts[0].cc).toContain("carol@example.com");
    expect(queuedDrafts[0].cc).not.toContain("alice@example.com");
    expect(queuedDrafts[0].cc).not.toContain("me@example.com");
    const firstBody = queuedDrafts[0].deliveryBody ?? "";
    expect(firstBody.split("Best regards,\nSpencer").length - 1).toBe(1);

    // 第二次在同一会话里继续快捷回复：重置后的草稿仍必须保留账号签名！
    await act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!.call(input()!, "Second reply body");
      input()!.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      sendBtn().click();
    });
    await vi.waitFor(() => expect(queuedDrafts).toHaveLength(2));
    const secondBody = queuedDrafts[1].deliveryBody ?? "";
    expect(secondBody.split("Best regards,\nSpencer").length - 1).toBe(1);
    expect(onSent).toHaveBeenCalledTimes(2);
  });

  it("R13: read-mail translation only translates the currently reading message in a multi-message thread", async () => {
    const demo = makeDemo();
    const account = demo.accounts[0];
    const older = {
      ...demo.messages[0],
      id: "m-older",
      subject: "Thread",
      body: "Older message unique text ALPHA_ONLY",
      conversationCount: 2,
    };
    const newer = {
      ...demo.messages[0],
      id: "m-newer",
      subject: "Thread",
      body: "Newer message unique text BETA_ONLY",
      conversationCount: 2,
    };
    const olderDetail: Detail = { mail: older, html: "", attachments: [] };
    const newerDetail: Detail = { mail: newer, html: "", attachments: [] };

    const translatedRequests: { id: string; text: string }[][] = [];
    vi.spyOn(api, "call").mockImplementation(
      async <T,>(
        command: string,
        args?: Record<string, unknown>,
      ): Promise<T> => {
        if (command === "mail_conversation") return [older, newer] as T;
        if (command === "mail_detail") {
          return (args?.id === older.id ? olderDetail : newerDetail) as T;
        }
        if (command === "list_drafts") return [] as T;
        if (command === "mail_signature") return null as T;
        if (command === "get_translation_settings")
          return { revision: "rev-1", targetLanguage: "zh-CN" } as T;
        if (command === "translate_mail_parts") {
          const parts = (args?.parts as { id: string; text: string }[]) ?? [];
          translatedRequests.push(parts);
          return parts.map((p) => ({ id: p.id, text: `译:${p.text}` })) as T;
        }
        return undefined as T;
      },
    );

    const actionsHost = document.createElement("div");
    document.body.append(actionsHost);
    const scrollRef = createRef<HTMLDivElement>();

    await act(async () => {
      root.render(
        <AiEnabledContext.Provider value={true}>
          <ConversationReader
            selected={newerDetail}
            revision={1}
            accounts={[account]}
            demo={false}
            editorOpen={false}
            scrollRef={scrollRef}
            translationActions={actionsHost}
            onReply={() => {}}
            onReedit={() => {}}
            onEdit={() => {}}
            onSent={() => {}}
            onExport={() => {}}
            onAttachment={async () => {}}
            onAction={() => {}}
            onLink={() => {}}
          />
        </AiEnabledContext.Provider>,
      );
    });

    const translateButton = () =>
      actionsHost.querySelector<HTMLButtonElement>('button[aria-label="翻译"]');
    await vi.waitFor(() => expect(translateButton()).not.toBeNull());

    // 点击翻译：当前正在读的是 newer，绝不把 older 的正文送往翻译！
    await act(async () => {
      translateButton()!.click();
    });
    await vi.waitFor(() =>
      expect(translatedRequests.length).toBeGreaterThan(0),
    );
    const joinedFirst = translatedRequests
      .flat()
      .map((p) => p.text)
      .join("\n");
    expect(joinedFirst).toContain("BETA_ONLY");
    expect(joinedFirst).not.toContain("ALPHA_ONLY");

    // 点击 older 邮件切换 readingId：再次点翻译只送 older，不送 newer！
    translatedRequests.length = 0;
    const olderArticle = host.querySelector<HTMLElement>(
      'article[data-mail-id="m-older"]',
    )!;
    expect(olderArticle).not.toBeNull();
    await act(async () => {
      olderArticle.dispatchEvent(
        new MouseEvent("pointerdown", { bubbles: true }),
      );
    });
    await vi.waitFor(() => expect(translateButton()).not.toBeNull());
    await act(async () => {
      translateButton()!.click();
    });
    await vi.waitFor(() =>
      expect(translatedRequests.length).toBeGreaterThan(0),
    );
    const joinedSecond = translatedRequests
      .flat()
      .map((p) => p.text)
      .join("\n");
    expect(joinedSecond).toContain("ALPHA_ONLY");
    expect(joinedSecond).not.toContain("BETA_ONLY");

    actionsHost.remove();
  });
});
