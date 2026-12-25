// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  computeCmdClickSelection,
  computeRangeSelection,
  evaluateMailDrop,
  parseMailDropTarget,
  type MailDropTarget,
} from "./mail-drag";
import type { Mail } from "./types";

function makeMail(overrides: Partial<Mail> = {}): Mail {
  return {
    id: "m-1",
    accountId: "acc-1",
    accountEmail: "me@example.com",
    subject: "Quote",
    sender: "Alice <alice@example.com>",
    recipients: "me@example.com",
    cc: "",
    date: "2026-12-25T10:00:00+08:00",
    preview: "Hello",
    body: "Hello",
    isRead: false,
    starred: false,
    pinned: false,
    trashed: false,
    hasAttachments: false,
    conversationCount: 1,
    localFolder: "",
    sourceFolder: "INBOX",
    savedAt: "2026-12-25T10:00:00+08:00",
    tags: [],
    size: 512,
    hash: "h-1",
    savedLocally: true,
    ...overrides,
  };
}

describe("Apple Mail drag-and-drop & multi-selection helpers", () => {
  it("evaluates remote folder move vs Option+copy and blocks cross-account or same-folder moves", () => {
    const el = document.createElement("div");
    const target: MailDropTarget = {
      element: el,
      kind: "remote",
      label: "Projects",
      accountId: "acc-1",
      folder: "Projects",
      selectable: true,
      hasError: false,
    };

    const m1 = makeMail({ id: "m-1", accountId: "acc-1", sourceFolder: "INBOX" });
    const m2 = makeMail({ id: "m-2", accountId: "acc-2", sourceFolder: "INBOX" });
    const m3 = makeMail({ id: "m-3", accountId: "acc-1", sourceFolder: "Projects" });

    // Move ignores different-account & already-in-target messages
    const moveRes = evaluateMailDrop(target, [m1, m2, m3], false);
    expect(moveRes.valid).toBe(true);
    expect(moveRes.mode).toBe("move");
    expect(moveRes.eligibleMails.map((m) => m.id)).toEqual(["m-1"]);

    // Option+Drag switches to copy mode and allows copying even from same folder if desired
    const copyRes = evaluateMailDrop(target, [m1, m2], true);
    expect(copyRes.valid).toBe(true);
    expect(copyRes.mode).toBe("copy");
    expect(copyRes.eligibleMails.map((m) => m.id)).toEqual(["m-1"]);

    // Pure cross-account drop is rejected
    expect(evaluateMailDrop(target, [m2], false).valid).toBe(false);

    // Unselectable or quarantined folder is rejected
    expect(
      evaluateMailDrop({ ...target, selectable: false }, [m1], false).valid,
    ).toBe(false);
    expect(
      evaluateMailDrop({ ...target, hasError: true }, [m1], false).valid,
    ).toBe(false);
  });

  it("evaluates local folder, starred, trash, archive, and tag drop targets", () => {
    const el = document.createElement("div");
    const m = makeMail({ localFolder: "Work", trashed: false, starred: false });

    expect(
      evaluateMailDrop(
        { element: el, kind: "local-folder", folder: "Archive", label: "Archive" },
        [m],
        false,
      ).valid,
    ).toBe(true);
    expect(
      evaluateMailDrop(
        { element: el, kind: "local-folder", folder: "Work", label: "Work" },
        [m],
        false,
      ).valid,
    ).toBe(false);
    expect(
      evaluateMailDrop({ element: el, kind: "starred", label: "Starred" }, [m], false),
    ).toMatchObject({ valid: true, mode: "star" });
    expect(
      evaluateMailDrop({ element: el, kind: "trash", label: "Trash" }, [m], false),
    ).toMatchObject({ valid: true, mode: "trash" });
    expect(
      evaluateMailDrop({ element: el, kind: "tag", tag: "VIP", label: "VIP" }, [m], false),
    ).toMatchObject({ valid: true, mode: "tag" });
  });

  it("parses drop target metadata from DOM dataset attributes", () => {
    const el = document.createElement("div");
    el.dataset.mailDropKind = "remote";
    el.dataset.mailDropAccount = "acc-1";
    el.dataset.mailDropFolder = "Jevon";
    el.dataset.mailDropLabel = "Jevon 组";
    el.dataset.mailDropSelectable = "true";
    el.dataset.mailDropError = "false";

    expect(parseMailDropTarget(el)).toMatchObject({
      kind: "remote",
      accountId: "acc-1",
      folder: "Jevon",
      label: "Jevon 组",
      selectable: true,
      hasError: false,
    });
  });

  it("computes Apple Mail Shift+Click range selection and Cmd+Click toggle selection", () => {
    const list = [{ id: "a" }, { id: "b" }, { id: "c" }, { id: "d" }];
    expect(computeRangeSelection(list, "b", "d")).toEqual(["b", "c", "d"]);
    expect(computeRangeSelection(list, "d", "b")).toEqual(["b", "c", "d"]);

    // Starting from opened message "a", Cmd+Click "c" selects both "a" and "c"
    expect(computeCmdClickSelection([], "a", "c")).toEqual(["a", "c"]);
    // Cmd+Click "c" again removes it
    expect(computeCmdClickSelection(["a", "c"], "a", "c")).toEqual(["a"]);
    // Cmd+Click "d" adds it
    expect(computeCmdClickSelection(["a"], "a", "d")).toEqual(["a", "d"]);
  });
});
