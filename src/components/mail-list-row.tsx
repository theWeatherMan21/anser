import {
  memo,
  useEffect,
  useRef,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
  type WheelEvent as ReactWheelEvent,
} from "react";
import {
  ArrowDownToLine,
  ArrowRight,
  ChevronRight,
  Copy,
  Folder,
  FolderInput,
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
import { localizedFolderLabel, sidebarFolderError } from "@/lib/remote-folders";
import { tagColorClass } from "@/lib/tag-colors";
import type { Mail, RemoteFolder } from "@/lib/types";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "./ui/context-menu";

export type MailListRowActions = {
  openMail: (mail: Mail) => void;
  clickMail?: (mail: Mail, event: ReactMouseEvent<HTMLElement>) => void;
  doubleClickMail?: (mail: Mail, event: ReactMouseEvent<HTMLElement>) => void;
  beginMailDrag?: (event: ReactPointerEvent<HTMLElement>, mail: Mail) => void;
  getSelectedIds?: () => string[];
  toggleChecked: (id: string, checked: boolean) => void;
  mutate: (ids: string[], field: string, value: string, whole?: boolean) => void;
  openTagManager: (mail: Mail, useSelection?: boolean) => void;
  queueArchive: (id: string, useSelection?: boolean) => void;
  exportMail: (mail: Mail) => void;
  printListed: (mail: Mail) => void;
  openMoveFolder: (mail: Mail, useSelection?: boolean) => void;
  serverTransfer?: (
    ids: string[],
    accountId: string,
    targetFolder: string,
    kind: "move" | "copy",
  ) => void;
  compose: (mail: Mail, forward?: boolean, all?: boolean) => void;
};

type MailListRowProps = {
  mail: Mail;
  selected: boolean;
  checked: boolean;
  checkedCount?: number;
  dragging?: boolean;
  grouped: boolean;
  nonUnread: boolean;
  accountColor: number;
  archiving: boolean;
  serverFolders?: RemoteFolder[];
  formatListTime: (date: string) => string;
  actionsRef: RefObject<MailListRowActions>;
};

const SWIPE_MAX = 88;
const SWIPE_TRIGGER = 68;
const SWIPE_COOLDOWN_MS = 650;

export const MailListRow = memo(function MailListRow({
  mail: m,
  selected,
  checked,
  checkedCount = 0,
  dragging = false,
  grouped,
  nonUnread,
  accountColor,
  archiving,
  serverFolders,
  formatListTime,
  actionsRef,
}: MailListRowProps) {
  const sender = senderName(m.sender);
  const unread = !m.isRead && !nonUnread;
  const isThread = grouped && (m.conversationCount || 0) > 1;
  const isPinned = Boolean(m.pinned);
  const useSelection = checked && checkedCount > 1;
  const batchSuffix = useSelection
    ? t("mail.context.selectedCount", { value0: checkedCount })
    : "";

  const rowRef = useRef<HTMLDivElement>(null);
  const surfaceRef = useRef<HTMLDivElement>(null);
  const swipeOffset = useRef(0);
  const swipeTimer = useRef<number | null>(null);
  const swipeCooldownUntil = useRef(0);

  useEffect(() => {
    return () => {
      if (swipeTimer.current !== null) window.clearTimeout(swipeTimer.current);
    };
  }, []);

  const resetSwipeVisual = () => {
    swipeOffset.current = 0;
    const row = rowRef.current;
    const surface = surfaceRef.current;
    if (surface) {
      surface.style.transition = "transform 180ms cubic-bezier(0.22, 1, 0.36, 1)";
      surface.style.transform = "";
    }
    if (row) {
      delete row.dataset.swipeDir;
      delete row.dataset.swipeReady;
    }
  };

  // Apple Mail macOS trackpad two-finger horizontal swipe:
  // Swipe right (negative deltaX on natural scroll) -> toggle Read/Unread
  // Swipe left (positive deltaX on natural scroll) -> move to Trash / Restore
  const onWheel = (event: ReactWheelEvent<HTMLDivElement>) => {
    const absX = Math.abs(event.deltaX);
    const absY = Math.abs(event.deltaY);
    if (absX < 3 || absX <= absY * 1.6) return;
    const now = Date.now();
    if (now < swipeCooldownUntil.current) return;

    // Natural scroll: swiping fingers right yields negative deltaX -> shift row right (+).
    let next = swipeOffset.current - event.deltaX * 0.9;
    if (nonUnread && next > 0) next = 0;
    next = Math.max(-SWIPE_MAX, Math.min(SWIPE_MAX, next));
    swipeOffset.current = next;

    const row = rowRef.current;
    const surface = surfaceRef.current;
    if (surface) {
      surface.style.transition = "none";
      surface.style.transform = next ? `translate3d(${next}px, 0, 0)` : "";
    }
    if (row) {
      if (next > 8) row.dataset.swipeDir = "right";
      else if (next < -8) row.dataset.swipeDir = "left";
      else delete row.dataset.swipeDir;
      if (Math.abs(next) >= SWIPE_TRIGGER) row.dataset.swipeReady = "true";
      else delete row.dataset.swipeReady;
    }

    if (swipeTimer.current !== null) window.clearTimeout(swipeTimer.current);

    if (next >= SWIPE_TRIGGER && !nonUnread) {
      swipeCooldownUntil.current = now + SWIPE_COOLDOWN_MS;
      actionsRef.current.mutate([m.id], "read", String(!m.isRead), grouped);
      swipeTimer.current = window.setTimeout(resetSwipeVisual, 140);
      return;
    }
    if (next <= -SWIPE_TRIGGER) {
      swipeCooldownUntil.current = now + SWIPE_COOLDOWN_MS;
      actionsRef.current.mutate([m.id], "trash", String(!m.trashed), grouped);
      swipeTimer.current = window.setTimeout(resetSwipeVisual, 140);
      return;
    }

    swipeTimer.current = window.setTimeout(resetSwipeVisual, 180);
  };

  const resolveIds = () =>
    useSelection ? actionsRef.current.getSelectedIds?.() ?? [m.id] : [m.id];

  const availableServerFolders = (serverFolders ?? []).filter(
    (f) => f.selectable && !sidebarFolderError(f),
  );
  const moveTargets = availableServerFolders.filter(
    (f) =>
      useSelection ||
      f.name.toLowerCase() !== (m.sourceFolder || "").toLowerCase(),
  );
  const copyTargets = availableServerFolders;

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          ref={rowRef}
          data-mail-id={m.id}
          className={`mail-row ${m.preview ? "" : "no-preview"} ${selected ? "selected" : ""} ${checked ? "checked" : ""} ${unread ? "unread" : ""} ${isThread ? "is-thread" : ""} ${isPinned ? "is-pinned" : ""} ${dragging ? "is-mail-dragging" : ""}`}
          onPointerDown={(event) => actionsRef.current.beginMailDrag?.(event, m)}
          onWheel={onWheel}
        >
          {!nonUnread && (
            <div className="mail-row-swipe-bg is-left" aria-hidden="true">
              <MailOpen size={14} />
              <span>
                {m.isRead ? t("reader.markUnread") : t("common.markRead")}
              </span>
            </div>
          )}
          <div className="mail-row-swipe-bg is-right" aria-hidden="true">
            {m.trashed ? <Undo2 size={14} /> : <Trash2 size={14} />}
            <span>
              {m.trashed
                ? t("archive.restoreLocalMessage")
                : t("server.folder.trash")}
            </span>
          </div>
          <div ref={surfaceRef} className="mail-row-surface">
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
              onClick={(event) =>
                actionsRef.current.clickMail
                  ? actionsRef.current.clickMail(m, event)
                  : actionsRef.current.openMail(m)
              }
              onDoubleClick={(event) =>
                actionsRef.current.doubleClickMail?.(m, event)
              }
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
                    <ChevronRight
                      className="size-2.5 opacity-80"
                      aria-hidden="true"
                    />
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
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem
          onSelect={() => {
            if (useSelection) {
              actionsRef.current.mutate(
                resolveIds(),
                "pin",
                String(!isPinned),
                grouped,
              );
            } else {
              actionsRef.current.mutate(resolveIds(), "pin", String(!isPinned));
            }
          }}
        >
          {isPinned ? <PinOff /> : <Pin />}
          {(isPinned ? t("mail.unpin") : t("mail.pin")) + batchSuffix}
        </ContextMenuItem>
        <ContextMenuSeparator />
        {!nonUnread && (
          <ContextMenuItem
            onSelect={() =>
              actionsRef.current.mutate(
                resolveIds(),
                "read",
                String(!m.isRead),
                useSelection ? grouped : false,
              )
            }
          >
            <MailOpen />
            {(m.isRead ? t("reader.markUnread") : t("common.markRead")) +
              batchSuffix}
            <ContextMenuShortcut>{mailShortcutKeys.read}</ContextMenuShortcut>
          </ContextMenuItem>
        )}
        <ContextMenuItem
          onSelect={() =>
            actionsRef.current.mutate(
              resolveIds(),
              "star",
              String(!m.starred),
              useSelection ? grouped : false,
            )
          }
        >
          <Star className={m.starred ? "star-on" : ""} />
          {(m.starred ? t("reader.unstar") : t("reader.star")) + batchSuffix}
          <ContextMenuShortcut>{mailShortcutKeys.star}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem
          onSelect={() => actionsRef.current.openTagManager(m, useSelection)}
        >
          <Tag />
          {t("reader.manageTags") + batchSuffix}
        </ContextMenuItem>
        <ContextMenuSeparator />
        {(m.savedLocally === false || useSelection) && (
          <ContextMenuItem
            disabled={archiving}
            onSelect={() => actionsRef.current.queueArchive(m.id, useSelection)}
          >
            <HardDriveDownload />
            {t("archive.saveCompleteMessageLocally") + batchSuffix}
          </ContextMenuItem>
        )}
        {!useSelection && (
          <ContextMenuItem onSelect={() => actionsRef.current.exportMail(m)}>
            <ArrowDownToLine />
            {t("archive.export.original")}
          </ContextMenuItem>
        )}
        {!useSelection && (
          <ContextMenuItem onSelect={() => actionsRef.current.printListed(m)}>
            <Printer />
            {t("reader.printMessage")}
          </ContextMenuItem>
        )}
        <ContextMenuSeparator />
        {actionsRef.current.serverTransfer && moveTargets.length > 0 && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <FolderInput />
              {t("mail.context.moveToServer") + batchSuffix}
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="max-h-72 w-52 overflow-y-auto">
              {moveTargets.map((folder) => (
                <ContextMenuItem
                  key={folder.name}
                  onSelect={() =>
                    actionsRef.current.serverTransfer?.(
                      resolveIds(),
                      m.accountId,
                      folder.name,
                      "move",
                    )
                  }
                >
                  <Folder />
                  <span className="truncate">
                    {localizedFolderLabel(folder, folder.displayName || folder.name)}
                  </span>
                </ContextMenuItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        {actionsRef.current.serverTransfer && copyTargets.length > 0 && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <Copy />
              {t("mail.context.copyToServer") + batchSuffix}
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="max-h-72 w-52 overflow-y-auto">
              {copyTargets.map((folder) => (
                <ContextMenuItem
                  key={folder.name}
                  onSelect={() =>
                    actionsRef.current.serverTransfer?.(
                      resolveIds(),
                      m.accountId,
                      folder.name,
                      "copy",
                    )
                  }
                >
                  <Folder />
                  <span className="truncate">
                    {localizedFolderLabel(folder, folder.displayName || folder.name)}
                  </span>
                </ContextMenuItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        <ContextMenuItem
          onSelect={() => actionsRef.current.openMoveFolder(m, useSelection)}
        >
          <Folder />
          {t("archive.moveLocalFolder") + batchSuffix}
        </ContextMenuItem>
        <ContextMenuItem
          variant="destructive"
          onSelect={() =>
            actionsRef.current.mutate(
              resolveIds(),
              "trash",
              String(!m.trashed),
              useSelection ? grouped : false,
            )
          }
        >
          {m.trashed ? <Undo2 /> : <Trash2 />}
          {(m.trashed
            ? t("archive.restoreLocalMessage")
            : t("mail.folder.moveLocalTrash")) + batchSuffix}
        </ContextMenuItem>
        {!useSelection && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem onSelect={() => actionsRef.current.compose(m)}>
              <Reply />
              {t("reader.reply")}
              <ContextMenuShortcut>
                {mailShortcutKeys.reply}
              </ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem
              onSelect={() => actionsRef.current.compose(m, false, true)}
            >
              <ReplyAll />
              {t("common.reply")}
              <ContextMenuShortcut>
                {mailShortcutKeys.replyAll}
              </ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem
              onSelect={() => actionsRef.current.compose(m, true)}
            >
              <ArrowRight />
              {t("reader.forward")}
              <ContextMenuShortcut>
                {mailShortcutKeys.forward}
              </ContextMenuShortcut>
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
});
