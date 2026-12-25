// @vitest-environment jsdom
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ConversationReader } from "./conversation-reader";
import { makeDemo } from "../lib/demo";
import type { Detail, Mail } from "../lib/types";

const backend = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock("../lib/api", () => ({ call: backend.call, newDraft: vi.fn() }));
vi.mock("./translatable-mail-body", () => ({
  TranslatableMailBody: ({ body }: { body: string }) => <p>{body}</p>,
}));
let host: HTMLDivElement, root: Root;
let resizeStream: () => void;
let selectedOffset: number;
let nextFrame: FrameRequestCallback;
async function resize() {
  await act(async () => {
    resizeStream();
    nextFrame(0);
  });
}
let selected: Detail;
const scrollRef = createRef<HTMLDivElement>();

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  // jsdom 没有 scrollIntoView；组件在正文加载后会调用它做瞬时对齐。
  // 补一个空实现，让断言落在滚动更新的结果上，而不是环境缺 API。
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    value: () => {},
    writable: true,
    configurable: true,
  });
  selected = {
    mail: { ...makeDemo().messages[0], conversationCount: 41 },
    html: "",
    attachments: [],
  };
  selectedOffset = 24;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private changed: () => void) {}
      observe(element: Element) {
        if (element.classList.contains("conversation-stream"))
          resizeStream = this.changed;
      }
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    "requestAnimationFrame",
    vi.fn((callback: FrameRequestCallback) => {
      nextFrame = callback;
      return 1;
    }),
  );
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      const top =
        this.dataset.mailId === selected.mail.id
          ? selectedOffset - (scrollRef.current?.scrollTop || 0)
          : 0;
      return {
        x: 0,
        y: top,
        top,
        left: 0,
        right: 600,
        bottom: top + 100,
        width: 600,
        height: 100,
        toJSON() {},
      };
    },
  );
  backend.call.mockReset();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("keeps the selected header in view as a 41-message conversation loads, then respects manual scrolling", async () => {
  let deliver!: (list: Mail[]) => void;
  backend.call.mockImplementation((command: string, args: { id: string }) => {
    if (command === "mail_conversation")
      return new Promise<Mail[]>((resolve) => {
        deliver = resolve;
      });
    if (command === "mail_detail")
      return Promise.resolve({
        ...selected,
        mail: { ...selected.mail, id: args.id },
      });
    return Promise.resolve([]);
  });
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={selected}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  Object.defineProperties(scrollRef.current!, {
    scrollHeight: { value: 60000 },
    clientHeight: { value: 500 },
  });
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(24);
  selectedOffset = 40000;
  await act(async () =>
    deliver([
      ...Array.from({ length: 40 }, (_, i) => ({
        ...selected.mail,
        id: `older-${i}`,
      })),
      selected.mail,
    ]),
  );
  await resize();
  expect(host.querySelectorAll(".conversation-turn")).toHaveLength(41);
  expect(scrollRef.current?.scrollTop).toBe(40000);
  selectedOffset = 45000;
  await act(async () => {
    scrollRef.current!.scrollTop = 42000;
    scrollRef.current!.dispatchEvent(new Event("scroll"));
  });
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(45000);
  await act(async () => {
    scrollRef.current!.dispatchEvent(
      new WheelEvent("wheel", { bubbles: true }),
    );
    scrollRef.current!.scrollTop = 10000;
    scrollRef.current!.dispatchEvent(new Event("scroll"));
  });
  selectedOffset = 50000;
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(10000);
  expect(
    scrollRef.current?.contains(host.querySelector(".conversation-reply")),
  ).toBe(false);
});

