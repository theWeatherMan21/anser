import { t } from "@/lib/i18n";
import { mailShortcutKeys } from "@/lib/mail-shortcuts";
import { useScrollFade } from "@/lib/scroll-fade";
import { Fragment } from "react";
import type { Editor } from "@tiptap/core";
import { useEditorState } from "@tiptap/react";
import {
  ChevronDown,
  Heading,
  List,
  ListOrdered,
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
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuCheckboxItem,
} from "./ui/dropdown-menu";
import { BODY_FONTS, BODY_SIZES, stepFontSize } from "@/lib/rich-body";
import { native, isDemo } from "@/lib/api";
import { RichSearch } from "./rich-search";

const colors = [
  {
    get label() {
      return t("compose.toolbar.yellow");
    },
    value: "#fff59d",
  },
  {
    get label() {
      return t("compose.toolbar.green");
    },
    value: "#b9f6ca",
  },
  {
    get label() {
      return t("compose.toolbar.blue");
    },
    value: "#bbdefb",
  },
  {
    get label() {
      return t("compose.toolbar.purple");
    },
    value: "#e1bee7",
  },
  {
    get label() {
      return t("compose.toolbar.pink");
    },
    value: "#f8bbd0",
  },
  {
    get label() {
      return t("compose.toolbar.orange");
    },
    value: "#ffe0b2",
  },
];

const textColors = [
  {
    get label() {
      return t("compose.toolbar.black");
    },
    value: "#1d1d1f",
  },
  {
    get label() {
      return t("compose.toolbar.grey");
    },
    value: "#5f6368",
  },
  {
    get label() {
      return t("compose.toolbar.red");
    },
    value: "#d93025",
  },
  {
    get label() {
      return t("compose.toolbar.orange");
    },
    value: "#e67c00",
  },
  {
    get label() {
      return t("compose.toolbar.yellow");
    },
    value: "#d4a017",
  },
  {
    get label() {
      return t("compose.toolbar.green");
    },
    value: "#1e7b34",
  },
  {
    get label() {
      return t("compose.toolbar.blue");
    },
    value: "#007aff",
  },
  {
    get label() {
      return t("compose.toolbar.purple");
    },
    value: "#7627bb",
  },
  {
    get label() {
      return t("compose.toolbar.pink");
    },
    value: "#c2185b",
  },
];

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
}) {
  const toolbarScrollFade = useScrollFade("horizontal");
  const state = useEditorState({
    editor,
    selector: ({ editor }) => ({
      color: editor.getAttributes("textStyle").color || "",
      font: editor.getAttributes("textStyle").fontFamily || "default",
      size: editor.getAttributes("textStyle").fontSize || "14pt",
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
      document.querySelector(
        '[data-slot="dropdown-menu-content"][data-state="open"]',
      )
    )
      return;
    editor.commands.focus();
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
    fontOptions.find((option) => option.value === (activeFont?.value || state.font))
      ?.label || t("compose.toolbar.defaultFont");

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

  const primaryAlignments = [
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
  ];

  return (
    <div
      className="format-toolbar apple-mail-format-bar"
      role="toolbar"
      aria-label={t("compose.toolbar.bodyFormattingToolbar")}
    >
      <div className="format-toolbar-controls" ref={toolbarScrollFade}>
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

        <Separator
          orientation="vertical"
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* B / I / U / S */}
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
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Text color & highlight */}
        <DropdownMenu modal={false}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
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
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent>{t("compose.toolbar.textColor")}</TooltipContent>
          </Tooltip>
          <DropdownMenuContent
            className="rich-format-menu"
            onCloseAutoFocus={focus}
          >
            <DropdownMenuRadioGroup
              value={state.color || "default"}
              onValueChange={(color) => {
                const chain = editor.chain().focus();
                if (color === "default") chain.unsetColor().run();
                else chain.setColor(color).run();
              }}
            >
              {textColors.map((color) => (
                <DropdownMenuRadioItem key={color.value} value={color.value}>
                  <span
                    className="size-3 rounded-full border border-black/10"
                    style={{ background: color.value }}
                    aria-hidden="true"
                  />
                  {color.label}
                </DropdownMenuRadioItem>
              ))}
              <DropdownMenuSeparator />
              <DropdownMenuRadioItem value="default">
                {t("compose.toolbar.defaultColor")}
              </DropdownMenuRadioItem>
            </DropdownMenuRadioGroup>
          </DropdownMenuContent>
        </DropdownMenu>

        <DropdownMenu modal={false}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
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
              </DropdownMenuTrigger>
            </TooltipTrigger>
            <TooltipContent>
              {t("compose.toolbar.highlightColor")}
            </TooltipContent>
          </Tooltip>
          <DropdownMenuContent
            className="rich-format-menu"
            onCloseAutoFocus={focus}
          >
            <DropdownMenuGroup>
              {colors.map((color) => (
                <DropdownMenuItem
                  key={color.value}
                  onSelect={() =>
                    editor
                      .chain()
                      .focus()
                      .setHighlight({ color: color.value })
                      .run()
                  }
                >
                  <span
                    className="size-3 rounded-sm border border-black/10"
                    style={{ background: color.value }}
                    aria-hidden="true"
                  />
                  {color.label}
                </DropdownMenuItem>
              ))}
              <DropdownMenuSeparator />
              <DropdownMenuItem
                onSelect={() =>
                  editor.chain().focus().unsetHighlight().run()
                }
              >
                {t("compose.toolbar.removeHighlight")}
              </DropdownMenuItem>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>

        <Separator
          orientation="vertical"
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Alignment controls */}
        <div
          className="format-segmented-group"
          role="group"
          aria-label={t("compose.toolbar.paragraphAlignment")}
        >
          {primaryAlignments.map((align) => (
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
                {align.label} · {align.shortcutKey}
              </TooltipContent>
            </Tooltip>
          ))}
        </div>

        <Separator
          orientation="vertical"
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
        />

        {/* Lists & Quote */}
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
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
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
          className="mx-1 shrink-0 self-center data-[orientation=vertical]:h-4"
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

        {/* Overflow menu keeps headings, justify, task list, code, superscript/subscript, horizontal rule */}
        <DropdownMenu modal={false}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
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
            <DropdownMenuLabel>
              {t("compose.toolbar.paragraphType")}
            </DropdownMenuLabel>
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
            <DropdownMenuSeparator />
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
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem
                onSelect={() => editor.chain().focus().toggleTaskList().run()}
              >
                <List />
                {t("compose.toolbar.taskList")}
              </DropdownMenuItem>
              <DropdownMenuItem
                onSelect={() =>
                  editor.chain().focus().setTextAlign("justify").run()
                }
              >
                <AlignJustify />
                {t("compose.toolbar.justify")}
              </DropdownMenuItem>
              <DropdownMenuItem
                onSelect={() =>
                  editor.chain().focus().setHorizontalRule().run()
                }
              >
                <Minus />
                {t("compose.toolbar.insertSeparator")}
              </DropdownMenuItem>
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
      {bodyActions}
    </div>
  );
}
