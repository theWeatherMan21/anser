import { memo, type RefObject } from "react";
import {
  ArrowDownToLine,
  ArrowRight,
  ChevronRight,
  Folder,
  HardDriveDownload,
  MailOpen,
  Paperclip,
  Pin,
  PinOff,
  Printer,
  Reply,
  ReplyAll,
  Star,
  Tag,
  Trash2,
  Undo2,
} from "lucide-react";
import { formatMailTime, t } from "@/lib/i18n";
import { mailShortcutKeys } from "@/lib/mail-shortcuts";
import { senderName } from "@/lib/providers";
import { tagColorClass } from "@/lib/tag-colors";
import type { Mail } from "@/lib/types";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuTrigger,
} from "./ui/context-menu";

export type MailListRowActions = {
  openMail: (mail: Mail) => void;
  toggleChecked: (id: string, checked: boolean) => void;
  mutate: (ids: string[], field: string, value: string) => void;
  openTagManager: (mail: Mail) => void;
  queueArchive: (id: string) => void;
  exportMail: (mail: Mail) => void;
  printListed: (mail: Mail) => void;
  openMoveFolder: (mail: Mail) => void;
  compose: (mail: Mail, forward?: boolean, all?: boolean) => void;
};

type MailListRowProps = {
  mail: Mail;
  selected: boolean;
  checked: boolean;
  grouped: boolean;
  nonUnread: boolean;
  accountColor: number;
  archiving: boolean;
  formatListTime: (date: string) => string;
  actionsRef: RefObject<MailListRowActions>;
};

export const MailListRow = memo(function MailListRow({
  mail: m,
  selected,
  checked,
  grouped,
  nonUnread,
  accountColor,
  archiving,
  formatListTime,
  actionsRef,
}: MailListRowProps) {
  const sender = senderName(m.sender);
  const unread = !m.isRead && !nonUnread;
  const isThread = grouped && (m.conversationCount || 0) > 1;
  const isPinned = Boolean(m.pinned);
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          className={`mail-row ${m.preview ? "" : "no-preview"} ${selected ? "selected" : ""} ${unread ? "unread" : ""} ${isThread ? "is-thread" : ""} ${isPinned ? "is-pinned" : ""}`}
        >
          <div className="row-check">
            <Checkbox
              aria-label={t("mail.list.select", {
                value0: m.subject,
              })}
              checked={checked}
              onCheckedChange={(v) =>
                actionsRef.current.toggleChecked(m.id, Boolean(v))
              }
            />
          </div>
          <Button
            variant="ghost"
            className="mail-row-main"
            onClick={() => actionsRef.current.openMail(m)}
          >
            <div className="row-top">
              {isPinned ? (
                <Pin
                  className="row-pin-icon size-3 shrink-0"
                  aria-label={t("mail.pinned")}
                />
              ) : unread ? (
                <i
                  className="row-unread-dot"
                  aria-label={t("reader.unread")}
                  title={t("reader.unread")}
                />
              ) : (
                <span
                  className={`mini-dot color-${accountColor}`}
                  aria-hidden="true"
                  title={t("account.colorIndicator")}
                />
              )}
              <span className="sender-name" title={sender}>
                {sender}
              </span>
              <span className="row-spacer" />
              <time dateTime={m.date} title={formatMailTime(m.date)}>
                {formatListTime(m.date)}
              </time>
            </div>
            <div className="row-subject">
              <span className="row-subject-text" title={m.subject}>
                {m.subject}
              </span>
              {!!m.tags?.length && (
                <span className="mail-row-tags" title={m.tags.join(" · ")}>
                  <span
                    className={`tag-dot ${tagColorClass(m.tags[0])}`}
                    aria-hidden="true"
                  />
                  <span>{m.tags[0]}</span>
                  {m.tags.length > 1 && <em>+{m.tags.length - 1}</em>}
                </span>
              )}
              {m.starred && <Star size={12} className="star-on shrink-0" />}
              {m.hasAttachments && (
                <Paperclip
                  className="row-attachment-icon size-3 shrink-0"
                  aria-label={t("common.attachments")}
                />
              )}
              {isThread && (
                <Badge
                  variant="outline"
                  className="conversation-count"
                  aria-label={t("mail.list.messagesConversation", {
                    value0: m.conversationCount,
                  })}
                >
                  {m.conversationCount}
                  <ChevronRight className="size-2.5 opacity-80" aria-hidden="true" />
                </Badge>
              )}
            </div>
            {m.preview && (
              <p className="row-preview" title={m.preview}>
                {m.preview}
              </p>
            )}
          </Button>
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem
          onSelect={() =>
            actionsRef.current.mutate([m.id], "pin", String(!isPinned))
          }
        >
          {isPinned ? <PinOff /> : <Pin />}
          {isPinned ? t("mail.unpin") : t("mail.pin")}
        </ContextMenuItem>
        <ContextMenuSeparator />
        {!nonUnread && (
          <ContextMenuItem
            onSelect={() =>
              actionsRef.current.mutate([m.id], "read", String(!m.isRead))
            }
          >
            <MailOpen />
            {m.isRead ? t("reader.markUnread") : t("common.markRead")}
            <ContextMenuShortcut>{mailShortcutKeys.read}</ContextMenuShortcut>
          </ContextMenuItem>
        )}
        <ContextMenuItem
          onSelect={() =>
            actionsRef.current.mutate([m.id], "star", String(!m.starred))
          }
        >
          <Star className={m.starred ? "star-on" : ""} />
          {m.starred ? t("reader.unstar") : t("reader.star")}
          <ContextMenuShortcut>{mailShortcutKeys.star}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem
          onSelect={() => actionsRef.current.openTagManager(m)}
        >
          <Tag />
          {t("reader.manageTags")}
        </ContextMenuItem>
        <ContextMenuSeparator />
        {m.savedLocally === false && (
          <ContextMenuItem
            disabled={archiving}
            onSelect={() => actionsRef.current.queueArchive(m.id)}
          >
            <HardDriveDownload />
            {t("archive.saveCompleteMessageLocally")}
          </ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => actionsRef.current.exportMail(m)}>
          <ArrowDownToLine />
          {t("archive.export.original")}
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => actionsRef.current.printListed(m)}>
          <Printer />
          {t("reader.printMessage")}
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem
          onSelect={() => actionsRef.current.openMoveFolder(m)}
        >
          <Folder />
          {t("archive.moveLocalFolder")}
        </ContextMenuItem>
        <ContextMenuItem
          variant="destructive"
          onSelect={() =>
            actionsRef.current.mutate([m.id], "trash", String(!m.trashed))
          }
        >
          {m.trashed ? <Undo2 /> : <Trash2 />}
          {m.trashed
            ? t("archive.restoreLocalMessage")
            : t("mail.folder.moveLocalTrash")}
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => actionsRef.current.compose(m)}>
          <Reply />
          {t("reader.reply")}
          <ContextMenuShortcut>{mailShortcutKeys.reply}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem
          onSelect={() => actionsRef.current.compose(m, false, true)}
        >
          <ReplyAll />
          {t("common.reply")}
          <ContextMenuShortcut>{mailShortcutKeys.replyAll}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem
          onSelect={() => actionsRef.current.compose(m, true)}
        >
          <ArrowRight />
          {t("reader.forward")}
          <ContextMenuShortcut>{mailShortcutKeys.forward}</ContextMenuShortcut>
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
});
