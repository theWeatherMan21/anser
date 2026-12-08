// @vitest-environment jsdom
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ConversationReader } from "./conversation-reader";
import * as api from "@/lib/api";
import type { Detail, Mail } from "@/lib/types";

// R22 回归：线程类型未明之前，不能先按「单封」排版。旧实现在 mail_conversation
// 返回前就走单封分支（conversationCount 缺失当作 1），线程一到再换成长对话并跳到
// 末尾——用户看到两次变化。现在要求首帧就是对话分支且处于 locating（隐藏）。

let root: Root;
let host: HTMLDivElement;
let resolveThread: (value: unknown) => void;
let thread: Promise<unknown>;

function mail(overrides: Partial<Mail> = {}): Mail {
  return {
    id: "m1",
    accountId: "a1",
    accountEmail: "me@example.com",
    sender: "Sender <sender@example.com>",
    recipients: "Me <me@example.com>",
    cc: "",
    subject: "长对话",
    preview: "hello",
    body: "hello",
    date: "2026-12-07T10:00:00Z",
    isRead: true,
    starred: false,
    localFolder: "INBOX",
    trashed: false,
    hasAttachments: false,
    hash: "h1",
    size: 10,
    savedAt: "2026-12-07T10:00:00Z",
    sourceFolder: "INBOX",
    ...overrides,
  };
}

function detail(overrides: Partial<Mail> = {}): Detail {
  return {
    mail: mail(overrides),
    html: "<p>hello</p>",
    attachments: [],
  } as unknown as Detail;
}

async function render(singleMessage: boolean, selected: Detail) {
  const scrollRef = createRef<HTMLDivElement>();
  const noop = () => {};
  await act(async () => {
    root.render(
      <ConversationReader
        selected={selected}
        singleMessage={singleMessage}
        revision={1}
        accounts={[]}
        demo={false}
        editorOpen={false}
        scrollRef={scrollRef}
        translationActions={null}
        onReply={noop}
        onReedit={noop}
        onEdit={noop}
        onSent={noop}
        onExport={noop}
        onAttachment={async () => {}}
        onAction={noop}
        onLink={noop}
        onComposeAddress={noop}
        onAddContact={noop}
        onReloadDetail={noop}
      />,
    );
  });
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  thread = new Promise((resolve) => {
    resolveThread = resolve;
  });
  vi.spyOn(api, "call").mockImplementation(async (command: string) => {
    if (command === "mail_conversation") return thread as never;
    if (command === "ui_probe") return { enabled: false } as never;
    return undefined as never;
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

it("首帧就是隐藏的长对话分支，线程回来后才揭开一次", async () => {
  await render(false, detail({ conversationCount: 3 }));
  const stream = host.querySelector(".conversation-scroll");
  expect(stream).toBeTruthy();
  // 线程还没回来：必须已隐藏，不能先画单封正文。
  expect(stream!.className).toContain("locating");
  expect(host.querySelector(".conversation-scroll .conversation-stream")).toBeTruthy();
  await act(async () => {
    resolveThread([mail({ id: "m1", conversationCount: 3 })]);
    await thread;
  });
  // 线程 3 封：仍在对话分支，定位稳定后才会去掉 locating。
  expect(host.querySelector(".conversation-scroll")).toBeTruthy();
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
  });
  expect(host.querySelector(".conversation-scroll")!.className).not.toContain(
    "locating",
  );
});

it("真正的单封视图不隐藏、也不走对话分支", async () => {
  await render(true, detail());
  expect(host.querySelector(".conversation-scroll")).toBeNull();
  expect(host.querySelector(".reader-scroll")).toBeTruthy();
});