it("长对话线程未返回前不揭盖，返回后仍锚住最新那封", async () => {
  // R22：单封主干正文本身就能让高度稳定 150ms。旧实现只按高度判稳，
  // 线程还没回来就揭盖，随后整段被替换（高度 21,865→851、滚动 0→253→0）。
  let deliver!: (list: Mail[]) => void;
  backend.call.mockImplementation((command: string, args: { id: string }) => {
    if (command === "mail_conversation")
      return new Promise<Mail[]>((resolve) => {
        deliver = resolve;
      });
    if (command === "mail_detail")
      return Promise.resolve({
        ...selected,
        mail: { ...selected.mail, id: args.id },
      });
    return Promise.resolve([]);
  });
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={selected}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  Object.defineProperties(scrollRef.current!, {
    scrollHeight: { value: 60000 },
    clientHeight: { value: 500 },
  });
  await resize();
  // 超过 150ms 的稳定窗口，线程依旧没回来：必须还藏着。
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
  });
  expect(host.querySelector(".conversation-scroll")!.className).toContain(
    "locating",
  );
  selectedOffset = 40000;
  await act(async () =>
    deliver([
      ...Array.from({ length: 40 }, (_, i) => ({
        ...selected.mail,
        id: `older-${i}`,
      })),
      selected.mail,
    ]),
  );
  expect(host.querySelectorAll(".conversation-turn")).toHaveLength(41);
  await resize();
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300));
  });
  // 揭盖后必须已经精确对齐最新那封的头部（scrollTop === 40000，即 a === 0），
  // 绝不能在揭盖瞬间把 scrollTop 砸到 scrollHeight（60000），否则最新封比视口高时
  // 邮件头会被顶出视口上方（旧版 a = -221px 的根因）。
  const revealed = host.querySelector(".conversation-scroll")!;
  expect(revealed.className).not.toContain("locating");
  expect(scrollRef.current?.scrollTop).toBe(40000);
  // 揭盖后连续 5 次采样（无用户滚动、无高度变动）位置零漂移。
  for (let frame = 0; frame < 5; frame += 1) {
    await resize();
    expect(scrollRef.current?.scrollTop).toBe(40000);
  }
});

it("内容一直在变时，3 秒兜底也先贴底再揭盖（R22）", async () => {
  // 正文一直撑高时 150ms 稳定定时器永远续不上，3 秒兜底是唯一出口。
  // 旧实现只把盖子摘掉：露出时最新那封还在视口外（实测偏差 644px），
  // 之后才被校正——用户看到的就是一次错位展示。
  backend.call.mockImplementation((command: string) =>
    command === "mail_conversation"
      ? new Promise<Mail[]>(() => {})
      : Promise.resolve({ ...selected }),
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={selected}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  Object.defineProperties(scrollRef.current!, {
    scrollHeight: { value: 60000, configurable: true },
    clientHeight: { value: 500, configurable: true },
  });
  await resize();
  for (let i = 0; i < 20; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });
    await resize();
  }
  // 2 秒时还在藏：线程没回来，兜底也没到点。
  expect(host.querySelector(".conversation-scroll")!.className).toContain(
    "locating",
  );
  for (let i = 0; i < 12; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 100));
    });
    await resize();
  }
  const shell = host.querySelector(".conversation-scroll")!;
  expect(shell.className).not.toContain("locating");
  // 揭盖时视口落在最新那封的头部（mock 里 newest.top = offset - scrollTop，
  // 对齐即 scrollTop === offset），而不是停在内容顶端。
  expect(scrollRef.current?.scrollTop).toBe(24);
  // 揭盖后仍锚住最新那封：正文继续撑高，滚动同步跟上。
  selectedOffset = 30500;
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(30500);
});

it("shows the delegating sender only when the message carries one", async () => {
  const delegated = {
    ...selected.mail,
    conversationCount: 2,
    senderOnBehalfOf: "bounce@mail.example.com",
  };
  backend.call.mockImplementation((command: string) =>
    Promise.resolve(
      command === "mail_conversation"
        ? [delegated]
        : { ...selected, mail: delegated },
    ),
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{ ...selected, mail: delegated }}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  const via = host.querySelector(".turn-sender-via");
  expect(via?.textContent).toBe("由 bounce@mail.example.com 代发");
  const plain = { ...selected.mail, conversationCount: 2 };
  backend.call.mockImplementation((command: string) =>
    Promise.resolve(
      command === "mail_conversation" ? [plain] : { ...selected, mail: plain },
    ),
  );
  await act(async () => root.unmount());
  root = createRoot(host);
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{ ...selected, mail: plain }}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  expect(host.querySelector(".turn-sender-via")).toBeNull();
});

