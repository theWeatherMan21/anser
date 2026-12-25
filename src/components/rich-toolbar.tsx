import { t } from "@/lib/i18n";
import { mailShortcutKeys } from "@/lib/mail-shortcuts";
import { Fragment, useState } from "react";
import type { Editor } from "@tiptap/core";
import { useEditorState } from "@tiptap/react";
import {
  Check,
  ChevronDown,
  ChevronUp,
  Heading,
  IndentDecrease,
  IndentIncrease,
  List,
  ListOrdered,
  ListTodo,
  Bold,
  Italic,
  Underline,
  Strikethrough,
  Code,
  SquareCode,
  Quote,
  Link,
  Undo2,
  Redo2,
  ImagePlus,
  LoaderCircle,
  Superscript,
  Subscript,
  AlignLeft,
  AlignCenter,
  AlignRight,
  AlignJustify,
  Baseline,
  Highlighter,
  RemoveFormatting,
  Minus,
  MoreHorizontal,
  Plus,
} from "lucide-react";
import { Button } from "./ui/button";
import { Tooltip, TooltipTrigger, TooltipContent } from "./ui/tooltip";
import { Toggle } from "./ui/toggle";
import { Separator } from "./ui/separator";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover";
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuCheckboxItem,
} from "./ui/dropdown-menu";
import { BODY_FONTS, BODY_SIZES, stepFontSize } from "@/lib/rich-body";
import { native, isDemo } from "@/lib/api";
import { RichSearch } from "./rich-search";

// Apple Mail-style 18-color text swatch grid (6 columns × 3 rows)
const textColorSwatches = [
  {
    get label() {
      return t("compose.toolbar.black");
    },
    value: "#1d1d1f",
  },
  {
    get label() {
      return t("compose.toolbar.colorDarkGrey");
    },
    value: "#48484a",
  },
  {
    get label() {
      return t("compose.toolbar.grey");
    },
    value: "#6e6e73",
  },
  {
    get label() {
      return t("compose.toolbar.colorLightGrey");
    },
    value: "#aeaeb2",
  },
  {
    get label() {
      return t("compose.toolbar.colorSlate");
    },
    value: "#475569",
  },
  {
    get label() {
      return t("compose.toolbar.colorWhite");
    },
    value: "#ffffff",
  },
  {
    get label() {
      return t("compose.toolbar.colorDarkRed");
    },
    value: "#9b1c1c",
  },
  {
    get label() {
      return t("compose.toolbar.red");
    },
    value: "#ff3b30",
  },
  {
    get label() {
      return t("compose.toolbar.orange");
    },
    value: "#ff9500",
  },
  {
    get label() {
      return t("compose.toolbar.colorAmber");
    },
    value: "#d4a017",
  },
  {
    get label() {
      return t("compose.toolbar.colorBrown");
    },
    value: "#8b5e3c",
  },
  {
    get label() {
      return t("compose.toolbar.colorRose");
    },
    value: "#e11d48",
  },
  {
    get label() {
      return t("compose.toolbar.green");
    },
    value: "#1e7b34",
  },
  {
    get label() {
      return t("compose.toolbar.colorTeal");
    },
    value: "#0d9488",
  },
  {
    get label() {
      return t("compose.toolbar.blue");
    },
    value: "#007aff",
  },
  {
    get label() {
      return t("compose.toolbar.colorNavy");
    },
    value: "#1e3a8a",
  },
  {
    get label() {
      return t("compose.toolbar.colorIndigo");
    },
    value: "#5856d6",
  },
  {
    get label() {
      return t("compose.toolbar.purple");
    },
    value: "#af52de",
  },
];

