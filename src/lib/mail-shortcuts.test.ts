// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  composeShortcut,
  globalMailShortcut,
  mailShortcut,
} from "./mail-shortcuts";

function event(init: KeyboardEventInit): KeyboardEvent {
  return new KeyboardEvent("keydown", init);
}

describe("Apple Mail shortcut parity", () => {
  it("maps message action shortcuts including delete, archive, move, and print", () => {
    expect(mailShortcut(event({ key: "r", metaKey: true }))).toBe("reply");
    expect(
      mailShortcut(event({ key: "R", metaKey: true, shiftKey: true })),
    ).toBe("replyAll");
    expect(
      mailShortcut(event({ key: "F", metaKey: true, shiftKey: true })),
    ).toBe("forward");
    expect(
      mailShortcut(event({ key: "U", metaKey: true, shiftKey: true })),
    ).toBe("read");
    expect(
      mailShortcut(event({ key: "L", metaKey: true, shiftKey: true })),
    ).toBe("star");
    expect(
      mailShortcut(
        event({ key: "L", metaKey: true, shiftKey: true, altKey: true }),
      ),
    ).toBeUndefined();
    expect(mailShortcut(event({ key: "Backspace" }))).toBe("delete");
    expect(mailShortcut(event({ key: "Delete" }))).toBe("delete");
    expect(mailShortcut(event({ key: "Backspace", metaKey: true }))).toBe(
      "delete",
    );
    expect(
      mailShortcut(event({ key: "a", ctrlKey: true, metaKey: true })),
    ).toBe("archive");
    expect(
      mailShortcut(event({ key: "m", ctrlKey: true, metaKey: true })),
    ).toBe("move");
    expect(mailShortcut(event({ key: "p", metaKey: true }))).toBe("print");
  });

  it("maps global navigation shortcuts including macOS Option-key codes", () => {
    expect(globalMailShortcut(event({ key: "n", metaKey: true }))).toBe(
      "compose",
    );
    expect(
      globalMailShortcut(event({ key: "N", metaKey: true, shiftKey: true })),
    ).toBe("syncAll");
    expect(globalMailShortcut(event({ key: "l", metaKey: true }))).toBe(
      "toggleUnreadFilter",
    );
    // macOS emits 'ƒ' for ⌥⌘F; code remains 'KeyF'.
    expect(
      globalMailShortcut(
        event({ key: "ƒ", code: "KeyF", metaKey: true, altKey: true }),
      ),
    ).toBe("searchMailbox");
    expect(globalMailShortcut(event({ key: "k", metaKey: true }))).toBe(
      "searchMailbox",
    );
    // macOS emits 'ß' for ⌥⌘S; code remains 'KeyS'.
    expect(
      globalMailShortcut(
        event({ key: "ß", code: "KeyS", metaKey: true, altKey: true }),
      ),
    ).toBe("toggleSidebar");
    expect(
      globalMailShortcut(event({ key: "s", ctrlKey: true, metaKey: true })),
    ).toBe("toggleSidebar");
    expect(globalMailShortcut(event({ key: ",", metaKey: true }))).toBe(
      "settings",
    );
    expect(globalMailShortcut(event({ key: "/", metaKey: true }))).toBe(
      "shortcutsHelp",
    );
    expect(globalMailShortcut(event({ key: "1", metaKey: true }))).toBe(
      "mailbox1",
    );
    expect(
      globalMailShortcut(event({ key: "™", code: "Digit2", metaKey: true })),
    ).toBe("mailbox2");
    expect(globalMailShortcut(event({ key: "6", metaKey: true }))).toBe(
      "mailbox6",
    );
  });

  it("maps compose shortcuts including send, draft save, attach, format toggle, and Cc/Bcc", () => {
    expect(
      composeShortcut(event({ key: "D", metaKey: true, shiftKey: true })),
    ).toBe("send");
    expect(composeShortcut(event({ key: "Enter", metaKey: true }))).toBe("send");
    expect(composeShortcut(event({ key: "s", metaKey: true }))).toBe(
      "saveDraft",
    );
    expect(
      composeShortcut(event({ key: "A", metaKey: true, shiftKey: true })),
    ).toBe("attach");
    expect(
      composeShortcut(event({ key: "T", metaKey: true, shiftKey: true })),
    ).toBe("toggleFormat");
    // macOS emits '∫' for ⌥⌘B; code remains 'KeyB'.
    expect(
      composeShortcut(
        event({ key: "∫", code: "KeyB", metaKey: true, altKey: true }),
      ),
    ).toBe("toggleBcc");
  });
});
