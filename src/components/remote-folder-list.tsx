import { t, useLanguage } from "@/lib/i18n";
import type { PointerEvent as ReactPointerEvent, ReactNode } from "react";
import {
  Fragment,
  memo,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Archive,
  AlertCircle,
  ChevronRight,
  FileText,
  Folder,
  FolderOpen,
  Inbox,
  MailWarning,
  Mail,
  Pencil,
  Send,
  ShieldAlert,
  Star,
  Trash2,
} from "lucide-react";
import { Button } from "./ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "./ui/context-menu";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "./ui/collapsible";
import {
  remoteFolderTree,
  sortFoldersByOrder,
  moveFolderInOrder,
  localizedFolderLabel,
  sidebarFolderError,
  type FolderNode,
} from "../lib/remote-folders";
import type { RemoteFolder } from "../lib/types";

export const RemoteFolderList = memo(function RemoteFolderList({
  folders,
  selected,
  selectedTree = false,
  starredSelected = false,
  unread = {},
  starredUnread = 0,
  onSelect,
  onSelectStarred,
  onMarkRead,
  onRenameFolder,
  onDeleteFolder,
  order = [],
  onReorder,
  accountPrefix,
  accountColor,
  accountMenuItems,
}: {
  folders: RemoteFolder[];
  selected: string;
  selectedTree?: boolean;
  starredSelected?: boolean;
  unread?: Record<string, { direct: number; tree: number }>;
  starredUnread?: number;
  onSelect: (name: string, tree: boolean, delimiter: string) => void;
  onSelectStarred?: () => void;
  onMarkRead?: (
    name: string,
    tree: boolean,
    delimiter: string,
    starred: boolean,
  ) => void;
  onRenameFolder?: (folder: RemoteFolder) => void;
  onDeleteFolder?: (folder: RemoteFolder) => void;
  order?: string[];
  onReorder?: (names: string[]) => void;
  accountPrefix?: string;
  accountColor?: number;
  accountMenuItems?: ReactNode;
}) {
  const language = useLanguage();

  const ordered = useMemo(
    () => sortFoldersByOrder(folders, order),
    [folders, order],
  );
  const tree = useMemo(
    () => remoteFolderTree(ordered, { preserveOrder: order.length > 0 }),
    [ordered, language, order.length],
  );

  const [dragPath, setDragPath] = useState<string | null>(null);
  const [dropAt, setDropAt] = useState<{
    path: string;
    place: "before" | "after";
  } | null>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const pending = useRef<{
    path: string;
    parent: string;
    x: number;
    y: number;
    pointerId: number;
  } | null>(null);
  const active = useRef<string | null>(null);
  const dropAtRef = useRef<{ path: string; place: "before" | "after" } | null>(
    null,
  );
  const suppressClick = useRef(false);

  // 按住文件夹拖动 4px 后进入拖拽：只允许在同一层里换位置。
  const beginDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!onReorder || event.button !== 0) return;
    const target = event.target as HTMLElement | null;
    if (!target || target.closest("[data-no-drag]")) return;
    const row = target.closest<HTMLElement>(".remote-folder-row");
    const path = row?.dataset.folderPath ?? "";
    // 跳过虚拟「星标邮件」等无 folderPath 的行。
    if (!row || !path) return;
    pending.current = {
      path,
      parent: row.dataset.folderParent ?? "",
      x: event.clientX,
      y: event.clientY,
      pointerId: event.pointerId ?? 0,
    };
  };

  useEffect(() => {
    const move = (event: PointerEvent) => {
      const start = pending.current;
      if (!start || (event.pointerId ?? 0) !== start.pointerId) return;
      if (!active.current) {
        // 4px 阈值要算平面距离：侧栏里横向拖也一样常见，只看 clientY 会让
        // 「斜着往左拖」一直进不了拖拽态，手感就是拖不动。
        if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < 4)
          return;
        active.current = start.path;
        setDragPath(start.path);
      }
      const host = hostRef.current;
      if (!host) return;
      const rows = [
        ...host.querySelectorAll<HTMLElement>(".remote-folder-row"),
      ].filter(
        (row) =>
          Boolean(row.dataset.folderPath) &&
          (row.dataset.folderParent ?? "") === start.parent &&
          row.dataset.folderPath !== start.path,
      );
      let hit: { path: string; place: "before" | "after" } | null = null;
      for (const row of rows) {
        const box = row.getBoundingClientRect();
        if (event.clientY < box.top + box.height / 2) {
          hit = { path: row.dataset.folderPath ?? "", place: "before" };
          break;
        }
        hit = { path: row.dataset.folderPath ?? "", place: "after" };
      }
      dropAtRef.current = hit;
      setDropAt(hit);
    };
    const up = (event: PointerEvent) => {
      const start = pending.current;
      if (!start || (event.pointerId ?? 0) !== start.pointerId) return;
      const dragged = active.current;
      const drop = dropAtRef.current;
      pending.current = null;
      active.current = null;
      dropAtRef.current = null;
      setDragPath(null);
      setDropAt(null);
      // 拖过一次就不再当成点击，避免松手顺带切到别的文件夹。
      suppressClick.current = !!dragged;
      if (!dragged || !drop || !onReorder) return;
      const next = moveFolderInOrder(tree, dragged, drop.path, drop.place);
      if (next) onReorder(next);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
    };
  }, [tree, onReorder]);
  const hasFlagged = folders.some((folder) =>
    folder.roles?.includes("flagged"),
  );
  const formatLabel = (text: string) =>
    accountPrefix ? `${accountPrefix} - ${text}` : text;
  const starred = !hasFlagged && onSelectStarred && (
    <div
      className="remote-folder-row"
      key="virtual-starred"
      data-mail-drop-kind="starred"
      data-mail-drop-label={formatLabel(t("common.starredMail"))}
    >
      <span className="folder-toggle-space" />
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <Button
            variant="ghost"
            size="sm"
            className={`nav-item folder-item ${starredSelected ? "active" : ""}`}
            title={formatLabel(t("common.starredMail"))}
            onClick={onSelectStarred}
          >
            {accountPrefix !== undefined && accountColor !== undefined && (
              <span
                className={`account-dot account-dot-inline color-${accountColor}`}
                aria-hidden="true"
              />
            )}
            <Star data-icon="inline-start" />
            <span className="truncate">
              {formatLabel(t("common.starredMail"))}
            </span>
            {starredUnread > 0 && (
              <em
                aria-label={t("server.folder.unreadMessages", {
                  value0: starredUnread,
                })}
              >
                {starredUnread}
              </em>
            )}
          </Button>
        </ContextMenuTrigger>
        <ContextMenuContent>
          <ContextMenuItem onSelect={() => onMarkRead?.("", false, "", true)}>
            {t("common.markRead")}
          </ContextMenuItem>
          {accountMenuItems && (
            <>
              <ContextMenuSeparator />
              <ContextMenuSub>
                <ContextMenuSubTrigger>
                  {t("account.manageActions")}
                </ContextMenuSubTrigger>
                <ContextMenuSubContent className="w-56">
                  {accountMenuItems}
                </ContextMenuSubContent>
              </ContextMenuSub>
            </>
          )}
        </ContextMenuContent>
      </ContextMenu>
    </div>
  );
  const hasInbox = tree.some((node) => node.folder?.roles?.includes("inbox"));
  return (
    <div
      className={`remote-folder-tree${dragPath ? " is-dragging" : ""}`}
      ref={hostRef}
      onPointerDown={beginDrag}
      onDragStart={(event) => {
        if (onReorder) event.preventDefault();
      }}
      onClickCapture={(event) => {
        if (!suppressClick.current) return;
        suppressClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      {!hasInbox && starred}
      {tree.map((node) => (
        <Fragment key={node.key}>
          <FolderBranch
            node={node}
            parentPath=""
            dragPath={dragPath}
            dropAt={dropAt}
            selected={selected}
            selectedTree={selectedTree}
            unread={unread}
            starredSelected={starredSelected}
            starredUnread={starredUnread}
            onSelect={onSelect}
            onSelectStarred={onSelectStarred}
            onMarkRead={onMarkRead}
            onRenameFolder={onRenameFolder}
            onDeleteFolder={onDeleteFolder}
            accountPrefix={accountPrefix}
            accountColor={accountColor}
            accountMenuItems={accountMenuItems}
          />
          {node.folder?.roles?.includes("inbox") && starred}
        </Fragment>
      ))}
    </div>
  );
});

