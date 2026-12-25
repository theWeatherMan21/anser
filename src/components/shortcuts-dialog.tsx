import { t } from "@/lib/i18n";
import { mailShortcutKeys } from "@/lib/mail-shortcuts";
import { shortcut } from "@/lib/platform";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";

type ShortcutRow = {
  label: string;
  keys: string;
};

type ShortcutGroup = {
  title: string;
  items: ShortcutRow[];
};

export function ShortcutsDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const groups: ShortcutGroup[] = [
    {
      title: t("shortcuts.group.navigation"),
      items: [
        { label: t("shortcuts.newMessage"), keys: mailShortcutKeys.compose },
        { label: t("shortcuts.getNewMail"), keys: mailShortcutKeys.syncAll },
        {
          label: t("shortcuts.toggleUnreadFilter"),
          keys: mailShortcutKeys.toggleUnreadFilter,
        },
        {
          label: t("shortcuts.searchMailbox"),
          keys: mailShortcutKeys.searchMailbox,
        },
        {
          label: t("shortcuts.toggleSidebar"),
          keys: mailShortcutKeys.toggleSidebar,
        },
        { label: t("shortcuts.settings"), keys: mailShortcutKeys.settings },
        { label: t("shortcuts.mailbox1"), keys: shortcut("⌘1") },
        { label: t("shortcuts.mailbox2"), keys: shortcut("⌘2") },
        { label: t("shortcuts.mailbox3"), keys: shortcut("⌘3") },
        { label: t("shortcuts.mailbox4"), keys: shortcut("⌘4") },
        { label: t("shortcuts.mailbox5"), keys: shortcut("⌘5") },
        { label: t("shortcuts.mailbox6"), keys: shortcut("⌘6") },
      ],
    },
    {
      title: t("shortcuts.group.message"),
      items: [
        { label: t("shortcuts.prevNext"), keys: "↑ / ↓" },
        { label: t("shortcuts.extendSelect"), keys: "⇧↑ / ⇧↓" },
        { label: t("shortcuts.selectAll"), keys: shortcut("⌘A") },
        { label: t("shortcuts.multiSelectClick"), keys: shortcut("⌘ / ⇧ + Click") },
        { label: t("shortcuts.pageReader"), keys: "Space / ⇧Space" },
        { label: t("shortcuts.dragMoveCopy"), keys: shortcut("Drag / ⌥+Drag") },
        { label: t("shortcuts.doubleClickFocus"), keys: t("shortcuts.doubleClickKey") },
        { label: t("shortcuts.reply"), keys: mailShortcutKeys.reply },
        { label: t("shortcuts.replyAll"), keys: mailShortcutKeys.replyAll },
        { label: t("shortcuts.forward"), keys: mailShortcutKeys.forward },
        { label: t("shortcuts.toggleRead"), keys: mailShortcutKeys.read },
        { label: t("shortcuts.toggleStar"), keys: mailShortcutKeys.star },
        { label: t("shortcuts.delete"), keys: mailShortcutKeys.delete },
        { label: t("shortcuts.archive"), keys: mailShortcutKeys.archive },
        { label: t("shortcuts.move"), keys: mailShortcutKeys.move },
        { label: t("shortcuts.print"), keys: mailShortcutKeys.print },
      ],
    },
    {
      title: t("shortcuts.group.compose"),
      items: [
        { label: t("shortcuts.send"), keys: mailShortcutKeys.send },
        { label: t("shortcuts.saveDraft"), keys: mailShortcutKeys.saveDraft },
        { label: t("shortcuts.attach"), keys: mailShortcutKeys.attach },
        {
          label: t("shortcuts.toggleFormat"),
          keys: mailShortcutKeys.toggleFormat,
        },
        { label: t("shortcuts.toggleBcc"), keys: mailShortcutKeys.toggleBcc },
        { label: t("compose.shortcut.close"), keys: mailShortcutKeys.closeCompose },
      ],
    },
    {
      title: t("shortcuts.group.format"),
      items: [
        { label: t("shortcuts.bold"), keys: mailShortcutKeys.bold },
        { label: t("shortcuts.italic"), keys: mailShortcutKeys.italic },
        { label: t("shortcuts.underline"), keys: mailShortcutKeys.underline },
        { label: t("shortcuts.strike"), keys: mailShortcutKeys.strike },
        { label: t("shortcuts.bigger"), keys: mailShortcutKeys.bigger },
        { label: t("shortcuts.smaller"), keys: mailShortcutKeys.smaller },
        { label: t("shortcuts.link"), keys: mailShortcutKeys.link },
        { label: t("shortcuts.alignLeft"), keys: mailShortcutKeys.alignLeft },
        {
          label: t("shortcuts.alignCenter"),
          keys: mailShortcutKeys.alignCenter,
        },
        { label: t("shortcuts.alignRight"), keys: mailShortcutKeys.alignRight },
        {
          label: t("shortcuts.quoteIncrease"),
          keys: mailShortcutKeys.quoteIncrease,
        },
        {
          label: t("shortcuts.quoteDecrease"),
          keys: mailShortcutKeys.quoteDecrease,
        },
        { label: t("shortcuts.find"), keys: mailShortcutKeys.find },
        {
          label: t("shortcuts.undoRedo"),
          keys: `${mailShortcutKeys.undo} / ${mailShortcutKeys.redo}`,
        },
      ],
    },
  ];

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="shortcuts-dialog max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("shortcuts.title")}</DialogTitle>
          <DialogDescription>{t("shortcuts.description")}</DialogDescription>
        </DialogHeader>
        <div className="shortcuts-grid">
          {groups.map((group) => (
            <section className="shortcuts-group" key={group.title}>
              <h3>{group.title}</h3>
              <dl>
                {group.items.map((item) => (
                  <div className="shortcut-row" key={item.label}>
                    <dt>{item.label}</dt>
                    <dd>
                      <kbd>{item.keys}</kbd>
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