it("places reported-only attachment guidance before the message body", async () => {
  const mail = {
    ...selected.mail,
    hasAttachments: true,
    conversationCount: 1,
  };
  backend.call.mockImplementation((command: string) =>
    Promise.resolve(
      command === "mail_conversation"
        ? [mail]
        : { ...selected, mail, attachments: [] },
    ),
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{ ...selected, mail, attachments: [] }}
        singleMessage
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );

  const notice = host.querySelector(".mail-attachment-notice");
  expect(notice?.textContent).toContain("邮件标记了附件");
  expect(notice?.nextElementSibling?.textContent).toBe(mail.body);
});

it("右下角三个按钮：上一封 / 最新 / 下一封", async () => {
  backend.call.mockImplementation((command: string) => {
    if (command === "mail_conversation")
      return Promise.resolve([
        { ...selected.mail, id: "older-1" },
        selected.mail,
      ]);
    if (command === "mail_detail")
      return Promise.resolve({ ...selected, attachments: [] });
    return Promise.resolve([]);
  });
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={selected}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  await act(async () => {
    await Promise.resolve();
  });
  const controls = host.querySelector<HTMLElement>(".reader-jump-controls")!;
  expect(controls).not.toBeNull();
  const buttons = [...controls.querySelectorAll<HTMLButtonElement>("button")];
  expect(buttons).toHaveLength(3);
  expect(buttons[0].getAttribute("aria-label")).toContain("上一封");
  expect(buttons[1].getAttribute("aria-label")).toContain("最新");
  expect(buttons[2].getAttribute("aria-label")).toContain("下一封");
  // 三个按钮都能点（jsdom 没有真实布局，只校验不抛错、不离开对话）。
  await act(async () => buttons[0].click());
  await act(async () => buttons[1].click());
  await act(async () => buttons[2].click());
  expect(host.querySelector(".reader-jump-controls")).not.toBeNull();
});

it("R17/R20：点上一封后异步加载前面正文仍停在所选邮件头，手动滚动后不再拉回", async () => {
  const offsets: Record<string, number> = {
    "older-1": 1200,
    [selected.mail.id]: 3600,
  };
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      const id = this.dataset.mailId;
      const top =
        id && id in offsets
          ? offsets[id] - (scrollRef.current?.scrollTop || 0)
          : 0;
      return {
        x: 0,
        y: top,
        top,
        left: 0,
        right: 600,
        bottom: top + 900,
        width: 600,
        height: 900,
        toJSON() {},
      };
    },
  );
  backend.call.mockImplementation((command: string, args: { id: string }) => {
    if (command === "mail_conversation")
      return Promise.resolve([
        { ...selected.mail, id: "older-1" },
        selected.mail,
      ]);
    if (command === "mail_detail")
      return Promise.resolve({
        ...selected,
        mail: { ...selected.mail, id: args.id },
        attachments: [],
      });
    return Promise.resolve([]);
  });
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={selected}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  Object.defineProperties(scrollRef.current!, {
    scrollHeight: { value: 12000, configurable: true },
    clientHeight: { value: 600, configurable: true },
  });
  await resize();
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 250));
  });
  // 打开后停在最新邮件头（3600），绝不滚到容器底部（11400）。
  expect(scrollRef.current?.scrollTop).toBe(3600);

  // 点「上一封」跳到 older-1 头部（1200）。
  const buttons = [
    ...host.querySelectorAll<HTMLButtonElement>(".reader-jump-controls button"),
  ];
  await act(async () => buttons[0].click());
  expect(scrollRef.current?.scrollTop).toBe(1200);

  // 前面邮件的 iframe 异步撑高 +800px：仍锚住 older-1 头部（2000），不跳回最新封。
  offsets["older-1"] = 2000;
  offsets[selected.mail.id] = 4400;
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(2000);

  // 用户手动滚动后，布局再撑高也不再把用户拉回。
  await act(async () => {
    scrollRef.current!.dispatchEvent(
      new WheelEvent("wheel", { bubbles: true }),
    );
    scrollRef.current!.scrollTop = 500;
    scrollRef.current!.dispatchEvent(new Event("scroll"));
  });
  offsets["older-1"] = 2800;
  await resize();
  expect(scrollRef.current?.scrollTop).toBe(500);
});

