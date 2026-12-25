import type { Mail } from "./types";

export type MailDropKind =
  | "remote"
  | "local-folder"
  | "archive"
  | "starred"
  | "trash"
  | "tag";

export type MailDropTarget = {
  element: HTMLElement;
  kind: MailDropKind;
  label: string;
  accountId?: string;
  folder?: string;
  tag?: string;
  selectable?: boolean;
  hasError?: boolean;
};

export type MailDropEvaluation = {
  valid: boolean;
  mode: "move" | "copy" | "local-folder" | "archive" | "star" | "trash" | "tag";
  eligibleMails: Mail[];
};

const DROP_KINDS = new Set<string>([
  "remote",
  "local-folder",
  "archive",
  "starred",
  "trash",
  "tag",
]);

export function parseMailDropTarget(el: HTMLElement): MailDropTarget | null {
  const kind = el.dataset.mailDropKind;
  if (!kind || !DROP_KINDS.has(kind)) return null;
  return {
    element: el,
    kind: kind as MailDropKind,
    label: el.dataset.mailDropLabel || el.textContent?.trim() || "",
    accountId: el.dataset.mailDropAccount || undefined,
    folder: el.dataset.mailDropFolder || undefined,
    tag: el.dataset.mailDropTag || undefined,
    selectable:
      el.dataset.mailDropSelectable === undefined
        ? true
        : el.dataset.mailDropSelectable === "true",
    hasError: el.dataset.mailDropError === "true",
  };
}

export function findMailDropTarget(
  x: number,
  y: number,
): MailDropTarget | null {
  const elements: Element[] =
    typeof document.elementsFromPoint === "function"
      ? document.elementsFromPoint(x, y)
      : typeof document.elementFromPoint === "function"
        ? [document.elementFromPoint(x, y)].filter((e): e is Element => !!e)
        : [];
  for (const raw of elements) {
    const host = (raw as HTMLElement).closest?.<HTMLElement>(
      "[data-mail-drop-kind]",
    );
    if (!host) continue;
    const parsed = parseMailDropTarget(host);
    if (parsed) return parsed;
  }
  return null;
}

export function findDragExpandElement(x: number, y: number): HTMLElement | null {
  const elements: Element[] =
    typeof document.elementsFromPoint === "function"
      ? document.elementsFromPoint(x, y)
      : typeof document.elementFromPoint === "function"
        ? [document.elementFromPoint(x, y)].filter((e): e is Element => !!e)
        : [];
  for (const raw of elements) {
    const host = (raw as HTMLElement).closest?.<HTMLElement>(
      "[data-mail-drag-expand]",
    );
    if (host) return host;
  }
  return null;
}

export function evaluateMailDrop(
  target: MailDropTarget,
  mails: Mail[],
  copyMode: boolean,
  currentRemoteFolder?: string,
): MailDropEvaluation {
  if (!mails.length) {
    return { valid: false, mode: "move", eligibleMails: [] };
  }
  switch (target.kind) {
    case "remote": {
      const mode = copyMode ? "copy" : "move";
      if (!target.accountId || !target.folder || !target.selectable || target.hasError) {
        return { valid: false, mode, eligibleMails: [] };
      }
      const targetLower = target.folder.toLowerCase();
      const eligible = mails.filter((m) => {
        if (m.accountId !== target.accountId) return false;
        if (
          mode === "move" &&
          currentRemoteFolder &&
          currentRemoteFolder.toLowerCase() === targetLower
        ) {
          return false;
        }
        if (
          mode === "move" &&
          !currentRemoteFolder &&
          m.sourceFolder &&
          m.sourceFolder.toLowerCase() === targetLower
        ) {
          return false;
        }
        return true;
      });
      return { valid: eligible.length > 0, mode, eligibleMails: eligible };
    }
    case "local-folder": {
      if (!target.folder) {
        return { valid: false, mode: "local-folder", eligibleMails: [] };
      }
      const eligible = mails.filter((m) => m.localFolder !== target.folder);
      return {
        valid: eligible.length > 0,
        mode: "local-folder",
        eligibleMails: eligible,
      };
    }
    case "archive": {
      return { valid: true, mode: "archive", eligibleMails: mails };
    }
    case "starred": {
      const eligible = mails.filter((m) => !m.starred);
      return {
        valid: true,
        mode: "star",
        eligibleMails: eligible.length ? eligible : mails,
      };
    }
    case "trash": {
      const eligible = mails.filter((m) => !m.trashed);
      return {
        valid: eligible.length > 0,
        mode: "trash",
        eligibleMails: eligible,
      };
    }
    case "tag": {
      if (!target.tag) {
        return { valid: false, mode: "tag", eligibleMails: [] };
      }
      return { valid: true, mode: "tag", eligibleMails: mails };
    }
  }
}

/**
 * Apple Mail Shift+Click / Shift+Arrow contiguous selection helper.
 * Preserves the original anchor so repeated Shift+Click adjusts the range cleanly.
 */
export function computeRangeSelection(
  messages: Array<Pick<Mail, "id">>,
  anchorId: string | null | undefined,
  targetId: string,
): string[] {
  const targetIdx = messages.findIndex((m) => m.id === targetId);
  if (targetIdx < 0) return [];
  const anchorIdx = anchorId
    ? messages.findIndex((m) => m.id === anchorId)
    : -1;
  if (anchorIdx < 0) return [targetId];
  const start = Math.min(anchorIdx, targetIdx);
  const end = Math.max(anchorIdx, targetIdx);
  return messages.slice(start, end + 1).map((m) => m.id);
}

/**
 * Apple Mail Cmd+Click toggle selection helper.
 * When starting from a single opened/selected message (`checked` is empty) and
 * Cmd+Clicking a second row, both the current message and clicked row become selected.
 */
export function computeCmdClickSelection(
  currentChecked: string[],
  selectedId: string | null | undefined,
  clickedId: string,
): string[] {
  if (currentChecked.length === 0) {
    if (selectedId && selectedId !== clickedId) {
      return [selectedId, clickedId];
    }
    return [clickedId];
  }
  if (currentChecked.includes(clickedId)) {
    return currentChecked.filter((id) => id !== clickedId);
  }
  return [...currentChecked, clickedId];
}
