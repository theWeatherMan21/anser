// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { Editor } from "@tiptap/core";
import { expect, it, vi } from "vitest";
import { richExtensions } from "../lib/rich-extensions";
import { RichToolbar } from "./rich-toolbar";
import { RichTableMenu } from "./rich-table-controls";
import { TooltipProvider } from "./ui/tooltip";

it("applies a low-frequency format only to the preserved selection and returns focus to the body", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = vi.fn();
  const originalRect = Range.prototype.getBoundingClientRect;
  const originalRects = Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 10, 10);
  Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
  const body = document.createElement("div"),
    toolbar = document.createElement("div");
  document.body.append(body, toolbar);
  const editor = new Editor({
    element: body,
    extensions: richExtensions(),
    content: "<p>selected remainder</p>",
  });
  const root = createRoot(toolbar);
  try {
    editor.commands.setTextSelection({ from: 1, to: 9 });
    await act(async () =>
      root.render(
        <TooltipProvider>
          <RichToolbar
            editor={editor}
            disabled={false}
            imageBusy={false}
            onImage={() => {}}
            onLink={() => {}}
            searchOpen={false}
            onSearchOpen={() => {}}
          />
        </TooltipProvider>,
      ),
    );
    expect(toolbar.querySelector('[aria-label="上标"]')).toBeNull();
    const more = toolbar.querySelector('[aria-label="更多格式"]')!;
    await act(async () =>
      more.dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      ),
    );
    const sup = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitemcheckbox"]'),
    ].find((item) => item.textContent?.trim() === "上标")!;
    expect(sup).toBeTruthy();
    await act(async () => sup.click());
    await vi.waitFor(() =>
      expect(document.activeElement).toBe(editor.view.dom),
    );
    expect(editor.getHTML()).toContain("<sup>selected</sup> remainder");
    expect(editor.state.selection.from).toBe(1);
    expect(editor.state.selection.to).toBe(9);
    expect(document.querySelector('[role="menu"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    editor.destroy();
    body.remove();
    toolbar.remove();
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
    Range.prototype.getBoundingClientRect = originalRect;
    Range.prototype.getClientRects = originalRects;
  }
});

it("inserts the table selected from the toolbar grid and edits its row", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const target = document.createElement("div");
  const toolbar = document.createElement("div");
  document.body.append(target, toolbar);
  const editor = new Editor({ element: target, extensions: richExtensions() });
  const root = createRoot(toolbar);
  const menu = () =>
    toolbar
      .querySelector('[aria-label="表格"]')!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      );
  const choose = (label: string) => {
    const item = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ].find(
      (node) =>
        (node.getAttribute("aria-label") || node.textContent?.trim()) === label,
    );
    expect(item).toBeTruthy();
    item!.click();
  };
  try {
    await act(async () =>
      root.render(
        <TooltipProvider>
          <RichTableMenu
            editor={editor}
            disabled={false}
            dialog={{ current: null }}
            onDialog={() => {}}
          />
        </TooltipProvider>,
      ),
    );
    await act(async () => {
      menu();
    });
    await act(async () => choose("插入 2 行 × 3 列"));
    expect(target.querySelectorAll("tr")).toHaveLength(2);
    expect(target.querySelectorAll("th")).toHaveLength(3);
    await act(async () => {
      menu();
    });
    await act(async () => choose("在下方插入行"));
    expect(target.querySelectorAll("tr")).toHaveLength(3);
  } finally {
    await act(async () => root.unmount());
    editor.destroy();
    target.remove();
    toolbar.remove();
  }
});

