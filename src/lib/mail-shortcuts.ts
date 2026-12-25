import { shortcut } from "./platform";

export type MailShortcut =
  | "reply"
  | "replyAll"
  | "forward"
  | "read"
  | "star"
  | "delete"
  | "archive"
  | "move"
  | "print";

export type GlobalMailShortcut =
  | "compose"
  | "syncAll"
  | "toggleUnreadFilter"
  | "searchMailbox"
  | "toggleSidebar"
  | "settings"
  | "shortcutsHelp"
  | "mailbox1"
  | "mailbox2"
  | "mailbox3"
  | "mailbox4"
  | "mailbox5"
  | "mailbox6";

export type ComposeShortcut =
  | "send"
  | "saveDraft"
  | "attach"
  | "toggleFormat"
  | "toggleBcc"
  | "close";

function keyIs(event: KeyboardEvent, char: string, code: string) {
  return event.key.toLowerCase() === char || event.code === code;
}

function hasPrimaryMod(event: KeyboardEvent) {
  return event.metaKey || event.ctrlKey;
}

function hasBothCtrlMeta(event: KeyboardEvent) {
  return event.ctrlKey && event.metaKey;
}

// Reader actions follow macOS Apple Mail shortcuts; Ctrl is also accepted on Windows/browser preview.
export function mailShortcut(event: KeyboardEvent): MailShortcut | undefined {
  const key = event.key.toLowerCase();
  const code = event.code;

  // Delete / Backspace or ⌘⌫ moves to Trash (or restores in Trash).
  if (
    !event.altKey &&
    !event.shiftKey &&
    (key === "backspace" || key === "delete")
  ) {
    if (!event.metaKey && !event.ctrlKey) return "delete";
    if (key === "backspace" && !hasBothCtrlMeta(event)) return "delete";
  }

  // Apple Mail: ⌃⌘A Archive, ⌃⌘M Move to folder.
  if (hasBothCtrlMeta(event) && !event.altKey && !event.shiftKey) {
    if (keyIs(event, "a", "KeyA")) return "archive";
    if (keyIs(event, "m", "KeyM")) return "move";
    return;
  }

  if (!hasPrimaryMod(event) || event.altKey) return;
  if (keyIs(event, "r", "KeyR")) return event.shiftKey ? "replyAll" : "reply";
  if (!event.shiftKey && keyIs(event, "p", "KeyP")) return "print";
  if (!event.shiftKey) return;
  if (keyIs(event, "f", "KeyF") || (key === "f" && !code)) return "forward";
  if (keyIs(event, "u", "KeyU") || (key === "u" && !code)) return "read";
  if (keyIs(event, "l", "KeyL") || (key === "l" && !code)) return "star";
}

export function globalMailShortcut(
  event: KeyboardEvent,
): GlobalMailShortcut | undefined {
  // Apple Mail: ⌃⌘S Show/Hide Sidebar.
  if (hasBothCtrlMeta(event) && !event.altKey && !event.shiftKey) {
    if (keyIs(event, "s", "KeyS")) return "toggleSidebar";
    return;
  }

  if (!hasPrimaryMod(event)) return;

  // Option+Command shortcuts (match event.code for macOS Option-modified glyphs like ƒ / ß).
  if (event.altKey && !event.shiftKey) {
    if (keyIs(event, "f", "KeyF")) return "searchMailbox";
    if (keyIs(event, "s", "KeyS")) return "toggleSidebar";
    return;
  }

  if (event.altKey) return;

  if (event.shiftKey) {
    if (keyIs(event, "n", "KeyN")) return "syncAll";
    return;
  }

  if (keyIs(event, "n", "KeyN")) return "compose";
  if (keyIs(event, "l", "KeyL")) return "toggleUnreadFilter";
  if (keyIs(event, "k", "KeyK")) return "searchMailbox";
  if (keyIs(event, ",", "Comma")) return "settings";
  if (keyIs(event, "/", "Slash")) return "shortcutsHelp";

  for (const digit of [1, 2, 3, 4, 5, 6] as const) {
    if (event.key === String(digit) || event.code === `Digit${digit}`) {
      return `mailbox${digit}` as GlobalMailShortcut;
    }
  }
}

