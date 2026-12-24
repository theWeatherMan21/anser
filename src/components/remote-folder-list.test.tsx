// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { RemoteFolderList } from "./remote-folder-list";
import type { RemoteFolder } from "../lib/types";

it("renders Gmail system folders beside inbox and selects their original paths", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onSelect = vi.fn();
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "INBOX",
      displayName: "收件箱",
      delimiter: "/",
      selectable: true,
      roles: ["inbox"],
    },
    {
      accountId: "a",
      name: "[Gmail]",
      displayName: "[Gmail]",
      delimiter: "/",
      selectable: false,
    },
    {
      accountId: "a",
      name: "[Gmail]/Important",
      displayName: "[Gmail]/重要邮件",
      delimiter: "/",
      selectable: true,
      roles: ["important"],
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected="[Gmail]/Important"
        unread={{ "[Gmail]/Important": { direct: 3, tree: 3 } }}
        onSelect={onSelect}
      />,
    ),
  );
  const items = [...host.querySelectorAll(".folder-item")];
  expect(items.map((item) => item.querySelector("span")?.textContent)).toEqual([
    "收件箱",
    "重要邮件",
  ]);
  expect(host.querySelector(".remote-folder-children")).toBeNull();
  expect(items[1].getAttribute("aria-current")).toBe("page");
  expect(items[1].textContent).toContain("3");
  await act(async () => (items[1] as HTMLElement).click());
  expect(onSelect).toHaveBeenCalledWith("[Gmail]/Important", false, "");
  await act(async () => root.unmount());
  host.remove();
});

it("uses an existing flagged folder as the account's starred view", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onSelect = vi.fn();
  const onSelectStarred = vi.fn();
  const onMarkRead = vi.fn();
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "INBOX",
      displayName: "收件箱",
      delimiter: "/",
      selectable: true,
      roles: ["inbox"],
    },
    {
      accountId: "a",
      name: "Flagged",
      displayName: "星标邮件",
      delimiter: "/",
      selectable: true,
      roles: ["flagged"],
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        starredSelected
        starredUnread={2}
        onSelect={onSelect}
        onSelectStarred={onSelectStarred}
        onMarkRead={onMarkRead}
      />,
    ),
  );
  const starred = [...host.querySelectorAll(".folder-item")].filter(
    (button) => button.querySelector("span")?.textContent === "星标邮件",
  );
  expect(starred).toHaveLength(1);
  expect(starred[0].getAttribute("aria-current")).toBe("page");
  expect(starred[0].textContent).toContain("2");
  await act(async () => (starred[0] as HTMLElement).click());
  expect(onSelectStarred).toHaveBeenCalledOnce();
  expect(onSelect).not.toHaveBeenCalled();
  await act(async () => {
    starred[0].dispatchEvent(
      new MouseEvent("contextmenu", {
        bubbles: true,
        cancelable: true,
        button: 2,
      }),
    );
  });
  const markRead = document.querySelector('[data-slot="context-menu-item"]');
  expect(markRead?.textContent).toBe("标记为已读");
  await act(async () => (markRead as HTMLElement).click());
  expect(onMarkRead).toHaveBeenCalledWith("", false, "", true);
  await act(async () => root.unmount());
  host.remove();
});

it("offers rename and delete only for selectable custom server folders", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onRenameFolder = vi.fn();
  const onDeleteFolder = vi.fn();
  const custom: RemoteFolder = {
    accountId: "a",
    name: "Projects",
    displayName: "Projects",
    delimiter: "/",
    selectable: true,
  };
  const sent: RemoteFolder = {
    accountId: "a",
    name: "Sent",
    displayName: "已发送",
    delimiter: "/",
    selectable: true,
    roles: ["sent"],
  };
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={[custom, sent]}
        selected=""
        onSelect={vi.fn()}
        onMarkRead={vi.fn()}
        onRenameFolder={onRenameFolder}
        onDeleteFolder={onDeleteFolder}
      />,
    ),
  );
  const buttons = [...host.querySelectorAll<HTMLElement>(".folder-item")];
  const customButton = buttons.find(
    (button) => button.querySelector("span")?.textContent === "Projects",
  )!;
  const sentButton = buttons.find(
    (button) => button.querySelector("span")?.textContent === "已发送",
  )!;
  const openMenu = async (button: HTMLElement) =>
    act(async () => {
      button.dispatchEvent(
        new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          button: 2,
        }),
      );
    });
  await openMenu(customButton);
  let items = [
    ...document.querySelectorAll<HTMLElement>(
      '[data-slot="context-menu-item"]',
    ),
  ];
  expect(items.map((item) => item.textContent?.trim())).toEqual([
    "标记为已读",
    "重命名远程文件夹",
    "删除远程文件夹…",
  ]);
  await act(async () => items[1].click());
  expect(onRenameFolder).toHaveBeenCalledWith(custom);
  await openMenu(customButton);
  items = [
    ...document.querySelectorAll<HTMLElement>(
      '[data-slot="context-menu-item"]',
    ),
  ];
  await act(async () => items[2].click());
  expect(onDeleteFolder).toHaveBeenCalledWith(custom);

  await openMenu(sentButton);
  items = [
    ...document.querySelectorAll<HTMLElement>(
      '[data-slot="context-menu-item"]',
    ),
  ];
  expect(items).toEqual([]);
  await act(async () => root.unmount());
  host.remove();
});