it("exposes font family, font size steppers, style marks, colors, and alignment directly on the toolbar", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const body = document.createElement("div");
  const toolbar = document.createElement("div");
  document.body.append(body, toolbar);
  const editor = new Editor({
    element: body,
    extensions: richExtensions(),
    content: "<p>Hello Mail</p>",
  });
  const root = createRoot(toolbar);
  try {
    editor.commands.setTextSelection({ from: 1, to: 11 });
    await act(async () =>
      root.render(
        <TooltipProvider>
          <RichToolbar
            editor={editor}
            disabled={false}
            imageBusy={false}
            onImage={() => {}}
            onLink={() => {}}
            searchOpen={false}
            onSearchOpen={() => {}}
          />
        </TooltipProvider>,
      ),
    );
    expect(toolbar.querySelector('[aria-label="正文字体"]')?.textContent).toContain("默认字体");
    expect(toolbar.querySelector('[aria-label="正文字号"]')?.textContent).toContain("14 pt");
    expect(toolbar.querySelector('[aria-label="加粗"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="斜体"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="下划线"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="删除线"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="字体颜色"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="高亮颜色"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="居中对齐"]')).toBeTruthy();

    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="放大字号"]')!.click(),
    );
    expect(editor.getHTML()).toContain("font-size: 16pt");

    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="缩小字号"]')!.click(),
    );
    expect(editor.getHTML()).toContain("font-size: 14pt");

    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="加粗"]')!.click(),
    );
    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="斜体"]')!.click(),
    );
    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="居中对齐"]')!.click(),
    );
    expect(editor.getHTML()).toContain("<strong><em>Hello Mail</em></strong>");
    expect(editor.getHTML()).toContain("text-align: center");

    // Verify full Apple Mail suite controls are visible directly on the bar
    expect(toolbar.querySelector('[aria-label="正文段落类型"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="两端对齐"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="任务列表"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="增加缩进"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="减少缩进"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="插入分割线"]')).toBeTruthy();

    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="增加缩进"]')!.click(),
    );
    expect(editor.getHTML()).toContain("margin-left: 24px");
    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="减少缩进"]')!.click(),
    );
    expect(editor.getHTML()).not.toContain("margin-left");

    // Open text color swatch popover and apply blue
    await act(async () =>
      toolbar.querySelector<HTMLButtonElement>('[aria-label="字体颜色"]')!.click(),
    );
    const blueSwatch = document.querySelector<HTMLButtonElement>(
      '.format-color-grid button[aria-label="蓝色"]',
    );
    expect(blueSwatch).toBeTruthy();
    await act(async () => blueSwatch!.click());
    expect(editor.getHTML()).toContain("color:");
  } finally {
    await act(async () => root.unmount());
    editor.destroy();
    body.remove();
    toolbar.remove();
  }
});

it("starts collapsed to a single primary row when defaultExpanded=false and toggles secondary tools", async () => {
  const body = document.createElement("div");
  const toolbar = document.createElement("div");
  document.body.append(body, toolbar);
  const editor = new Editor({
    element: body,
    extensions: richExtensions(),
    content: "<p>Compact toolbar</p>",
  });
  const root = createRoot(toolbar);
  try {
    await act(async () =>
      root.render(
        <TooltipProvider>
          <RichToolbar
            editor={editor}
            disabled={false}
            imageBusy={false}
            onImage={() => {}}
            onLink={() => {}}
            searchOpen={false}
            onSearchOpen={() => {}}
            defaultExpanded={false}
          />
        </TooltipProvider>,
      ),
    );
    expect(toolbar.querySelector('[aria-label="正文字体"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="正文字号"]')).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="加粗"]')).toBeTruthy();
    expect(toolbar.querySelector(".format-toolbar-secondary")).toBeNull();
    expect(toolbar.querySelector('[aria-label="居中对齐"]')).toBeNull();

    const toggle = toolbar.querySelector<HTMLButtonElement>(
      '[data-toolbar-toggle="more"]',
    )!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(toolbar.querySelector(".format-toolbar-secondary")).toBeTruthy();
    expect(toolbar.querySelector('[aria-label="居中对齐"]')).toBeTruthy();

    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toolbar.querySelector(".format-toolbar-secondary")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    editor.destroy();
    body.remove();
    toolbar.remove();
  }
});