export function composeShortcut(
  event: KeyboardEvent,
): ComposeShortcut | undefined {
  // Alt+W (Option+W on macOS, where key may be "∑") closes the compose window.
  if (
    event.altKey &&
    !event.metaKey &&
    !event.ctrlKey &&
    !event.shiftKey &&
    keyIs(event, "w", "KeyW")
  ) {
    return "close";
  }

  if (!hasPrimaryMod(event)) return;

  // Cmd+W / Ctrl+W closes the compose window (not the entire app window).
  if (!event.altKey && !event.shiftKey && keyIs(event, "w", "KeyW")) {
    return "close";
  }

  // Apple Mail: ⌥⌘B Show/Hide Cc & Bcc fields.
  if (event.altKey && !event.shiftKey && keyIs(event, "b", "KeyB")) {
    return "toggleBcc";
  }

  if (event.altKey) return;

  if (event.shiftKey) {
    if (keyIs(event, "d", "KeyD")) return "send";
    if (keyIs(event, "a", "KeyA")) return "attach";
    if (keyIs(event, "t", "KeyT")) return "toggleFormat";
    return;
  }

  if (event.key === "Enter") return "send";
  if (keyIs(event, "s", "KeyS")) return "saveDraft";
}

export const mailShortcutKeys = {
  get reply() {
    return shortcut("⌘R");
  },
  get replyAll() {
    return shortcut("⌘⇧R");
  },
  get forward() {
    return shortcut("⌘⇧F");
  },
  get read() {
    return shortcut("⌘⇧U");
  },
  get star() {
    return shortcut("⌘⇧L");
  },
  get delete() {
    return shortcut("⌫");
  },
  get archive() {
    return shortcut("⌃⌘A");
  },
  get move() {
    return shortcut("⌃⌘M");
  },
  get print() {
    return shortcut("⌘P");
  },
  get compose() {
    return shortcut("⌘N");
  },
  get syncAll() {
    return shortcut("⌘⇧N");
  },
  get toggleUnreadFilter() {
    return shortcut("⌘L");
  },
  get searchMailbox() {
    return shortcut("⌥⌘F");
  },
  get toggleSidebar() {
    return shortcut("⌥⌘S");
  },
  get settings() {
    return shortcut("⌘,");
  },
  get shortcutsHelp() {
    return shortcut("⌘/");
  },
  get send() {
    return shortcut("⌘⇧D");
  },
  get saveDraft() {
    return shortcut("⌘S");
  },
  get attach() {
    return shortcut("⌘⇧A");
  },
  get toggleFormat() {
    return shortcut("⌘⇧T");
  },
  get toggleBcc() {
    return shortcut("⌥⌘B");
  },
  get closeCompose() {
    return shortcut("⌥W");
  },
  get bold() {
    return shortcut("⌘B");
  },
  get italic() {
    return shortcut("⌘I");
  },
  get underline() {
    return shortcut("⌘U");
  },
  get strike() {
    return shortcut("⌘⇧X");
  },
  get bigger() {
    return shortcut("⌘+");
  },
  get smaller() {
    return shortcut("⌘-");
  },
  get link() {
    return shortcut("⌘K");
  },
  get alignLeft() {
    return shortcut("⌘{");
  },
  get alignCenter() {
    return shortcut("⌘|");
  },
  get alignRight() {
    return shortcut("⌘}");
  },
  get quoteIncrease() {
    return shortcut("⌘'");
  },
  get quoteDecrease() {
    return shortcut("⌥⌘'");
  },
  get find() {
    return shortcut("⌘F");
  },
  get undo() {
    return shortcut("⌘Z");
  },
  get redo() {
    return shortcut("⌘⇧Z");
  },
} as const;