// 12-color highlight swatch grid (6 columns × 2 rows)
const highlightSwatches = [
  {
    get label() {
      return t("compose.toolbar.yellow");
    },
    value: "#fff59d",
  },
  {
    get label() {
      return t("compose.toolbar.colorLime");
    },
    value: "#dcfce7",
  },
  {
    get label() {
      return t("compose.toolbar.colorMint");
    },
    value: "#b9f6ca",
  },
  {
    get label() {
      return t("compose.toolbar.colorCyan");
    },
    value: "#cffafe",
  },
  {
    get label() {
      return t("compose.toolbar.colorSky");
    },
    value: "#bae6fd",
  },
  {
    get label() {
      return t("compose.toolbar.blue");
    },
    value: "#bbdefb",
  },
  {
    get label() {
      return t("compose.toolbar.orange");
    },
    value: "#ffe0b2",
  },
  {
    get label() {
      return t("compose.toolbar.colorPeach");
    },
    value: "#fed7aa",
  },
  {
    get label() {
      return t("compose.toolbar.pink");
    },
    value: "#f8bbd0",
  },
  {
    get label() {
      return t("compose.toolbar.colorLavender");
    },
    value: "#ede9fe",
  },
  {
    get label() {
      return t("compose.toolbar.purple");
    },
    value: "#e1bee7",
  },
  {
    get label() {
      return t("compose.toolbar.colorCream");
    },
    value: "#f5f5f4",
  },
];

function isLightColor(hex: string) {
  const clean = hex.replace("#", "");
  if (clean.length !== 6) return true;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return r * 0.299 + g * 0.587 + b * 0.114 > 170;
}

const TOOLBAR_EXPANDED_KEY = "anser-compose-toolbar-expanded";