it("does not show unread badges for sent or drafts folders", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "INBOX",
      displayName: "收件箱",
      delimiter: "/",
      selectable: true,
      roles: ["inbox"],
    },
    {
      accountId: "a",
      name: "Sent",
      displayName: "已发送",
      delimiter: "/",
      selectable: true,
      roles: ["sent"],
    },
    {
      accountId: "a",
      name: "Drafts",
      displayName: "草稿",
      delimiter: "/",
      selectable: true,
      roles: ["drafts"],
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        unread={{
          INBOX: { direct: 2, tree: 2 },
          Sent: { direct: 3, tree: 3 },
          Drafts: { direct: 4, tree: 4 },
        }}
        onSelect={vi.fn()}
      />,
    ),
  );
  const buttons = [...host.querySelectorAll(".folder-item")];
  expect(buttons[0].textContent).toContain("2");
  expect(buttons[1].querySelector("em")).toBeNull();
  expect(buttons[2].querySelector("em")).toBeNull();
  await act(async () => root.unmount());
  host.remove();
});

it("does not offer mark-as-read for inbox, sent, or drafts folders", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "INBOX",
      displayName: "收件箱",
      delimiter: "/",
      selectable: true,
      roles: ["inbox"],
    },
    {
      accountId: "a",
      name: "Sent",
      displayName: "已发送",
      delimiter: "/",
      selectable: true,
      roles: ["sent"],
    },
    {
      accountId: "a",
      name: "Drafts",
      displayName: "草稿箱",
      delimiter: "/",
      selectable: true,
      roles: ["drafts"],
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        onSelect={vi.fn()}
        onMarkRead={vi.fn()}
      />,
    ),
  );
  for (const button of [...host.querySelectorAll(".folder-item")]) {
    await act(async () => {
      button.dispatchEvent(
        new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          button: 2,
        }),
      );
    });
    expect(
      document.querySelector('[data-slot="context-menu-item"]'),
    ).toBeNull();
  }
  await act(async () => root.unmount());
  host.remove();
});

it("拖动文件夹换位置：松手触发重排，并且不会顺带切换文件夹", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onSelect = vi.fn();
  const onReorder = vi.fn();
  const folders: RemoteFolder[] = ["Alpha", "Beta", "Gamma"].map((name) => ({
    accountId: "a",
    name,
    displayName: name,
    delimiter: null,
    selectable: true,
  }));
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        onSelect={onSelect}
        order={[]}
        onReorder={onReorder}
      />,
    ),
  );
  const rows = [...host.querySelectorAll<HTMLElement>(".remote-folder-row")];
  expect(rows).toHaveLength(3);
  // jsdom 没有布局，手动给每行 24px 高，方便命中判定。
  rows.forEach((row, index) => {
    row.getBoundingClientRect = () =>
      ({ top: index * 24, height: 24, bottom: index * 24 + 24 }) as DOMRect;
  });
  const fire = (type: string, node: Element, clientY: number) =>
    act(async () => {
      node.dispatchEvent(
        new MouseEvent(type, { bubbles: true, button: 0, clientY }),
      );
    });
  // 按住第一行往下拖到第三行上半部 → 插到 Gamma 前面。
  await fire("pointerdown", rows[0].querySelector(".folder-item")!, 12);
  await fire("pointermove", rows[0], 40);
  await fire("pointermove", rows[0], 50);
  await fire("pointerup", rows[0], 50);
  expect(onReorder).toHaveBeenCalledWith(["Beta", "Alpha", "Gamma"]);
  expect(onSelect).not.toHaveBeenCalled();
  await act(async () => root.unmount());
  host.remove();
});