function FolderBranch({
  node,
  parentPath,
  dragPath,
  dropAt,
  selected,
  selectedTree,
  unread,
  starredSelected,
  starredUnread,
  onSelect,
  onSelectStarred,
  onMarkRead,
  onRenameFolder,
  onDeleteFolder,
  accountPrefix,
  accountColor,
  accountMenuItems,
}: {
  node: FolderNode;
  parentPath: string;
  dragPath: string | null;
  dropAt: { path: string; place: "before" | "after" } | null;
  selected: string;
  selectedTree: boolean;
  unread: Record<string, { direct: number; tree: number }>;
  starredSelected: boolean;
  starredUnread: number;
  onSelect: (name: string, tree: boolean, delimiter: string) => void;
  onSelectStarred?: () => void;
  onMarkRead?: (
    name: string,
    tree: boolean,
    delimiter: string,
    starred: boolean,
  ) => void;
  onRenameFolder?: (folder: RemoteFolder) => void;
  onDeleteFolder?: (folder: RemoteFolder) => void;
  accountPrefix?: string;
  accountColor?: number;
  accountMenuItems?: ReactNode;
}) {
  const containsSelected = (node: FolderNode): boolean =>
    node.path === selected || node.children.some(containsSelected);
  const hasChildren = node.children.length > 0;
  const flagged = !!node.folder?.roles?.includes("flagged");
  const activePath = containsSelected(node);
  const [open, setOpen] = useState(activePath);
  const RoleIcon = {
    inbox: Inbox,
    sent: Send,
    drafts: FileText,
    trash: Trash2,
    junk: ShieldAlert,
    archive: Archive,
    all: Mail,
    flagged: Star,
    important: MailWarning,
  }[node.folder?.roles?.[0] || "inbox"];
  const Icon = node.folder?.roles?.length
    ? RoleIcon
    : open && hasChildren
      ? FolderOpen
      : Folder;
  const unreadCount = unread[node.path];
  const count = flagged
    ? starredUnread
    : hasChildren
      ? unreadCount?.tree
      : unreadCount?.direct;
  const showUnread = !node.folder?.roles?.some(
    (role) => role === "sent" || role === "drafts",
  );
  const showMarkRead = !node.folder?.roles?.some(
    (role) => role === "inbox" || role === "drafts" || role === "sent",
  );
  const manageFolder =
    !!node.folder?.selectable &&
    !node.folder.roles?.length &&
    node.folder.name.toUpperCase() !== "INBOX";
  const hasFolderMenu =
    showMarkRead ||
    (manageFolder && (onRenameFolder || onDeleteFolder)) ||
    Boolean(accountMenuItems);
  const rawLabel = localizedFolderLabel(node.folder, node.label);
  const displayLabel = accountPrefix ? `${accountPrefix} - ${rawLabel}` : rawLabel;
  const active = flagged
    ? starredSelected
    : node.path === selected && hasChildren === selectedTree;
  const syncError = node.folder && sidebarFolderError(node.folder);
  useEffect(() => {
    if (activePath) setOpen(true);
  }, [activePath]);
  const dropClass =
    dropAt?.path === node.path ? ` drop-${dropAt.place}` : "";
  const dropKind = flagged ? "starred" : node.folder ? "remote" : undefined;
  const row = (
    <div
      className={`remote-folder-row${dragPath === node.path ? " is-dragging" : ""}${dropClass}`}
      data-folder-path={node.path}
      data-folder-parent={parentPath}
      data-folder-reorder={node.folder || hasChildren ? "true" : undefined}
      data-mail-drop-kind={dropKind}
      data-mail-drop-account={dropKind === "remote" ? node.folder?.accountId : undefined}
      data-mail-drop-folder={dropKind === "remote" ? node.folder?.name : undefined}
      data-mail-drop-label={displayLabel}
      data-mail-drop-selectable={
        dropKind === "remote" ? String(Boolean(node.folder?.selectable)) : undefined
      }
      data-mail-drop-error={dropKind === "remote" ? String(Boolean(syncError)) : undefined}
      data-mail-drag-expand={hasChildren && !open ? "folder" : undefined}
    >
      {hasChildren ? (
        <CollapsibleTrigger asChild>
          <Button
            variant="ghost"
            size="icon-xs"
            data-mail-drag-expand-trigger="true"
            aria-label={t("server.folder.folder", {
              value0: open
                ? t("reader.recipients.collapse")
                : t("server.folder.expand"),
              value1: node.label,
            })}
          >
            <ChevronRight className={open ? "rotate-90" : ""} />
          </Button>
        </CollapsibleTrigger>
      ) : (
        <span className="folder-toggle-space" />
      )}
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <Button
            variant="ghost"
            size="sm"
            className={`nav-item folder-item ${active ? "active" : ""}`}
            title={syncError || (accountPrefix ? displayLabel : node.folder?.displayName || node.label)}
            aria-current={active ? "page" : undefined}
            onClick={() => {
              if (flagged && onSelectStarred) {
                onSelectStarred();
              } else if (hasChildren) {
                setOpen(true);
                onSelect(node.path, true, node.delimiter || "");
              } else if (node.folder?.selectable) {
                onSelect(node.folder.name, false, "");
              }
            }}
            disabled={!node.folder?.selectable && !hasChildren}
          >
            {accountPrefix !== undefined && accountColor !== undefined && (
              <span
                className={`account-dot account-dot-inline color-${accountColor}`}
                aria-hidden="true"
              />
            )}
            <Icon data-icon="inline-start" />
            <span className="truncate">{displayLabel}</span>
            {showUnread && !!count && (
              <em
                aria-label={t("server.folder.unreadMessages", {
                  value0: count,
                })}
              >
                {count}
              </em>
            )}
            {syncError && (
              <AlertCircle
                className="text-destructive"
                aria-label={t("mail.folder.sourceQuarantined")}
              />
            )}
          </Button>
        </ContextMenuTrigger>
        {hasFolderMenu && (
          <ContextMenuContent>
            {showMarkRead && (
              <ContextMenuItem
                onSelect={() =>
                  onMarkRead?.(
                    flagged ? "" : node.path,
                    !flagged && hasChildren,
                    flagged ? "" : node.delimiter || "",
                    flagged,
                  )
                }
              >
                {t("common.markRead")}
              </ContextMenuItem>
            )}
            {showMarkRead && manageFolder && <ContextMenuSeparator />}
            {manageFolder && onRenameFolder && (
              <ContextMenuItem onSelect={() => onRenameFolder(node.folder!)}>
                <Pencil />
                {t("account.renameRemoteFolder")}
              </ContextMenuItem>
            )}
            {manageFolder && onDeleteFolder && (
              <ContextMenuItem
                variant="destructive"
                onSelect={() => onDeleteFolder(node.folder!)}
              >
                <Trash2 />
                {t("account.deleteRemoteFolderShort")}
              </ContextMenuItem>
            )}
            {accountMenuItems && (
              <>
                {(showMarkRead ||
                  (manageFolder && (onRenameFolder || onDeleteFolder))) && (
                  <ContextMenuSeparator />
                )}
                <ContextMenuSub>
                  <ContextMenuSubTrigger>
                    {t("account.manageActions")}
                  </ContextMenuSubTrigger>
                  <ContextMenuSubContent className="w-56">
                    {accountMenuItems}
                  </ContextMenuSubContent>
                </ContextMenuSub>
              </>
            )}
          </ContextMenuContent>
        )}
      </ContextMenu>
    </div>
  );
  if (!hasChildren) return row;
  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      {row}
      <CollapsibleContent className="remote-folder-children">
        {node.children.map((child) => (
          <FolderBranch
            key={child.key}
            parentPath={node.path}
            dragPath={dragPath}
            dropAt={dropAt}
            node={child}
            selected={selected}
            selectedTree={selectedTree}
            unread={unread}
            starredSelected={starredSelected}
            starredUnread={starredUnread}
            onSelect={onSelect}
            onSelectStarred={onSelectStarred}
            onMarkRead={onMarkRead}
            onRenameFolder={onRenameFolder}
            onDeleteFolder={onDeleteFolder}
            accountPrefix={accountPrefix}
            accountColor={accountColor}
            accountMenuItems={accountMenuItems}
          />
        ))}
      </CollapsibleContent>
    </Collapsible>
  );
}
