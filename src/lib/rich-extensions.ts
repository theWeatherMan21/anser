import StarterKit from "@tiptap/starter-kit";
import Image from "@tiptap/extension-image";
import {
  TextStyle,
  FontFamily,
  FontSize,
  Color,
} from "@tiptap/extension-text-style";
import Highlight from "@tiptap/extension-highlight";
import Subscript from "@tiptap/extension-subscript";
import Superscript from "@tiptap/extension-superscript";
import TextAlign from "@tiptap/extension-text-align";
import { TaskList, TaskItem } from "@tiptap/extension-list";
import {
  MailTable,
  MailTableRow,
  MailTableHeader,
  MailTableCell,
  MailTableResize,
} from "./rich-table";
import FindAndReplace from "@tiptap/extension-find-and-replace";
import { Extension, mergeAttributes } from "@tiptap/core";
import { Plugin } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { RichMarkdown } from "./rich-markdown";
import { t } from "./i18n";
import { imageDimension } from "./rich-image-size";

// Retain the official Image node and attributes. Inline sizes override the
// reader's height:auto fallback, so independently specified height is honored.
const MailImage = Image.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      ...Object.fromEntries(
        ["width", "height"].map((dimension) => [
          dimension,
          {
            default: null,
            parseHTML: (element: HTMLElement) =>
              imageDimension(
                element.getAttribute(dimension) ||
                  element.style.getPropertyValue(dimension),
              ),
          },
        ]),
      ),
    };
  },
  renderHTML({ HTMLAttributes }) {
    const width = imageDimension(HTMLAttributes.width);
    const height = imageDimension(HTMLAttributes.height);
    const dimensions = `${width ? `width:${width}px;` : ""}${height ? `height:${height}px;` : "height:auto;"}`;
    return [
      "img",
      mergeAttributes(this.options.HTMLAttributes, {
        ...HTMLAttributes,
        width,
        height,
        style: `max-width:100%;${dimensions}`,
      }),
    ];
  },
});

const BodyPlaceholder = Extension.create({
  name: "mailBodyPlaceholder",
  addProseMirrorPlugins() {
    return [
      new Plugin({
        props: {
          decorations(state) {
            const node = state.doc.firstChild;
            if (
              state.doc.childCount !== 1 ||
              node?.type.name !== "paragraph" ||
              node.content.size
            )
              return null;
            return DecorationSet.create(state.doc, [
              Decoration.node(0, node.nodeSize, {
                "data-placeholder": t(
                  "compose.editor.writeEmailUnableypeMarkdown",
                ),
              }),
            ]);
          },
        },
      }),
    ];
  },
});

const MAX_INDENT = 6;
const INDENT_STEP_PX = 24;

declare module "@tiptap/core" {
  interface Commands<ReturnType> {
    paragraphIndent: {
      increaseIndent: () => ReturnType;
      decreaseIndent: () => ReturnType;
    };
  }
}

const ParagraphIndent = Extension.create({
  name: "paragraphIndent",
  addGlobalAttributes() {
    return [
      {
        types: ["paragraph", "heading"],
        attributes: {
          indent: {
            default: 0,
            parseHTML: (element: HTMLElement) => {
              const raw = element.style.marginLeft;
              if (!raw) return 0;
              const match = /([\d.]+)\s*px/i.exec(raw);
              if (!match) return 0;
              return Math.min(
                MAX_INDENT,
                Math.max(0, Math.round(Number(match[1]) / INDENT_STEP_PX)),
              );
            },
            renderHTML: (attributes: { indent?: number }) => {
              const level = Number(attributes.indent) || 0;
              if (level <= 0) return {};
              return { style: `margin-left: ${level * INDENT_STEP_PX}px` };
            },
          },
        },
      },
    ];
  },
  addCommands() {
    const updateIndent =
      (delta: 1 | -1) =>
      ({
        editor,
        state,
        dispatch,
      }: {
        editor: {
          can: () => {
            sinkListItem: (name: string) => boolean;
            liftListItem: (name: string) => boolean;
          };
          commands: {
            sinkListItem: (name: string) => boolean;
            liftListItem: (name: string) => boolean;
          };
        };
        state: import("@tiptap/pm/state").EditorState;
        dispatch?: (tr: import("@tiptap/pm/state").Transaction) => void;
      }) => {
        if (delta > 0 && editor.can().sinkListItem("listItem")) {
          return editor.commands.sinkListItem("listItem");
        }
        if (delta < 0 && editor.can().liftListItem("listItem")) {
          return editor.commands.liftListItem("listItem");
        }
        const { from, to } = state.selection;
        let changed = false;
        const tr = state.tr;
        state.doc.nodesBetween(from, to, (node, pos) => {
          if (node.type.name !== "paragraph" && node.type.name !== "heading") {
            return;
          }
          const current = Number(node.attrs.indent) || 0;
          const next = Math.min(MAX_INDENT, Math.max(0, current + delta));
          if (next === current) return;
          tr.setNodeMarkup(pos, undefined, { ...node.attrs, indent: next });
          changed = true;
        });
        if (changed && dispatch) dispatch(tr);
        return changed;
      };
    return {
      increaseIndent: () => (props) => updateIndent(1)(props),
      decreaseIndent: () => (props) => updateIndent(-1)(props),
    };
  },
});

export function richExtensions() {
  return [
    StarterKit.configure({
      link: {
        openOnClick: false,
        protocols: ["http", "https", "mailto"],
      },
      heading: { levels: [1, 2, 3, 4] },
    }),
    MailImage.configure({
      allowBase64: true,
      inline: true,
    }),
    TextStyle,
    Color,
    FontFamily,
    FontSize,
    Highlight.configure({
      multicolor: true,
      HTMLAttributes: { style: "color:#242424" },
    }),
    Subscript.extend({ excludes: "superscript" }),
    Superscript.extend({ excludes: "subscript" }),
    TextAlign.configure({ types: ["heading", "paragraph"] }),
    ParagraphIndent,
    TaskList,
    TaskItem.configure({
      nested: true,
      HTMLAttributes: { "data-type": "taskItem" },
      a11y: {
        checkboxLabel: (node, checked) =>
          t(
            checked
              ? "compose.checklist.markIncomplete"
              : "compose.checklist.markComplete",
            {
              task: node.textContent || t("compose.checklist.task"),
            },
          ),
      },
    }),
    MailTable,
    MailTableRow,
    MailTableHeader,
    MailTableCell,
    MailTableResize,
    RichMarkdown,
    BodyPlaceholder,
    FindAndReplace.configure({ searchDebounceMs: 0, injectCSS: false }),
  ];
}
