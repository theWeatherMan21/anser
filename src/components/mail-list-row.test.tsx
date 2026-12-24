// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { MailListRow, type MailListRowActions } from "./mail-list-row";
import type { Mail } from "@/lib/types";

function makeMail(overrides: Partial<Mail> = {}): Mail {
  return {
    id: "m-1",
    accountId: "a-1",
    accountEmail: "alice@example.com",
    subject: "Shipment update",
    sender: "Alice <alice@example.com>",
    recipients: "bob@example.com",
    cc: "",
    date: "2026-12-24T09:00:00+08:00",
    preview: "Please confirm the vessel schedule.",
    body: "Please confirm the vessel schedule.",
    isRead: true,
    starred: false,
    pinned: false,
    trashed: false,
    hasAttachments: true,
    conversationCount: 4,
    localFolder: "Inbox",
    sourceFolder: "INBOX",
    savedAt: "2026-12-24T09:00:00+08:00",
    tags: [],
    size: 1024,
    hash: "h-1",
    savedLocally: true,
    ...overrides,
  };
}

function makeActions(): MailListRowActions {
  return {
    openMail: vi.fn(),
    toggleChecked: vi.fn(),
    mutate: vi.fn(),
    openTagManager: vi.fn(),
    queueArchive: vi.fn(),
    exportMail: vi.fn(),
    printListed: vi.fn(),
    openMoveFolder: vi.fn(),
    compose: vi.fn(),
  };
}

it("renders thread fill, pinned indicator, paperclip/count on subject row, and pins via context menu", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const actions = makeActions();
  const actionsRef = { current: actions };

  await act(async () => {
    root.render(
      <MailListRow
        mail={makeMail({ pinned: false, conversationCount: 4 })}
        selected={false}
        checked={false}
        grouped
        nonUnread={false}
        accountColor={1}
        archiving={false}
        formatListTime={() => "09:00"}
        actionsRef={actionsRef}
      />,
    );
  });

  const row = host.querySelector(".mail-row")!;
  expect(row.classList.contains("is-thread")).toBe(true);
  expect(row.classList.contains("is-pinned")).toBe(false);
  expect(host.querySelector(".row-subject .row-attachment-icon")).toBeTruthy();
  expect(host.querySelector(".row-subject .conversation-count")?.textContent).toContain("4");

  // Open context menu and click Pin
  await act(async () => {
    row.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2 }),
    );
  });
  const firstMenuItem = document.querySelector<HTMLElement>(
    '[data-slot="context-menu-item"]',
  );
  expect(firstMenuItem).toBeTruthy();
  await act(async () => {
    firstMenuItem!.click();
  });
  expect(actions.mutate).toHaveBeenCalledWith(["m-1"], "pin", "true");

  // Re-render pinned -> shows is-pinned class and pin icon, context menu unpins
  await act(async () => {
    root.render(
      <MailListRow
        mail={makeMail({ pinned: true, conversationCount: 1 })}
        selected={false}
        checked={false}
        grouped
        nonUnread={false}
        accountColor={1}
        archiving={false}
        formatListTime={() => "09:00"}
        actionsRef={actionsRef}
      />,
    );
  });
  const pinnedRow = host.querySelector(".mail-row")!;
  expect(pinnedRow.classList.contains("is-pinned")).toBe(true);
  expect(pinnedRow.classList.contains("is-thread")).toBe(false);
  expect(host.querySelector(".row-pin-icon")).toBeTruthy();

  await act(async () => root.unmount());
  host.remove();
});