it("超长会话（>50 封）按 24 封窗口挂载并仅首波加载最新 4 封，点加载更早可展开", async () => {
  const total = 150;
  const list: Mail[] = Array.from({ length: total }, (_, i) => ({
    ...selected.mail,
    id: i === total - 1 ? selected.mail.id : `m-${i}`,
    conversationCount: total,
  }));
  const batchCalls: string[][] = [];
  backend.call.mockImplementation(
    (command: string, args: { id?: string; ids?: string[] }) => {
      if (command === "mail_conversation") return Promise.resolve(list);
      if (command === "mail_details_batch" && args.ids) {
        batchCalls.push(args.ids);
        return Promise.resolve(
          args.ids.map((id) => ({
            id,
            detail: { ...selected, mail: { ...selected.mail, id } },
            error: null,
          })),
        );
      }
      return Promise.resolve([]);
    },
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{
          ...selected,
          mail: { ...selected.mail, conversationCount: total },
        }}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 120));
  });
  // 初始只挂载最近 24 封，避免 820/2,760 封一次性建大量 iframe 卡死 WebKit。
  expect(host.querySelectorAll(".conversation-turn")).toHaveLength(24);
  // 仅首波加载最新 3 封（第 4 封即 selected 已在内存中），不一次性预拉 23 个重 iframe。
  expect(batchCalls).toHaveLength(1);
  expect(batchCalls[0]).toHaveLength(3);
  const loadMoreBtn = [
    ...host.querySelectorAll<HTMLButtonElement>("button"),
  ].find((b) => b.textContent?.includes("加载更早的邮件"))!;
  expect(loadMoreBtn).toBeTruthy();
  await act(async () => loadMoreBtn.click());
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 120));
  });
  expect(host.querySelectorAll(".conversation-turn")).toHaveLength(60);
});

it("在线长会话（savedLocally=false）不并发预拉几十封旧邮件，点击上一封按需加载", async () => {
  const total = 80;
  const list: Mail[] = Array.from({ length: total }, (_, i) => ({
    ...selected.mail,
    id: i === total - 1 ? selected.mail.id : `online-${i}`,
    savedLocally: false,
    conversationCount: total,
  }));
  const requestedIds: string[] = [];
  backend.call.mockImplementation(
    (command: string, args: { id?: string; ids?: string[] }) => {
      if (command === "mail_conversation") return Promise.resolve(list);
      if (command === "mail_details_batch" && args.ids) {
        requestedIds.push(...args.ids);
        return Promise.resolve(
          args.ids.map((id) => ({
            id,
            detail: {
              ...selected,
              mail: { ...selected.mail, id, savedLocally: false },
            },
            error: null,
          })),
        );
      }
      return Promise.resolve([]);
    },
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{
          ...selected,
          mail: {
            ...selected.mail,
            savedLocally: false,
            conversationCount: total,
          },
        }}
        revision={0}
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
      />,
    ),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 80));
  });
  // 最新封即 selected 已在内存中，不应后台盲目向 IMAP 拉取前面 11 封在线旧邮件。
  expect(requestedIds).toEqual([]);
  // 点击「上一封」时才按需加载目标封 online-78。
  const buttons = [
    ...host.querySelectorAll<HTMLButtonElement>(".reader-jump-controls button"),
  ];
  await act(async () => buttons[0].click());
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60));
  });
  expect(requestedIds).toEqual(["online-78"]);
});