it("给了自定义顺序就按顺序渲染，不被角色优先级和名称排序覆盖", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const folders: RemoteFolder[] = ["INBOX", "Jevon", "Marketing", "Notes"].map(
    (name) => ({
      accountId: "a",
      name,
      displayName: name === "INBOX" ? "收件箱" : name,
      delimiter: null,
      selectable: true,
      roles: name === "INBOX" ? ["inbox"] : undefined,
    }),
  );
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        onSelect={() => {}}
        order={["INBOX", "Marketing", "Jevon", "Notes"]}
        onReorder={() => {}}
      />,
    ),
  );
  expect(
    [...host.querySelectorAll(".folder-item")].map((b) => b.textContent?.trim()),
  ).toEqual(["收件箱", "Marketing", "Jevon", "Notes"]);
  await act(async () => root.unmount());
  host.remove();
});

it("R26：带子夹的父目录斜向拖动到同层后面，整棵子树一起移动且重建树保持新顺序", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onReorder = vi.fn();
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "Work",
      displayName: "Work",
      delimiter: "/",
      selectable: true,
    },
    {
      accountId: "a",
      name: "Work/Alpha",
      displayName: "Work/Alpha",
      delimiter: "/",
      selectable: true,
    },
    {
      accountId: "a",
      name: "Work/Beta",
      displayName: "Work/Beta",
      delimiter: "/",
      selectable: true,
    },
    {
      accountId: "a",
      name: "Personal",
      displayName: "Personal",
      delimiter: "/",
      selectable: true,
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        onSelect={() => {}}
        order={["Work", "Work/Alpha", "Work/Beta", "Personal"]}
        onReorder={onReorder}
      />,
    ),
  );
  const topRows = [
    ...host.querySelectorAll<HTMLElement>(
      '.remote-folder-row[data-folder-parent=""]',
    ),
  ];
  expect(topRows.map((r) => r.dataset.folderPath)).toEqual([
    "Work",
    "Personal",
  ]);
  topRows.forEach((row, index) => {
    row.getBoundingClientRect = () =>
      ({ top: index * 24, height: 24, bottom: index * 24 + 24 }) as DOMRect;
  });
  const fire = (type: string, node: Element, clientX: number, clientY: number) =>
    act(async () => {
      node.dispatchEvent(
        new MouseEvent(type, { bubbles: true, button: 0, clientX, clientY }),
      );
    });
  // 斜向拖动 Work（横向偏移 +6px，纵向拖到 Personal 下半部）→ Work 整棵子树移到 Personal 之后。
  await fire("pointerdown", topRows[0].querySelector(".folder-item")!, 20, 12);
  await fire("pointermove", topRows[0], 26, 44);
  await fire("pointerup", topRows[0], 26, 44);

  expect(onReorder).toHaveBeenCalledWith([
    "Personal",
    "Work",
    "Work/Alpha",
    "Work/Beta",
  ]);

  // 用持久化后的新顺序重渲染：Personal 必须在 Work 前面（不回弹）。
  const nextOrder = onReorder.mock.calls[0][0] as string[];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected=""
        onSelect={() => {}}
        order={nextOrder}
        onReorder={onReorder}
      />,
    ),
  );
  const afterTopRows = [
    ...host.querySelectorAll<HTMLElement>(
      '.remote-folder-row[data-folder-parent=""]',
    ),
  ];
  expect(afterTopRows.map((r) => r.dataset.folderPath)).toEqual([
    "Personal",
    "Work",
  ]);
  await act(async () => root.unmount());
  host.remove();
});

it("renders flat account-prefixed folder labels when accountPrefix is provided", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const folders: RemoteFolder[] = [
    {
      accountId: "a",
      name: "INBOX",
      displayName: "收件箱",
      delimiter: "/",
      selectable: true,
      roles: ["inbox"],
    },
    {
      accountId: "a",
      name: "Work",
      displayName: "Work",
      delimiter: "/",
      selectable: true,
    },
  ];
  await act(async () =>
    root.render(
      <RemoteFolderList
        folders={folders}
        selected="INBOX"
        accountPrefix="Network Management"
        accountColor={2}
        onSelect={() => {}}
      />,
    ),
  );
  const labels = [...host.querySelectorAll(".folder-item")].map(
    (el) => el.querySelector("span:not(.account-dot-inline)")?.textContent,
  );
  expect(labels).toEqual([
    "Network Management - 收件箱",
    "Network Management - Work",
  ]);
  expect(host.querySelector(".account-dot-inline")).toBeTruthy();
  await act(async () => root.unmount());
  host.remove();
});
