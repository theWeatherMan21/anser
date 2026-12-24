// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import {
  ComposeDefaultsSettings,
  SYSTEM_COMPOSE_DEFAULTS,
  type ReadingComposeDefaults,
} from "./compose-defaults-settings";

async function flush() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
}

it("renders reading/compose defaults, updates preview lines, colors, and resets", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onChange = vi.fn();

  const custom: ReadingComposeDefaults = {
    previewLines: 2,
    fontFamily: "Georgia, serif",
    fontSize: 16,
    textColor: "#1e3a8a",
    lineHeight: "1.85",
  };

  await act(async () => {
    root.render(
      <ComposeDefaultsSettings
        value={custom}
        ready
        saving={false}
        onChange={onChange}
      />,
    );
  });

  const preview = host.querySelector<HTMLElement>(".compose-defaults-preview")!;
  expect(preview).toBeTruthy();
  expect(preview.style.fontSize).toBe("16pt");
  expect(preview.style.lineHeight).toBe("1.85");

  // Select preview lines = 4
  const fourToggle = [
    ...host.querySelectorAll<HTMLButtonElement>("button"),
  ].find((btn) => btn.getAttribute("role") === "radio" && btn.textContent?.includes("4"));
  expect(fourToggle).toBeTruthy();
  await act(async () => {
    fourToggle!.click();
  });
  await flush();
  expect(onChange).toHaveBeenCalledWith({ ...custom, previewLines: 4 });

  // Click a color swatch (#007aff)
  const blueSwatch = [
    ...host.querySelectorAll<HTMLButtonElement>(".format-color-swatch"),
  ].find((btn) =>
    btn.style.backgroundColor.includes("0, 122, 255") ||
    btn.style.backgroundColor.toLowerCase() === "#007aff",
  );
  expect(blueSwatch).toBeTruthy();
  await act(async () => {
    blueSwatch!.click();
  });
  expect(onChange).toHaveBeenCalledWith({ ...custom, textColor: "#007aff" });

  // Reset button restores system defaults
  const resetBtn = [
    ...host.querySelectorAll<HTMLButtonElement>("button"),
  ].find((btn) => btn.textContent?.includes("恢复") || btn.textContent?.toLowerCase().includes("reset"));
  expect(resetBtn).toBeTruthy();
  await act(async () => {
    resetBtn!.click();
  });
  expect(onChange).toHaveBeenCalledWith(SYSTEM_COMPOSE_DEFAULTS);

  await act(async () => root.unmount());
  host.remove();
});
