import { dateLocale, t, type TranslationKey } from "./i18n";
import type { Account, RemoteFolder } from "./types";

const gmailContainer = (name: string) =>
  ["[gmail]", "[google mail]", "[googlemail]"].includes(name.toLowerCase());

// These provider roots group mailboxes; they never identify a mailbox source.
export function providerFolderContainer(
  account: Pick<Account, "incomingHost">,
  folder: RemoteFolder,
) {
  const host = account.incomingHost.toLowerCase();
  return (
    !folder.roles?.length &&
    ((["imap.qq.com", "imap.exmail.qq.com"].includes(host) &&
      ["其他文件夹", "我的文件夹"].includes(folder.displayName)) ||
      (host === "imap.gmail.com" && gmailContainer(folder.name)))
  );
}

export function sidebarFolderError(folder: RemoteFolder) {
  if (
    !folder.selectable &&
    (["其他文件夹", "我的文件夹"].includes(folder.displayName) ||
      gmailContainer(folder.name)) &&
    (folder.syncError?.includes("服务器报告该文件夹为空，但又返回邮件 UID") ||
      folder.syncError?.includes("服务器未返回该文件夹的邮件数量") ||
      (gmailContainer(folder.name) &&
        folder.syncError?.includes("[NONEXISTENT]")))
  )
    return undefined;
  return folder.syncError;
}

// Old persisted sync summaries can outlive corrected LIST metadata. Suppress
// only the known container-selection failure; keep other folders/errors visible.
export function sidebarAccountError(account: Account, folders: RemoteFolder[]) {
  if (!account.error) return null;
  const summary =
    /；其余文件夹已继续检查，本次新增 \d+ 封邮件$/.exec(account.error)?.[0] ||
    "";
  const failures = account.error.slice(
    0,
    account.error.length - summary.length,
  );
  const visible = failures.split(/；(?=文件夹「)/).filter((failure) => {
    const name = /^文件夹「([^」]+)」/.exec(failure)?.[1];
    if (!name) return true;
    const folder = folders.find(
      (folder) =>
        folder.accountId === account.id &&
        (folder.name === name || folder.displayName === name) &&
        providerFolderContainer(account, folder),
    );
    return (
      !folder ||
      !!sidebarFolderError({ ...folder, selectable: false, syncError: failure })
    );
  });
  if (!visible.length) return null;
  return visible.join("；") + summary;
}

export interface FolderNode {
  key: string;
  path: string;
  delimiter: string | null;
  label: string;
  folder?: RemoteFolder;
  children: FolderNode[];
}

// The delimiter belongs to the server. A slash in a NIL-delimited name is
// literal text; display labels must never be passed back to IMAP SELECT.
export function remoteFolderTree(
  folders: RemoteFolder[],
  options?: { preserveOrder?: boolean },
): FolderNode[] {
  const roots: FolderNode[] = [];
  const nodes = new Map<string, FolderNode>();
  for (const folder of folders) {
    const separator = folder.delimiter;
    const parts = separator ? folder.name.split(separator) : [folder.name];
    const labels = separator
      ? folder.displayName.split(separator)
      : [folder.displayName];
    let children = roots;
    for (let i = 0; i < parts.length; i++) {
      const path = parts.slice(0, i + 1).join(separator || "");
      const key = `${folder.accountId}:${path}`;
      let node = nodes.get(key);
      if (!node) {
        node = {
          key,
          path,
          delimiter: separator,
          label: labels.length === parts.length ? labels[i] : parts[i],
          children: [],
        };
        nodes.set(key, node);
        children.push(node);
      }
      if (i === parts.length - 1) {
        node.folder = folder;
        node.label =
          labels.length === parts.length ? labels[i] : folder.displayName;
      }
      children = node.children;
    }
  }
  // Some servers expose an isolated empty placeholder although the account
  // has no user folders. Keep a real parent when it has children.
  for (let i = roots.length - 1; i >= 0; i--) {
    const node = roots[i];
    if (
      ["其他文件夹", "我的文件夹"].includes(node.label) &&
      node.children.length === 0 &&
      (node.folder?.syncError || node.folder?.selectable === false)
    )
      roots.splice(i, 1);
    else if (
      gmailContainer(node.path) &&
      (!node.folder || node.folder.selectable === false)
    )
      roots.splice(i, 1, ...node.children);
  }
  const sort = (nodes: FolderNode[]) => {
    const rank = (node: FolderNode) => {
      const role =
        node.folder?.roles?.[0] ||
        (node.folder?.name.toUpperCase() === "INBOX" ? "inbox" : "");
      const index = [
        "inbox",
        "flagged",
        "important",
        "sent",
        "drafts",
        "archive",
        "all",
        "junk",
        "trash",
      ].indexOf(role);
      return index < 0 ? 9 : index;
    };
    nodes.sort(
      (a, b) =>
        rank(a) - rank(b) || a.label.localeCompare(b.label, dateLocale()),
    );
    nodes.forEach((n) => sort(n.children));
  };
  // 用户自己拖过顺序时，保持传进来的顺序（sortFoldersByOrder 已经排好），
  // 否则默认按角色优先级 + 名称排。
  if (!options?.preserveOrder) sort(roots);
  return roots;
}