it("打开长会话时即使最新封晚于选中封且正文异步撑高，仍稳稳停在最新封头部", async () => {
  const newestId = "newest-reply";
  const offsets: Record<string, number> = {
    "older-1": 200,
    [selected.mail.id]: 1400,
    [newestId]: 2800,
  };
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      const id = this.dataset.mailId;
      const top =
        id && id in offsets
          ? offsets[id] - (scrollRef.current?.scrollTop || 0)
          : 0;
      return {
        x: 0,
        y: top,
        top,
        left: 0,
        right: 600,
        bottom: top + 900,
        width: 600,
        height: 900,
        toJSON() {},
      };
    },
  );
  let resolveNewest!: (val: unknown) => void;
  const newestGate = new Promise((r) => {
    resolveNewest = r;
  });
  backend.call.mockImplementation(
    (command: string, args: { id?: string; ids?: string[] }) => {
      if (command === "mail_conversation") {
        return Promise.resolve([
          { ...selected.mail, id: "older-1", conversationCount: 3 },
          { ...selected.mail, conversationCount: 3 },
          { ...selected.mail, id: newestId, conversationCount: 3 },
        ]);
      }
      if (command === "mail_details_batch" && args.ids) {
        return newestGate.then(() =>
          args.ids!.map((id) => ({
            id,
            detail: { ...selected, mail: { ...selected.mail, id } },
            error: null,
          })),
        );
      }
      return Promise.resolve([]);
    },
  );
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{
          ...selected,
          mail: { ...selected.mail, conversationCount: 3 },
        }}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  Object.defineProperties(scrollRef.current!, {
    scrollHeight: { value: 12000, configurable: true },
    clientHeight: { value: 600, configurable: true },
  });
  await resize();
  // 最新封正文尚未回来前不得提前揭盖。
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 200));
  });
  expect(host.querySelector(".conversation-scroll")!.className).toContain(
    "locating",
  );
  // 模拟最新封正文返回，同时上方旧封异步撑高 +1200px。
  offsets[newestId] = 4000;
  await act(async () => {
    resolveNewest(null);
    await newestGate;
  });
  await resize();
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 220));
  });
  expect(host.querySelector(".conversation-scroll")!.className).not.toContain(
    "locating",
  );
  expect(scrollRef.current?.scrollTop).toBe(4000);
});

it("按对话模式下 1 封独立邮件也统一使用会话卡片排版，且不显示多余翻页按钮", async () => {
  backend.call.mockImplementation((command: string) => {
    if (command === "mail_conversation")
      return Promise.resolve([{ ...selected.mail, conversationCount: 1 }]);
    return Promise.resolve([]);
  });
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{
          ...selected,
          mail: { ...selected.mail, conversationCount: 1 },
        }}
        revision={0}
        accounts={[]}
        demo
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
      />,
    ),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 40));
  });
  // 统一会话卡片排版：使用 conversation-scroll 与 conversation-turn 卡片。
  expect(host.querySelector(".conversation-scroll")).toBeTruthy();
  expect(host.querySelectorAll(".conversation-turn")).toHaveLength(1);
  // 1 封邮件不显示多余的“1 封邮件的对话”与 3 个上下封翻页按钮。
  expect(host.querySelector(".conversation-start")).toBeNull();
  expect(host.querySelector(".reader-jump-controls")).toBeNull();
});

it("打开会话时即使用最新回信更短的预览也强制同步刷新到列表代表行", async () => {
  const older = {
    ...selected.mail,
    id: "turn-old",
    conversationId: "conv-42",
    conversationCount: 2,
    preview:
      "This is a very long original inquiry message in INBOX asking about shipping schedule and container details.",
  };
  const newer = {
    ...selected.mail,
    id: "turn-new",
    conversationId: "conv-42",
    conversationCount: 2,
    hash: "h-new",
    preview: "OK confirmed!",
    body: "OK confirmed!",
  };
  backend.call.mockImplementation((command: string, args?: unknown) => {
    if (command === "mail_conversation") return Promise.resolve([older, newer]);
    if (command === "mail_details_batch") {
      const ids = (args as { ids: string[] }).ids;
      return Promise.resolve(
        ids.map((id) => ({
          id,
          detail: id === "turn-new" ? { ...selected, mail: newer } : null,
          error: null,
        })),
      );
    }
    return Promise.resolve([]);
  });
  const onPreviewsLoaded = vi.fn();
  const noop = vi.fn();
  await act(async () =>
    root.render(
      <ConversationReader
        selected={{ ...selected, mail: older }}
        revision={0}
        accounts={[]}
        demo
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
        onPreviewsLoaded={onPreviewsLoaded}
      />,
    ),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60));
  });
  expect(onPreviewsLoaded).toHaveBeenCalledWith(
    expect.arrayContaining([
      expect.objectContaining({
        id: "turn-old",
        conversationId: "conv-42",
        preview: "OK confirmed!",
        force: true,
      }),
    ]),
  );
});
