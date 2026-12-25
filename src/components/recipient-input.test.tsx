// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RecipientInput } from "./recipient-input";

let root: Root, host: HTMLDivElement;
let latestValue = "";
const suggestions = [
  { name: "Alice", email: "alice@example.com" },
  { name: "Alex", email: "alex@example.com" },
  { name: "Dominika Kotłowska", email: "dominika@terramar.pl" },
];
beforeEach(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  HTMLElement.prototype.scrollIntoView = vi.fn();
  latestValue = "first@example.com, al";
  function Harness() {
    const [value, setValue] = useState("first@example.com, al");
    latestValue = value;
    return (
      <RecipientInput
        id="recipient-test"
        value={value}
        onChange={setValue}
        suggestions={suggestions}
      />
    );
  }
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root.render(<Harness />));
  await act(async () =>
    (host.querySelector("input") as HTMLInputElement).focus(),
  );
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});
it("renders committed addresses as Apple Mail pills and completes the active suggestion by keyboard", async () => {
  const input = host.querySelector("input")!;
  expect(host.querySelectorAll(".recipient-token")).toHaveLength(1);
  expect(host.querySelector(".recipient-token-label")?.textContent).toBe(
    "first@example.com",
  );
  expect(input.value).toBe("al");
  expect(document.querySelector('[data-slot="command"]')).toBeTruthy();
  expect(
    document.getElementById(input.getAttribute("aria-controls")!),
  ).toBeTruthy();
  expect(
    document.getElementById(input.getAttribute("aria-activedescendant")!)
      ?.textContent,
  ).toContain("Alice");
  expect(document.activeElement).toBe(input);
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
    ),
  );
  expect(
    document.getElementById(input.getAttribute("aria-activedescendant")!)
      ?.textContent,
  ).toContain("Alex");
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
    ),
  );
  expect(latestValue).toBe('first@example.com, "Alex" <alex@example.com>');
  expect(
    [...host.querySelectorAll(".recipient-token-label")].map(
      (n) => n.textContent,
    ),
  ).toEqual(["first@example.com", "Alex"]);
  expect(input.value).toBe("");
  expect(input.getAttribute("aria-expanded")).toBe("false");
});
it("completes a pointer selection into a blue pill and closes the suggestion popup", async () => {
  const option = [...document.querySelectorAll("[cmdk-item]")].find((e) =>
    e.textContent?.includes("Alice"),
  )!;
  await act(async () => (option as HTMLElement).click());
  expect(latestValue).toBe('first@example.com, "Alice" <alice@example.com>');
  expect(
    [...host.querySelectorAll(".recipient-token-label")].map(
      (n) => n.textContent,
    ),
  ).toEqual(["first@example.com", "Alice"]);
  expect(host.querySelector("input")!.value).toBe("");
  expect(host.querySelector("input")!.getAttribute("aria-expanded")).toBe(
    "false",
  );
});
it("tokenizes typed addresses on Enter/blur, selects on first Backspace, removes on second Backspace, and edits on double-click", async () => {
  const input = host.querySelector("input")!;
  // Type an email matching a known suggestion display name and hit Enter
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!.call(input, "dominika@terramar.pl");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
    ),
  );
  expect(
    [...host.querySelectorAll(".recipient-token-label")].map(
      (n) => n.textContent,
    ),
  ).toEqual(["first@example.com", "Dominika Kotłowska"]);
  expect(input.value).toBe("");

  // First Backspace selects last pill; second Backspace deletes it
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Backspace", bubbles: true }),
    ),
  );
  expect(
    host
      .querySelectorAll(".recipient-token")[1]
      .classList.contains("is-selected"),
  ).toBe(true);
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Backspace", bubbles: true }),
    ),
  );
  expect(host.querySelectorAll(".recipient-token")).toHaveLength(1);

  // Double-clicking a chip puts it back into input for inline editing
  const firstChip = host.querySelector(".recipient-token")!;
  await act(async () => {
    firstChip.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  });
  expect(host.querySelectorAll(".recipient-token")).toHaveLength(0);
  expect(input.value).toBe("first@example.com");
});

it("disambiguates multiple recipients that share the same display name by showing their emails", async () => {
  const dupHost = document.createElement("div");
  document.body.append(dupHost);
  const dupRoot = createRoot(dupHost);
  try {
    await act(async () =>
      dupRoot.render(
        <RecipientInput
          id="dup-test"
          value='"ACME CORP" <alice@acme.test>, "ACME CORP" <bob@acme.test>, "Unique Name" <carol@acme.test>'
          onChange={() => {}}
          suggestions={[]}
        />,
      ),
    );
    expect(
      [...dupHost.querySelectorAll(".recipient-token-label")].map(
        (n) => n.textContent,
      ),
    ).toEqual(["alice@acme.test", "bob@acme.test", "Unique Name"]);
  } finally {
    await act(async () => dupRoot.unmount());
    dupHost.remove();
  }
});