export function remoteFolderLabel(folder: RemoteFolder) {
  const label = folder.delimiter
    ? folder.displayName.split(folder.delimiter).at(-1) || folder.displayName
    : folder.displayName;
  return localizedFolderLabel(folder, label);
}

export function localizedFolderLabel(
  folder: RemoteFolder | undefined,
  label: string,
) {
  const labels: Record<string, TranslationKey> = {
    inbox: "mail.folder.inbox",
    sent: "common.sent",
    drafts: "mail.folder.drafts",
    trash: "server.folder.trash",
    junk: "server.folder.junk",
    archive: "common.archive",
    all: "mail.navigation.all",
    flagged: "common.starredMail",
    important: "server.folder.important",
  };
  const role =
    folder?.roles?.[0] ||
    (folder?.name.toUpperCase() === "INBOX" ? "inbox" : "");
  return role && labels[role] ? t(labels[role]) : label;
}

// 侧边栏文件夹顺序（爹地 11-30 要求可以拖动重排）：order 是用户拖出来的
// 文件夹名序列，没排过序的文件夹保持服务器原始顺序排在后面。
export function sortFoldersByOrder(
  folders: RemoteFolder[],
  order: string[] = [],
): RemoteFolder[] {
  if (!order.length) return folders;
  const rank = new Map(order.map((name, index) => [name, index]));
  const fallback = Number.MAX_SAFE_INTEGER;
  return [...folders].sort(
    (a, b) => (rank.get(a.name) ?? fallback) - (rank.get(b.name) ?? fallback),
  );
}

function sameParentList(
  nodes: FolderNode[],
  from: string,
  to: string,
): FolderNode[] | null {
  if (nodes.some((node) => node.path === from) && nodes.some((node) => node.path === to))
    return nodes;
  for (const node of nodes) {
    const found = node.children.length
      ? sameParentList(node.children, from, to)
      : null;
    if (found) return found;
  }
  return null;
}

function findNode(tree: FolderNode[], path: string): FolderNode | null {
  for (const node of tree) {
    if (node.path === path) return node;
    const found = findNode(node.children, path);
    if (found) return found;
  }
  return null;
}

function subtreeFolderNames(node: FolderNode): string[] {
  const names: string[] = [];
  const walk = (current: FolderNode) => {
    if (current.folder) names.push(current.folder.name);
    for (const child of current.children) walk(child);
  };
  walk(node);
  return names;
}

// 把 from 挪到 to 的前面/后面，返回完整的文件夹名序列（同父才允许，跨层不动）。
// 带子夹的父节点（含虚拟容器）连同整棵子树一起移动，避免子夹仍排在前面导致
// remoteFolderTree 重建时把父节点拉回原位。
export function moveFolderInOrder(
  tree: FolderNode[],
  from: string,
  to: string,
  place: "before" | "after",
): string[] | null {
  if (from === to) return null;
  if (!sameParentList(tree, from, to)) return null;
  const fromNode = findNode(tree, from);
  const toNode = findNode(tree, to);
  if (!fromNode || !toNode) return null;
  const fromNames = subtreeFolderNames(fromNode);
  const toNames = subtreeFolderNames(toNode);
  if (!fromNames.length || !toNames.length) return null;

  const allNames: string[] = [];
  const walk = (nodes: FolderNode[]) => {
    for (const node of nodes) {
      if (node.folder) allNames.push(node.folder.name);
      walk(node.children);
    }
  };
  walk(tree);

  const moving = new Set(fromNames);
  const rest = allNames.filter((name) => !moving.has(name));
  const targetAnchor =
    place === "before" ? toNames[0] : toNames[toNames.length - 1];
  const index = rest.indexOf(targetAnchor);
  if (index < 0) return null;
  rest.splice(place === "before" ? index : index + 1, 0, ...fromNames);
  return rest;
}