export function RichToolbar({
  editor,
  disabled,
  imageBusy,
  onImage,
  onLink,
  searchOpen,
  onSearchOpen,
  assistantAction,
  bodyActions,
  tableAction,
  defaultFontFamily = "",
  defaultFontSize = 14,
  defaultExpanded = true,
  persistExpanded = false,
}: {
  editor: Editor;
  disabled: boolean;
  imageBusy: boolean;
  onImage: () => void;
  onLink: () => void;
  searchOpen: boolean;
  onSearchOpen: (open: boolean) => void;
  assistantAction?: React.ReactNode;
  bodyActions?: React.ReactNode;
  tableAction?: React.ReactNode;
  defaultFontFamily?: string;
  defaultFontSize?: number;
  defaultExpanded?: boolean;
  persistExpanded?: boolean;
}) {
  const [textColorOpen, setTextColorOpen] = useState(false);
  const [highlightOpen, setHighlightOpen] = useState(false);
  const [toolsExpanded, setToolsExpanded] = useState(() => {
    if (persistExpanded) {
      try {
        const stored =
          typeof localStorage !== "undefined"
            ? localStorage.getItem(TOOLBAR_EXPANDED_KEY)
            : null;
        if (stored === "1") return true;
        if (stored === "0") return false;
      } catch {
        // ignore storage errors
      }
    }
    return defaultExpanded;
  });
  function toggleToolsExpanded() {
    setToolsExpanded((prev) => {
      const next = !prev;
      if (persistExpanded) {
        try {
          localStorage.setItem(TOOLBAR_EXPANDED_KEY, next ? "1" : "0");
        } catch {
          // ignore storage errors
        }
      }
      return next;
    });
  }
  const state = useEditorState({
    editor,
    selector: ({ editor }) => ({
      color: editor.getAttributes("textStyle").color || "",
      font:
        editor.getAttributes("textStyle").fontFamily ||
        defaultFontFamily ||
        "default",
      size:
        editor.getAttributes("textStyle").fontSize ||
        `${defaultFontSize || 14}pt`,
      heading: editor.getAttributes("heading").level || "paragraph",
      list: editor.isActive("taskList")
        ? "task"
        : editor.isActive("bulletList")
          ? "bullet"
          : editor.isActive("orderedList")
            ? "ordered"
            : "none",
      align:
        ["left", "center", "right", "justify"].find((textAlign) =>
          editor.isActive({ textAlign }),
        ) || "left",
      bold: editor.isActive("bold"),
      italic: editor.isActive("italic"),
      underline: editor.isActive("underline"),
      strike: editor.isActive("strike"),
      code: editor.isActive("code"),
      quote: editor.isActive("blockquote"),
      codeBlock: editor.isActive("codeBlock"),
      sup: editor.isActive("superscript"),
      sub: editor.isActive("subscript"),
      link: editor.isActive("link"),
      highlight: editor.isActive("highlight"),
      highlightColor: editor.getAttributes("highlight").color || "",
      undo: editor.can().undo(),
      redo: editor.can().redo(),
    }),
  });

  const focus = (event: Event) => {
    event.preventDefault();
    if (
      editor.isDestroyed ||
      document.querySelector(
        '[data-slot="dropdown-menu-content"][data-state="open"]',
      )
    )
      return;
    editor.view.focus();
  };

  const normalizeFont = (font: string) =>
    font.replace(/["']/g, "").replace(/\s+/g, "").toLowerCase();
  const activeFont = BODY_FONTS.find(
    (item) => normalizeFont(item.value) === normalizeFont(state.font),
  );
  const fontOptions = [
    {
      value: "default",
      label: t("compose.toolbar.defaultFont"),
      group: undefined as string | undefined,
    },
    ...BODY_FONTS.map((item) => ({
      ...item,
      group: t(item.group),
      label: t(item.label),
    })),
    ...(state.font !== "default" && !activeFont
      ? [
          {
            value: state.font,
            label: t("compose.toolbar.originalFont"),
            group: undefined as string | undefined,
          },
        ]
      : []),
  ];
  const currentFontLabel =
    fontOptions.find(
      (option) => option.value === (activeFont?.value || state.font),
    )?.label || t("compose.toolbar.defaultFont");

  const sizeOptions = [
    ...BODY_SIZES.map((size) => ({
      value: `${size}pt`,
      label: `${size} pt`,
    })),
    ...(!BODY_SIZES.some((size) => `${size}pt` === state.size)
      ? [{ value: state.size, label: state.size }]
      : []),
  ];
  const currentSizeLabel =
    sizeOptions.find((option) => option.value === state.size)?.label ||
    state.size;

  const headingOptions = [
    { value: "paragraph", label: t("common.body") },
    ...[1, 2, 3, 4].map((level) => ({
      value: String(level),
      label: t("compose.toolbar.heading", { value0: level }),
    })),
  ];
  const currentHeadingLabel =
    headingOptions.find((option) => option.value === String(state.heading))
      ?.label || t("common.body");

  // Low-frequency marks stay inside the More menu (preserves existing Superscript test contract).
  const overflowMarks = [
    {
      label: t("compose.toolbar.inlineCode"),
      icon: Code,
      active: state.code,
      run: () => editor.chain().focus().toggleCode().run(),
    },
    {
      label: t("compose.toolbar.codeBlock"),
      icon: SquareCode,
      active: state.codeBlock,
      run: () => editor.chain().focus().toggleCodeBlock().run(),
    },
    {
      label: t("compose.toolbar.superscript"),
      icon: Superscript,
      active: state.sup,
      run: () => editor.chain().focus().toggleSuperscript().run(),
    },
    {
      label: t("compose.toolbar.subscript"),
      icon: Subscript,
      active: state.sub,
      run: () => editor.chain().focus().toggleSubscript().run(),
    },
  ];

  const primaryMarks = [
    {
      label: t("compose.toolbar.bold"),
      shortcutKey: mailShortcutKeys.bold,
      icon: Bold,
      active: state.bold,
      run: () => editor.chain().focus().toggleBold().run(),
    },
    {
      label: t("compose.toolbar.italic"),
      shortcutKey: mailShortcutKeys.italic,
      icon: Italic,
      active: state.italic,
      run: () => editor.chain().focus().toggleItalic().run(),
    },
    {
      label: t("compose.toolbar.underline"),
      shortcutKey: mailShortcutKeys.underline,
      icon: Underline,
      active: state.underline,
      run: () => editor.chain().focus().toggleUnderline().run(),
    },
    {
      label: t("compose.toolbar.strikethrough"),
      shortcutKey: mailShortcutKeys.strike,
      icon: Strikethrough,
      active: state.strike,
      run: () => editor.chain().focus().toggleStrike().run(),
    },
  ];

  const alignments = [
    {
      value: "left",
      label: t("compose.toolbar.alignLeft"),
      shortcutKey: mailShortcutKeys.alignLeft,
      icon: AlignLeft,
    },
    {
      value: "center",
      label: t("compose.toolbar.alignCenter"),
      shortcutKey: mailShortcutKeys.alignCenter,
      icon: AlignCenter,
    },
    {
      value: "right",
      label: t("compose.toolbar.alignRight"),
      shortcutKey: mailShortcutKeys.alignRight,
      icon: AlignRight,
    },
    {
      value: "justify",
      label: t("compose.toolbar.justify"),
      shortcutKey: "",
      icon: AlignJustify,
    },
  ];

  return (
    <div
      className="format-toolbar apple-mail-format-bar"
      role="toolbar"
      aria-label={t("compose.toolbar.bodyFormattingToolbar")}
    >
      <div className="format-toolbar-primary">
        <div className="format-toolbar-controls">
          {/* Font family selector with live typeface preview */}
        <DropdownMenu modal={false}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="format-select-trigger format-font-trigger"
                  aria-label={t("compose.toolbar.bodyFont")}
                  disabled={disabled}
                >
                  <span
                    className="truncate"
                    style={
                      activeFont
                        ? { fontFamily: activeFont.value }
                        : undefined
                    }
                  >
                    {currentFontLabel}
                  </span>
                  <ChevronDown className="size-3 opacity-60" />
                </Button>
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent>
              {t("common.value", {
                value0: t("compose.toolbar.bodyFont"),
                value1: currentFontLabel,
              })}
            </TooltipContent>
          </Tooltip>
          <DropdownMenuContent
            className="rich-format-menu max-h-80 overflow-y-auto"
            data-format-menu="font"
            align="start"
            onCloseAutoFocus={focus}
          >
            <DropdownMenuRadioGroup
              value={activeFont?.value || state.font}
              onValueChange={(value) =>
                value === "default"
                  ? editor.chain().focus().unsetFontFamily().run()
                  : editor.chain().focus().setFontFamily(value).run()
              }
            >
              {fontOptions.map((option, index) => {
                const previous = fontOptions[index - 1];
                return (
                  <Fragment key={option.value}>
                    {option.group && option.group !== previous?.group && (
                      <>
                        <DropdownMenuSeparator />
                        <DropdownMenuLabel>{option.group}</DropdownMenuLabel>
                      </>
                    )}
                    <DropdownMenuRadioItem
                      value={option.value}
                      style={
                        option.value !== "default"
                          ? { fontFamily: option.value }
                          : undefined
                      }
                    >
                      {option.label}
                    </DropdownMenuRadioItem>
                  </Fragment>
                );
              })}
            </DropdownMenuRadioGroup>
          </DropdownMenuContent>
        </DropdownMenu>

        {/* Font size selector + steppers (A- / A+) */}
        <div
          className="format-size-group"
          role="group"
          aria-label={t("compose.toolbar.fontSize")}
        >
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label={t("compose.toolbar.decreaseFontSize")}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() =>
                  editor
                    .chain()
                    .focus()
                    .setFontSize(stepFontSize(state.size, -1))
                    .run()
                }
              >
                <Minus className="size-3" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.decreaseFontSize")} ·{" "}
              {mailShortcutKeys.smaller}
            </TooltipContent>
          </Tooltip>
          <DropdownMenu modal={false}>
            <Tooltip>
              <TooltipTrigger asChild>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="format-select-trigger format-size-trigger tabular-nums"
                    aria-label={t("compose.toolbar.fontSize")}
                    disabled={disabled}
                  >
                    <span>{currentSizeLabel}</span>
                    <ChevronDown className="size-3 opacity-60" />
                  </Button>
                </DropdownMenuTrigger>
              </TooltipTrigger>
              <TooltipContent>
                {t("common.value", {
                  value0: t("compose.toolbar.fontSize"),
                  value1: currentSizeLabel,
                })}
              </TooltipContent>
            </Tooltip>
            <DropdownMenuContent
              className="rich-format-menu max-h-72 overflow-y-auto"
              data-format-menu="font-size"
              align="start"
              onCloseAutoFocus={focus}
            >
              <DropdownMenuRadioGroup
                value={state.size}
                onValueChange={(value) =>
                  editor.chain().focus().setFontSize(value).run()
                }
              >
                {sizeOptions.map((option) => (
                  <DropdownMenuRadioItem
                    key={option.value}
                    value={option.value}
                    className="tabular-nums"
                  >
                    {option.label}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label={t("compose.toolbar.increaseFontSize")}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() =>
                  editor
                    .chain()
                    .focus()
                    .setFontSize(stepFontSize(state.size, 1))
                    .run()
                }
              >
                <Plus className="size-3" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.increaseFontSize")} ·{" "}
              {mailShortcutKeys.bigger}
            </TooltipContent>
          </Tooltip>
        </div>

        {/* B / I / U / S */}
        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />
        <div
          className="format-segmented-group"
          role="group"
          aria-label={t("compose.toolbar.textBlockFormatting")}
        >
          {primaryMarks.map((mark) => (
            <Tooltip key={mark.label}>
              <TooltipTrigger asChild>
                <Toggle
                  size="sm"
                  className="format-toggle-btn"
                  aria-label={mark.label}
                  pressed={mark.active}
                  disabled={disabled}
                  onMouseDown={(e) => e.preventDefault()}
                  onPressedChange={mark.run}
                >
                  <mark.icon className="size-3.5" />
                </Toggle>
              </TooltipTrigger>
              <TooltipContent>
                {mark.label} · {mark.shortcutKey}
              </TooltipContent>
            </Tooltip>
          ))}
        </div>
        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Text color 18-swatch Apple Mail grid */}
        <Popover open={textColorOpen} onOpenChange={setTextColorOpen}>
          <Tooltip>
            <TooltipTrigger asChild>
              <PopoverTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  className="format-color-trigger"
                  aria-label={t("compose.toolbar.textColor")}
                  aria-pressed={Boolean(state.color)}
                  disabled={disabled}
                >
                  <Baseline className="size-3.5" />
                  <span
                    className="format-color-bar"
                    style={{ background: state.color || "currentColor" }}
                    aria-hidden="true"
                  />
                </Button>
              </PopoverTrigger>
            </TooltipTrigger>
            <TooltipContent>{t("compose.toolbar.textColor")}</TooltipContent>
          </Tooltip>
          <PopoverContent
            className="format-color-popover w-auto p-2.5"
            align="start"
            onCloseAutoFocus={focus}
          >
            <div
              className="format-color-grid"
              role="group"
              aria-label={t("compose.toolbar.textColor")}
            >
              {textColorSwatches.map((color) => {
                const selected =
                  state.color.toLowerCase() === color.value.toLowerCase();
                return (
                  <Button
                    key={color.value}
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    className={`format-color-swatch ${selected ? "is-selected" : ""}`}
                    style={{ backgroundColor: color.value }}
                    aria-label={color.label}
                    aria-pressed={selected}
                    title={color.label}
                    onClick={() => {
                      editor.chain().focus().setColor(color.value).run();
                      setTextColorOpen(false);
                    }}
                  >
                    {selected && (
                      <Check
                        className="size-3"
                        style={{
                          color: isLightColor(color.value)
                            ? "#1d1d1f"
                            : "#ffffff",
                        }}
                      />
                    )}
                  </Button>
                );
              })}
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="mt-2 h-7 w-full text-xs"
              onClick={() => {
                editor.chain().focus().unsetColor().run();
                setTextColorOpen(false);
              }}
            >
              {t("compose.toolbar.defaultColor")}
            </Button>
          </PopoverContent>
        </Popover>

        </div>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant={toolsExpanded ? "secondary" : "ghost"}
              size="icon-sm"
              className="format-toggle-btn format-expand-btn"
              data-toolbar-toggle="more"
              aria-expanded={toolsExpanded}
              aria-label={
                toolsExpanded
                  ? t("compose.toolbar.collapseTools")
                  : t("compose.toolbar.expandTools")
              }
              onMouseDown={(e) => e.preventDefault()}
              onClick={toggleToolsExpanded}
            >
              {toolsExpanded ? (
                <ChevronUp className="size-3.5" />
              ) : (
                <ChevronDown className="size-3.5" />
              )}
            </Button>
          </TooltipTrigger>
          <TooltipContent>
            {toolsExpanded
              ? t("compose.toolbar.collapseTools")
              : t("compose.toolbar.expandTools")}
          </TooltipContent>
        </Tooltip>

        {bodyActions}
      </div>

      {toolsExpanded && (
        <div className="format-toolbar-secondary">
          {/* Paragraph / Heading style dropdown */}
          <DropdownMenu modal={false}>
            <Tooltip>
              <TooltipTrigger asChild>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="format-select-trigger format-heading-trigger"
                    aria-label={t("compose.toolbar.paragraphType")}
                    disabled={disabled}
                  >
                    <span className="truncate">{currentHeadingLabel}</span>
                    <ChevronDown className="size-3 opacity-60" />
                  </Button>
                </DropdownMenuTrigger>
              </TooltipTrigger>
              <TooltipContent>
                {t("common.value", {
                  value0: t("compose.toolbar.paragraphType"),
                  value1: currentHeadingLabel,
                })}
              </TooltipContent>
            </Tooltip>
            <DropdownMenuContent
              className="rich-format-menu"
              data-format-menu="paragraph-type"
              align="start"
              onCloseAutoFocus={focus}
            >
              <DropdownMenuRadioGroup
                value={String(state.heading)}
                onValueChange={(value) =>
                  value === "paragraph"
                    ? editor.chain().focus().setParagraph().run()
                    : editor
                        .chain()
                        .focus()
                        .setHeading({ level: Number(value) as 1 | 2 | 3 | 4 })
                        .run()
                }
              >
                {headingOptions.map((option) => (
                  <DropdownMenuRadioItem key={option.value} value={option.value}>
                    <Heading className="size-3.5" />
                    {option.label}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>

          <Separator
            orientation="vertical"
            className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
          />

          {/* Highlight 12-swatch pastel grid */}
        <Popover open={highlightOpen} onOpenChange={setHighlightOpen}>
          <Tooltip>
            <TooltipTrigger asChild>
              <PopoverTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  className="format-color-trigger"
                  aria-label={t("compose.toolbar.highlightColor")}
                  aria-pressed={state.highlight}
                  disabled={disabled}
                >
                  <Highlighter className="size-3.5" />
                  <span
                    className="format-color-bar"
                    style={{
                      background: state.highlightColor || "transparent",
                    }}
                    aria-hidden="true"
                  />
                </Button>
              </PopoverTrigger>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.highlightColor")}
            </TooltipContent>
          </Tooltip>
          <PopoverContent
            className="format-color-popover w-auto p-2.5"
            align="start"
            onCloseAutoFocus={focus}
          >
            <div
              className="format-color-grid"
              role="group"
              aria-label={t("compose.toolbar.highlightColor")}
            >
              {highlightSwatches.map((color) => {
                const selected =
                  state.highlightColor.toLowerCase() ===
                  color.value.toLowerCase();
                return (
                  <Button
                    key={color.value}
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    className={`format-color-swatch ${selected ? "is-selected" : ""}`}
                    style={{ backgroundColor: color.value }}
                    aria-label={color.label}
                    aria-pressed={selected}
                    title={color.label}
                    onClick={() => {
                      editor
                        .chain()
                        .focus()
                        .setHighlight({ color: color.value })
                        .run();
                      setHighlightOpen(false);
                    }}
                  >
                    {selected && (
                      <Check className="size-3" style={{ color: "#1d1d1f" }} />
                    )}
                  </Button>
                );
              })}
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="mt-2 h-7 w-full text-xs"
              onClick={() => {
                editor.chain().focus().unsetHighlight().run();
                setHighlightOpen(false);
              }}
            >
              {t("compose.toolbar.removeHighlight")}
            </Button>
          </PopoverContent>
        </Popover>

        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Alignment controls (Left / Center / Right / Justify) */}
        <div
          className="format-segmented-group"
          role="group"
          aria-label={t("compose.toolbar.paragraphAlignment")}
        >
          {alignments.map((align) => (
            <Tooltip key={align.value}>
              <TooltipTrigger asChild>
                <Toggle
                  size="sm"
                  className="format-toggle-btn"
                  aria-label={align.label}
                  pressed={state.align === align.value}
                  disabled={disabled}
                  onMouseDown={(e) => e.preventDefault()}
                  onPressedChange={() =>
                    editor.chain().focus().setTextAlign(align.value).run()
                  }
                >
                  <align.icon className="size-3.5" />
                </Toggle>
              </TooltipTrigger>
              <TooltipContent>
                {align.shortcutKey
                  ? `${align.label} · ${align.shortcutKey}`
                  : align.label}
              </TooltipContent>
            </Tooltip>
          ))}
        </div>

        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Lists */}
        <div
          className="format-segmented-group"
          role="group"
          aria-label={t("compose.toolbar.listType")}
        >
          <Tooltip>
            <TooltipTrigger asChild>
              <Toggle
                size="sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.bulletedList")}
                pressed={state.list === "bullet"}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onPressedChange={() =>
                  editor.chain().focus().toggleBulletList().run()
                }
              >
                <List className="size-3.5" />
              </Toggle>
            </TooltipTrigger>
            <TooltipContent>{t("compose.toolbar.bulletedList")}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Toggle
                size="sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.numberedList")}
                pressed={state.list === "ordered"}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onPressedChange={() =>
                  editor.chain().focus().toggleOrderedList().run()
                }
              >
                <ListOrdered className="size-3.5" />
              </Toggle>
            </TooltipTrigger>
            <TooltipContent>{t("compose.toolbar.numberedList")}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Toggle
                size="sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.taskList")}
                pressed={state.list === "task"}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onPressedChange={() =>
                  editor.chain().focus().toggleTaskList().run()
                }
              >
                <ListTodo className="size-3.5" />
              </Toggle>
            </TooltipTrigger>
            <TooltipContent>{t("compose.toolbar.taskList")}</TooltipContent>
          </Tooltip>
        </div>

        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Indent / Outdent / Quote */}
        <div
          className="format-segmented-group"
          role="group"
          aria-label={t("compose.toolbar.indentGroup")}
        >
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.decreaseIndent")}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => editor.chain().focus().decreaseIndent().run()}
              >
                <IndentDecrease className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.decreaseIndent")} · ⌘[
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.increaseIndent")}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => editor.chain().focus().increaseIndent().run()}
              >
                <IndentIncrease className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.increaseIndent")} · ⌘]
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Toggle
                size="sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.blockQuote")}
                pressed={state.quote}
                disabled={disabled}
                onMouseDown={(e) => e.preventDefault()}
                onPressedChange={() =>
                  editor.chain().focus().toggleBlockquote().run()
                }
              >
                <Quote className="size-3.5" />
              </Toggle>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.blockQuote")} ·{" "}
              {mailShortcutKeys.quoteIncrease}
            </TooltipContent>
          </Tooltip>
        </div>

        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Insert / Utility */}
        <Tooltip>
          <TooltipTrigger asChild>
            <Toggle
              size="sm"
              className="format-toggle-btn"
              aria-label={t("compose.editor.insertLink")}
              pressed={state.link}
              disabled={disabled}
              onMouseDown={(e) => e.preventDefault()}
              onPressedChange={onLink}
            >
              <Link className="size-3.5" />
            </Toggle>
          </TooltipTrigger>
          <TooltipContent>
            {t("compose.toolbar.insertEditLink")} · {mailShortcutKeys.link}
          </TooltipContent>
        </Tooltip>

        {tableAction}

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="format-toggle-btn"
              aria-label={t("compose.toolbar.insertBodyImage")}
              disabled={disabled || imageBusy || !native || isDemo()}
              onClick={onImage}
            >
              {imageBusy ? (
                <LoaderCircle className="size-3.5 animate-spin" />
              ) : (
                <ImagePlus className="size-3.5" />
              )}
            </Button>
          </TooltipTrigger>
          <TooltipContent>
            {t("compose.toolbar.insertBodyImagePaste")}
          </TooltipContent>
        </Tooltip>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="format-toggle-btn"
              aria-label={t("compose.toolbar.insertSeparator")}
              disabled={disabled}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => editor.chain().focus().setHorizontalRule().run()}
            >
              <Minus className="size-3.5" />
            </Button>
          </TooltipTrigger>
          <TooltipContent>
            {t("compose.toolbar.insertSeparator")}
          </TooltipContent>
        </Tooltip>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="format-toggle-btn"
              aria-label={t("compose.toolbar.clearFormatting")}
              disabled={disabled}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() =>
                editor.chain().focus().unsetAllMarks().clearNodes().run()
              }
            >
              <RemoveFormatting className="size-3.5" />
            </Button>
          </TooltipTrigger>
          <TooltipContent>
            {t("compose.toolbar.clearFormatting")}
          </TooltipContent>
        </Tooltip>

        <Separator
          orientation="vertical"
          className="mx-0.5 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        <div
          className="flex shrink-0 items-center gap-0.5"
          role="group"
          aria-label={t("compose.toolbar.editHistory")}
        >
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.undoEdit")}
                disabled={disabled || !state.undo}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => editor.chain().focus().undo().run()}
              >
                <Undo2 className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.undoEdit")} · {mailShortcutKeys.undo}
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                className="format-toggle-btn"
                aria-label={t("compose.toolbar.redoEdit")}
                disabled={disabled || !state.redo}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => editor.chain().focus().redo().run()}
              >
                <Redo2 className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.redoEdit")} · {mailShortcutKeys.redo}
            </TooltipContent>
          </Tooltip>
        </div>

        {/* Overflow menu keeps inline code, code block, superscript/subscript */}
        <DropdownMenu modal={false}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  className="format-toggle-btn"
                  disabled={disabled}
                  aria-label={t("compose.toolbar.moreFormatting")}
                >
                  <MoreHorizontal className="size-3.5" />
                </Button>
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.moreFormatting")}
            </TooltipContent>
          </Tooltip>
          <DropdownMenuContent
            className="rich-format-menu"
            align="start"
            onCloseAutoFocus={focus}
          >
            <DropdownMenuGroup>
              <DropdownMenuLabel>
                {t("compose.toolbar.textBlockFormatting")}
              </DropdownMenuLabel>
              {overflowMarks.map((mark) => (
                <DropdownMenuCheckboxItem
                  key={mark.label}
                  checked={mark.active}
                  onCheckedChange={mark.run}
                >
                  <mark.icon />
                  {mark.label}
                </DropdownMenuCheckboxItem>
              ))}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>

        <RichSearch
          editor={editor}
          disabled={disabled}
          open={searchOpen}
          onOpenChange={onSearchOpen}
        />
        {assistantAction}
        </div>
      )}
    </div>
  );
}
