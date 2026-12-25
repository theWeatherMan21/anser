import { CalendarDays } from "lucide-react";
import { Workbench } from "@/components/workbench";
import type { WorkItem } from "@/lib/workbench";
import { AiEnabledContext, useAiPreference } from "@/hooks/use-ai-preference";
import { AiPreference } from "./components/ai-preference";
import { mailAiSettingsEvent } from "@/lib/mail-ai";
import {
  chooseBestPreview,
  isDirtyPreview,
  needsPreviewBackfill,
  shouldReplacePreview,
} from "./lib/mail-preview";
import {
  computeCmdClickSelection,
  computeRangeSelection,
  evaluateMailDrop,
  findDragExpandElement,
  findMailDropTarget,
  type MailDropTarget,
} from "./lib/mail-drag";
import { directorySource } from "./lib/server-destinations";
import { DesktopTitlebar } from "./components/desktop-titlebar";
import {
  createMailListTimeFormatter,
  dateLocale,
  formatMailTime,
  interfaceLanguageRevision,
  setInterfaceLanguage,
  t,
  useLanguage,
  type InterfaceLanguage,
} from "@/lib/i18n";
import { LanguageSettings } from "./components/language-settings";
import { WorkspaceSettings } from "./components/workspace-settings";
import { MailTabSettings } from "./components/mail-tab-settings";
import {
  MailReaderTabs,
  type MailReaderTab,
} from "./components/mail-reader-tabs";
import { ComposeQuoteSettings } from "./components/compose-quote-settings";
import {
  ComposeDefaultsSettings,
  SYSTEM_COMPOSE_DEFAULTS,
  type ReadingComposeDefaults,
} from "./components/compose-defaults-settings";
import { OpenPgpSettings } from "./components/openpgp-settings";
import { OpenPgpIndicator } from "./components/openpgp-banner";
import { TaskCellText, TaskDataTable } from "./components/task-data-table";
import {
  TaskPanelHeader,
  TaskPanelCollapsible,
  TaskPanelExpansionContext,
} from "./components/task-panel-header";
import { SettingsLayout } from "./components/settings-layout";
import type {
  FolderRecon,
  PreviewBackfillResult,
  SyncAllOutcome,
} from "./lib/types";
import { EmlViewer } from "./components/eml-viewer";
import { MailStorageStatus } from "./components/mail-storage-status";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "./components/ui/empty";
import { MailFilters } from "./components/mail-filters";
import { ArchiveLocation } from "./components/archive-location";
import { MailSignatures } from "./components/mail-signatures";
import { version as appVersion } from "../package.json";
import { useConfirmation } from "./hooks/use-confirmation";
import { useNotificationMail } from "./hooks/use-notification-mail";
import {
  Tooltip,
  TooltipTrigger,
  TooltipContent,
} from "./components/ui/tooltip";
import {
  Collapsible,
  CollapsibleTrigger,
  CollapsibleContent,
} from "./components/ui/collapsible";
import { Skeleton } from "./components/ui/skeleton";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "./components/ui/context-menu";
import {
  MailListRow,
  type MailListRowActions,
} from "./components/mail-list-row";
import { Separator } from "./components/ui/separator";
import { FolderHealthPanel } from "./components/folder-health";
import { SyncFailuresPanel } from "./components/sync-failures";
import { DiagnosticLogsCard } from "./components/diagnostic-logs";
import { applyAccountOrder, moveAccountId } from "./lib/account-order";
import { Alert, AlertTitle, AlertDescription } from "./components/ui/alert";
import { ServerOperations } from "./components/server-operations";
import { DirectoryOperationsPanel } from "./components/server-copy";
import { ServerDirectoryMenu } from "./components/server-directory-menu";
import { FolderMappingDialog } from "./components/folder-mapping-dialog";
import { RetentionDialog } from "./components/retention-dialog";
import { ArchiveJobsPanel } from "./components/archive-jobs";
import { FileAssociations } from "./components/file-associations";
import { EmlImports } from "./components/eml-imports";
import { RemoteFolderList } from "./components/remote-folder-list";
import { remoteFolderLabel, sidebarAccountError } from "./lib/remote-folders";
import { printMail } from "./lib/mail-print";
import { coalesceRefresh, throttledRefresh } from "./lib/refresh-queue";
import { ConversationReader } from "./components/conversation-reader";
import { replyHeaders } from "./lib/conversations";
import { FolderInput } from "./components/folder-input";
import { useTheme } from "./lib/theme";
import { AppearanceSettings } from "./components/appearance-settings";
import { ToggleGroup, ToggleGroupItem } from "./components/ui/toggle-group";
import { disableNativeContextMenu } from "./lib/context-menu";
import { trackPointerFocus } from "./lib/webview-keys";
import { useScrollFade } from "./lib/scroll-fade";
import { NavigationLayout, MailLayout, twoPaneWidth } from "./components/resizable-layout";
import {
  MailBodySkeleton,
  MailListSkeleton,
  MailReaderSkeleton,
} from "./components/mail-skeleton";
import { ScrollArea } from "./components/ui/scroll-area";
import { ReaderWelcome } from "./components/reader-welcome";
import {
  MailActivityOverview,
  type ActivityScope,
} from "./components/mail-activity";
import { activityDayBounds } from "./lib/mail-activity";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import {
  Archive,
  ArrowDownToLine,
  HardDriveDownload,
  ArrowLeft,
  ArrowRight,
  CheckCheck,
  ChevronDown,
  ChevronRight,
  Cloud,
  Copy,
  FileText,
  Folder,
  FolderInput as FolderInputIcon,
  FolderPlus,
  GripVertical,
  HardDrive,
  Inbox,
  Info,
  Keyboard,
  ListFilter,
  Mail as MailIcon,
  MailOpen,
  Mails,
  Maximize2,
  Minimize2,
  MoreHorizontal,
  MessagesSquare,
  List,
  ListChecks,
  Paperclip,
  PauseCircle,
  Pin,
  PinOff,
  Plus,
  Printer,
  Square,
  RefreshCw,
  Reply,
  ReplyAll,
  UsersRound,
  History,
  Search,
  Send,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  SquarePen,
  Star,
  Tag,
  Sun,
  Moon,
  Monitor,
  Trash2,
  X,
  LogOut,
  ExternalLink,
  AlertCircle,
  Undo2,
  PenLine,
} from "lucide-react";
import { Button } from "./components/ui/button";
import {
  Sidebar,
  SidebarContent,
  SidebarHeader,
  SidebarFooter,
  SidebarInset,
  SidebarProvider,
  SidebarTrigger,
} from "./components/ui/sidebar";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "./components/ui/card";
import { Badge } from "./components/ui/badge";
import { Checkbox } from "./components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "./components/ui/dropdown-menu";
import { Input } from "./components/ui/input";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
} from "./components/ui/input-group";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "./components/ui/dialog";
import { Toaster, toast } from "sonner";
import { AccountDialog } from "./components/account-dialog";
import { CreateRemoteFolderDialog } from "./components/create-remote-folder-dialog";
import {
  DeleteRemoteFolderDialog,
  RenameRemoteFolderDialog,
  type RemoteFolderTarget,
} from "./components/remote-folder-actions";
import { MailProviderIcon } from "./components/mail-provider-icon";
import { RulesPanel } from "./components/rules-panel";
import { ComposeDialog } from "./components/compose-dialog";
import {
  globalMailShortcut,
  mailShortcut,
  mailShortcutKeys,
} from "./lib/mail-shortcuts";
import { ShortcutsDialog } from "./components/shortcuts-dialog";
import { MailActionTooltip } from "./components/mail-action-tooltip";
import { MailUnsubscribe } from "./components/mail-unsubscribe";
import { ContactsPanel } from "./components/contacts-panel";
import { BulkComposePanel } from "./components/bulk-compose-panel";
import { OutboxPanel } from "./components/outbox-panel";
import { ArchiveIntegrity } from "./components/archive-integrity";
import { ArchiveSizeMetric, ArchiveTier } from "./components/archive-tier";
import { StorageTools } from "./components/storage-tools";
import { MailTranslationSettings } from "./components/mail-translation-settings";
import { NetworkProxySettings } from "./components/network-proxy-settings";
import { ReadingCacheSettings } from "./components/reading-cache-settings";
import { DeleteArchiveDialog } from "./components/delete-archive-dialog";
import { RemoveAccountDialog } from "./components/remove-account-dialog";
import {
  replyRecipients,
  parseAddresses,
  formatAddress,
  displayAddresses,
} from "./lib/addresses";
import { MailRecipients } from "./components/mail-recipients";
import { SenderIdentity } from "./components/contact-address";
import {
  hasDraftContent,
  sanitizeComposeHtml,
  textToHtml,
} from "./lib/compose-format";
import { saveContactAddress } from "./lib/contact-actions";
import { parseMailtoLink } from "./lib/mailto";
import { tagColorClass } from "./lib/tag-colors";
import {
  mailPage,
  mailNeighbor,
  call,
  initialSnapshot,
  native,
  publicPreview,
  enterDemo,
  leaveDemo,
  isDemo,
  restoreDemo,
  newDraft,
} from "./lib/api";
import { senderName, providers } from "./lib/providers";
import type {
  MailPage,
  MailNeighbor,
  Query,
  Detail,
  Mail,
  Compose,
  Account,
  Address,
  RemoteFolder,
  Preferences,
} from "./lib/types";
import { mailLink } from "./lib/mail-html";
import { invoke } from "@tauri-apps/api/core";
restoreDemo();
const viewNames: Record<string, string> = {
  get all() {
    return t("mail.navigation.all");
  },
  get unread() {
    return t("reader.unreadMail");
  },
  get starred() {
    return t("common.starredMail");
  },
  get sent() {
    return t("common.sent");
  },
  get trash() {
    return t("mail.folder.localTrash");
  },
  get local() {
    return t("archive.localArchive");
  },
};
function savedListMode(): "conversations" | "messages" {
  try {
    return localStorage.getItem("mail-list-mode") === "messages"
      ? "messages"
      : "conversations";
  } catch {
    return "conversations";
  }
}
function queryScope(query: Query) {
  return JSON.stringify({ ...query, limit: 0 });
}
export default function App({
  initialPage = "mail",
  initialSettingsSection = "accounts",
  initialMailId = "",
  initialDraft = null,
}: {
  initialPage?: "mail" | "settings" | "rules";
  initialSettingsSection?: "accounts" | "archive";
  initialMailId?: string;
  initialDraft?: Compose | null;
} = {}) {
  const language = useLanguage();
  const [overviewPage, setOverviewPage] = useState<"welcome" | "activity">(
    "welcome",
  );
  const overviewLogo = useRef<HTMLButtonElement>(null);
  const focusOverviewLogo = useRef(false);
  useLayoutEffect(() => {
    if (focusOverviewLogo.current) {
      focusOverviewLogo.current = false;
      overviewLogo.current?.focus({ preventScroll: true });
    }
  }, [overviewPage]);
  function toggleOverviewPage() {
    focusOverviewLogo.current = true;
    setOverviewPage((current) =>
      current === "welcome" ? "activity" : "welcome",
    );
  }
  const [activityScope, setActivityScope] = useState<ActivityScope>({
    year: null,
    accountId: "",
    direction: "all",
  });
  const { askConfirmation, confirmationDialog } = useConfirmation();
  const [removingAccount, setRemovingAccount] = useState<Account | null>(null);
  const sidebarScrollFade = useScrollFade("vertical");
  const accountTextFade = useScrollFade("horizontal");
  const mailListScrollFade = useScrollFade("vertical");
  useEffect(() => disableNativeContextMenu(document), []);
  useEffect(() => trackPointerFocus(document), []);
  const [data, setData] = useState<MailPage>(() => ({
      ...initialSnapshot(),
      nextCursor: null,
      revision: 0,
      reset: false,
      bodyCoverage: { known: 0, unknown: 0 },
    })),
    [query, setQuery] = useState<Query>({
      view: "all",
      accountId: "",
      search: "",
      folder: "",
      limit: 200,
      unreadOnly: false,
      excludeSent: true,
      listMode: savedListMode(),
    }),
    [folderLoading, setFolderLoading] = useState<string[]>([]),
    [collapsedAccounts, setCollapsedAccounts] = useState<string[]>([]),
    [folderErrors, setFolderErrors] = useState<Record<string, string>>({}),
    [loadedFolders, setLoadedFolders] = useState<
      Record<string, RemoteFolder[]>
    >({}),
    [serverFolders, setServerFolders] = useState<RemoteFolder[]>([]),
    [accountDrag, setAccountDrag] = useState<{
      scope: "sidebar" | "settings";
      sourceId: string;
      x: number;
      y: number;
      width: number;
      height: number;
    } | null>(null),
    [accountDragOrder, setAccountDragOrder] = useState<string[] | null>(null),
    [page, setPage] = useState<string>(initialPage),
    [settingsSection, setSettingsSection] = useState<string>(
      initialSettingsSection,
    ),
    [sidebarOpen, setSidebarOpen] = useState(true),
    [selected, setSelected] = useState(initialMailId),
    [mailTabs, setMailTabs] = useState<MailReaderTab[]>([]),
    [readerExpanded, setReaderExpanded] = useState(false),
    [detail, setDetail] = useState<Detail | null>(null),
    [headerMail, setHeaderMail] = useState<Mail | null>(null),
    [detailError, setDetailError] = useState<{
      id: string;
      message: string;
    } | null>(null),
    [detailRetry, setDetailRetry] = useState(0),
    [checked, setChecked] = useState<string[]>([]),
    [search, setSearch] = useState(""),
    [filterOpen, setFilterOpen] = useState(false),
    [accountDialog, setAccountDialog] = useState(false),
    [editingAccount, setEditingAccount] = useState<Account | null>(null),
    [createRemoteFolderAccount, setCreateRemoteFolderAccount] =
      useState<Account | null>(null),
    [renameRemoteFolderTarget, setRenameRemoteFolderTarget] =
      useState<RemoteFolderTarget | null>(null),
    [deleteRemoteFolderTarget, setDeleteRemoteFolderTarget] =
      useState<RemoteFolderTarget | null>(null),
    [mappingAccount, setMappingAccount] = useState<Account | null>(null),
    [retentionAccount, setRetentionAccount] = useState<Account | null>(null),
    [retentionIntro, setRetentionIntro] = useState(false),
    [archiving, setArchiving] = useState(false),
    [contactSeed, setContactSeed] = useState<Address | null>(null),
    [draft, setDraft] = useState<Compose | null>(initialDraft),
    [workSeed, setWorkSeed] = useState<WorkItem>(),
    [drafts, setDrafts] = useState<Compose[]>([]),
    [clearingDrafts, setClearingDrafts] = useState(false),
    [syncing, setSyncing] = useState(false),
    [syncingAll, setSyncingAll] = useState(false),
    stopAllRequested = useRef(false),
    [recon, setRecon] = useState<{
      account: string;
      rows: FolderRecon[];
    } | null>(null),
    [reconLoading, setReconLoading] = useState(false),
    [syncEmail, setSyncEmail] = useState(""),
    [syncProgress, setSyncProgress] = useState<{
      active: boolean;
      folder: string;
      index: number;
      folders: number;
      round: number;
      server_total: number;
      local_total: number;
      all_server_total: number;
      all_local_total: number;
      totals_pending: boolean;
    }>({
      active: false,
      folder: "",
      index: 0,
      folders: 0,
      round: 0,
      server_total: 0,
      local_total: 0,
      all_server_total: 0,
      all_local_total: 0,
      totals_pending: false,
    }),
    [syncVisible, setSyncVisible] = useState(false),
    [loading, setLoading] = useState(true),
    [demo, setDemo] = useState(isDemo()),
    [moveIds, setMoveIds] = useState<string[]>([]),
    [moveFolder, setMoveFolder] = useState(""),
    [moveThreads, setMoveThreads] = useState(false),
    [renameFolder, setRenameFolder] = useState(""),
    [renameValue, setRenameValue] = useState(""),
    [renamingFolder, setRenamingFolder] = useState(false),
    [folderInputOpen, setFolderInputOpen] = useState(false),
    [folderValue, setFolderValue] = useState(""),
    [folderError, setFolderError] = useState(""),
    [creatingFolder, setCreatingFolder] = useState(false),
    [sidebarSections, setSidebarSections] = useState({
      accounts: true,
      saved: true,
      tags: true,
    }),
    [tagNameDialog, setTagNameDialog] = useState<{
      mode: "create" | "rename";
      current: string;
      value: string;
    } | null>(null),
    [savingTagName, setSavingTagName] = useState(false),
    [tagManager, setTagManager] = useState<{
      ids: string[];
      threads: boolean;
      initial: string[];
      selection: string[];
    } | null>(null),
    [savingMailTags, setSavingMailTags] = useState(false),
    [showWorkbench, setShowWorkbench] = useState(false),
    [workbenchPreferenceReady, setWorkbenchPreferenceReady] = useState(false),
    [savingWorkbenchPreference, setSavingWorkbenchPreference] = useState(false),
    [englishQuoteHeader, setEnglishQuoteHeader] = useState(false),
    [savingQuotePreference, setSavingQuotePreference] = useState(false),
    [composeDefaults, setComposeDefaults] = useState<ReadingComposeDefaults>(
      () => ({ ...SYSTEM_COMPOSE_DEFAULTS }),
    ),
    [savingComposeDefaults, setSavingComposeDefaults] = useState(false);
  const [mailTabsEnabled, setMailTabsEnabled] = useState(false);
  const [savingMailTabsPreference, setSavingMailTabsPreference] =
    useState(false);
  const [isNarrowSinglePane, setIsNarrowSinglePane] = useState(
    () =>
      typeof window !== "undefined" &&
      window.innerWidth > 0 &&
      window.innerWidth < twoPaneWidth,
  );
  useEffect(() => {
    if (typeof window === "undefined") return;
    const syncWidth = () => {
      setIsNarrowSinglePane(
        window.innerWidth > 0 && window.innerWidth < twoPaneWidth,
      );
    };
    syncWidth();
    window.addEventListener("resize", syncWidth);
    return () => window.removeEventListener("resize", syncWidth);
  }, []);
  const activeMailTab = mailTabsEnabled && !!selected;
  const aiPreference = useAiPreference(demo);
  const [folderOrder, setFolderOrder] = useState<Record<string, string[]>>({});
  const folderOrderSaveQueue = useRef<Promise<void>>(Promise.resolve());
  const showWorkbenchRef = useRef(showWorkbench);
  const taskPanelExpansion = useRef(new Map<string, boolean>());
  showWorkbenchRef.current = showWorkbench;
  const theme = useTheme();
  const dark = theme.dark;
  // 侧边栏文件夹顺序：拖完立刻生效，再按顺序串行落盘到 preferences，防止连续拖拽竞态覆盖。
  const saveFolderOrder = (accountId: string, names: string[]) => {
    setFolderOrder((current) => ({ ...current, [accountId]: names }));
    folderOrderSaveQueue.current = folderOrderSaveQueue.current
      .then(async () => {
        const preferences = await call<Preferences>("get_preferences");
        await call("save_preferences", {
          preferences: {
            ...preferences,
            folderOrder: {
              ...(preferences.folderOrder ?? {}),
              [accountId]: names,
            },
          },
        });
      })
      .catch((error) => {
        toast.error(String(error));
      });
  };
  useEffect(() => {
    let live = true;
    void call<Preferences>("get_preferences")
      .then((preferences) => {
        if (!live) return;
        setShowWorkbench(preferences.showWorkbench ?? true);
        setEnglishQuoteHeader(preferences.englishQuoteHeader ?? false);
        setMailTabsEnabled(preferences.mailTabsEnabled ?? false);
        setComposeDefaults({
          previewLines:
            typeof preferences.previewLines === "number"
              ? Math.max(0, Math.min(5, Math.round(preferences.previewLines)))
              : 4,
          fontFamily: preferences.composeFontFamily ?? "",
          fontSize:
            typeof preferences.composeFontSize === "number" &&
            preferences.composeFontSize >= 8 &&
            preferences.composeFontSize <= 72
              ? preferences.composeFontSize
              : 14,
          textColor: preferences.composeTextColor ?? "",
          lineHeight: preferences.composeLineHeight || "1.65",
        });
        setFolderOrder(preferences.folderOrder ?? {});
        setWorkbenchPreferenceReady(true);
      })
      .catch((error) => {
        if (!live) return;
        setShowWorkbench(true);
        setWorkbenchPreferenceReady(true);
        toast.error(String(error));
      });
    return () => {
      live = false;
    };
  }, []);
  useEffect(() => {
    let live = true;
    const revision = interfaceLanguageRevision();
    void call<InterfaceLanguage>("get_interface_language")
      .then((language) => {
        if (live && revision === interfaceLanguageRevision())
          setInterfaceLanguage(language);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [demo]);
  useEffect(() => {
    if (workbenchPreferenceReady && !showWorkbench && page === "workbench")
      setPage("mail");
  }, [page, showWorkbench, workbenchPreferenceReady]);
  const searchRef = useRef<HTMLInputElement>(null),
    request = useRef(0),
    draftRequest = useRef(0),
    clearingDraftsNow = useRef(false),
    queryRef = useRef(query),
    readerRef = useRef<HTMLDivElement>(null);
  const [translatedSubject, setTranslatedSubject] =
    useState<HTMLDivElement | null>(null);
  const [translationActions, setTranslationActions] =
    useState<HTMLDivElement | null>(null);
  const selectionRef = useRef(selected);
  const detailRef = useRef(detail);
  const markingFolders = useRef(new Set<string>());
  detailRef.current = detail;
  const readingNeighbors = useRef<{
    scope: string;
    previous: string[];
    next: string[];
    known: string[];
    date: string;
  } | null>(null);
  const dataRef = useRef(data);
  dataRef.current = data;
  const pagePending = useRef(false);
  const pageTicket = useRef(0);
  const [pageLoading, setPageLoading] = useState(false);
  const [neighborHints, setNeighborHints] = useState<{
    id: string;
    scope: string;
    previous: boolean | null;
    next: boolean | null;
  } | null>(null);
  const neighborRequests = useRef<{
    id: string;
    scope: string;
    revision: number;
    previous?: Promise<MailNeighbor>;
    next?: Promise<MailNeighbor>;
  } | null>(null);
  const navigationRequest = useRef(0);
  const navigationPending = useRef(false);
  const shortcutMutationPending = useRef(false);
  const selectionAnchorRef = useRef<string | null>(null);
  const selectionCursorRef = useRef<string | null>(null);
  const suppressedMailClickRef = useRef(false);
  const mailDragFloatingRef = useRef<HTMLDivElement>(null);
  const [mailDrag, setMailDrag] = useState<{
    mails: Mail[];
    ids: string[];
    x: number;
    y: number;
    copyMode: boolean;
    targetLabel: string;
    targetMode:
      | "move"
      | "copy"
      | "local-folder"
      | "archive"
      | "star"
      | "trash"
      | "tag"
      | null;
    targetValid: boolean;
  } | null>(null);
  const mailDragSessionRef = useRef<{
    cleanup: (() => void) | null;
  } | null>(null);
  useEffect(
    () => () => {
      mailDragSessionRef.current?.cleanup?.();
    },
    [],
  );
  const dataScope = useRef("");
  const [navigationLoading, setNavigationLoading] = useState(false);
  const [shortcutsDialogOpen, setShortcutsDialogOpen] = useState(false);
  selectionRef.current = selected;
  const localChanges = useRef(new Map<string, Partial<Mail>>());
  const refreshedReaderMetadata = useRef<Mail | null>(null);
  const renamingFolderPending = useRef(false);
  const creatingFolderPending = useRef(false);
  const folderCreateTrigger = useRef<HTMLButtonElement>(null);
  const folderNameInput = useRef<HTMLInputElement>(null);
  const skipFolderBlur = useRef(false);
  queryRef.current = query;
  const grouped = query.listMode !== "messages";
  const [notificationToken, setNotificationToken] = useState<{
    token: string;
    click: number;
  } | null>(null);
  const [notificationSelected, setNotificationSelected] = useState<{
    id: string;
    click: number;
  } | null>(null);
  const notificationGeneration = useRef(0);
  const notificationReading = useRef("");
  const notificationContext = useRef({ page, search, draft, demo });
  notificationContext.current = { page, search, draft, demo };
  useNotificationMail(native && !demo, (token) => {
    const click = ++notificationGeneration.current;
    setNotificationToken({ token, click });
  });
  useEffect(() => {
    if (!notificationToken || draft || demo) return;
    let live = true;
    const ticket = ++notificationGeneration.current;
    const scope = queryRef.current;
    const reading = selectionRef.current;
    const context = notificationContext.current;
    void call<Mail>("notification_mail", { token: notificationToken.token })
      .then((mail) => {
        if (
          !live ||
          ticket !== notificationGeneration.current ||
          scope !== queryRef.current ||
          reading !== selectionRef.current ||
          context.page !== notificationContext.current.page ||
          context.search !== notificationContext.current.search ||
          context.draft !== notificationContext.current.draft ||
          context.demo !== notificationContext.current.demo
        )
          return;
        setSearch("");
        setChecked([]);
        setPage("mail");
        setQuery({
          view: mail.trashed
            ? "trash"
            : mail.savedLocally !== false
              ? "local"
              : "remote",
          accountId: mail.accountId,
          folder: "",
          remoteFolder: mail.savedLocally === false ? mail.sourceFolder : "",
          search: "",
          unreadOnly: false,
          excludeSent: true,
          limit: 200,
          listMode: queryRef.current.listMode,
        });
        notificationReading.current = mail.id;
        setNotificationSelected({
          id: mail.id,
          click: notificationToken.click,
        });
        readingNeighbors.current = null;
        setHeaderMail(mail);
        setSelected(mail.id);
        setDetailRetry((value) => value + 1);
      })
      .catch((error) => {
        if (live && ticket === notificationGeneration.current)
          toast.error(
            t("app.openNotificationMessageFailed", {
              value0: String(error),
            }),
          );
      })
      .finally(() => {
        if (live && ticket === notificationGeneration.current)
          setNotificationToken(null);
      });
    return () => {
      live = false;
    };
  }, [notificationToken, draft, demo]);
  useEffect(() => {
    try {
      localStorage.setItem("mail-list-mode", query.listMode || "conversations");
    } catch {
      // The current session remains usable when storage is unavailable.
    }
  }, [query.listMode]);
  useEffect(() => {
    if (data.remoteFolders) setServerFolders(data.remoteFolders);
  }, [data.remoteFolders]);
  // Opening a folder should show text on the rows you are looking at right
  // away. The background sweep fills previews from the oldest UID upwards, so
  // on a big archive the top of the list stays blank for days; ask for the
  // newest N once per folder visit instead.
  // Bounded LRU caches for instant folder switches and 0ms re-opening of read mail.
  const pageCacheRef = useRef<Map<string, MailPage>>(new Map());
  const recoveredPreviewsRef = useRef<
    Map<string, { preview: string; force: boolean }>
  >(new Map());
  const [visibleRowCap, setVisibleRowCap] = useState(40);
  const activeScope = queryScope(query);
  useEffect(() => {
    if (dataRef.current.messages.length > 40) {
      setVisibleRowCap(40);
      const raf = window.requestAnimationFrame(() =>
        setVisibleRowCap(Number.MAX_SAFE_INTEGER),
      );
      return () => window.cancelAnimationFrame(raf);
    }
    setVisibleRowCap(Number.MAX_SAFE_INTEGER);
  }, [activeScope]);
  useEffect(() => {
    if (data.messages.length > visibleRowCap) {
      const raf = window.requestAnimationFrame(() =>
        setVisibleRowCap(Number.MAX_SAFE_INTEGER),
      );
      return () => window.cancelAnimationFrame(raf);
    }
  }, [data.messages.length, visibleRowCap]);
  const detailCacheRef = useRef<
    Map<string, { detail: Detail; approxBytes: number }>
  >(new Map());
  const detailCacheBytesRef = useRef(0);
  const putPageCache = (scope: string, snapshot: MailPage) => {
    const cache = pageCacheRef.current;
    cache.delete(scope);
    cache.set(scope, snapshot);
    while (cache.size > 16) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
    }
  };
  const putDetailCache = (value: Detail) => {
    if (!value.mail.hash) return;
    const key = `${value.mail.id}\0${value.mail.hash}`;
    const approxBytes = (value.html?.length || 0) + (value.mail.body?.length || 0);
    if (approxBytes > 6 * 1024 * 1024) return;
    const cache = detailCacheRef.current;
    const prev = cache.get(key);
    if (prev) {
      detailCacheBytesRef.current -= prev.approxBytes;
      cache.delete(key);
    }
    cache.set(key, { detail: value, approxBytes });
    detailCacheBytesRef.current += approxBytes;
    while (cache.size > 32 || detailCacheBytesRef.current > 12 * 1024 * 1024) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      const removed = cache.get(oldest);
      cache.delete(oldest);
      if (removed) detailCacheBytesRef.current -= removed.approxBytes;
    }
  };
  const previewCacheKey = (m: Pick<Mail, "id" | "conversationCount">) =>
    `${m.id}\0${m.conversationCount ?? 1}`;
  const patchMailPreviews = useCallback(
    (
      updates: Array<{
        id: string;
        conversationId?: string;
        preview: string;
        force?: boolean;
      }>,
    ) => {
      if (!updates.length) return;
      const byId = new Map<string, { preview: string; force: boolean }>();
      const byConversation = new Map<
        string,
        { preview: string; force: boolean }
      >();
      for (const item of updates) {
        const clean = chooseBestPreview(item.preview);
        if (!clean) continue;
        const force = Boolean(item.force);
        if (item.id) {
          const existing = byId.get(item.id);
          if (
            !existing ||
            (force && !existing.force) ||
            (force === existing.force &&
              shouldReplacePreview(existing.preview, clean))
          ) {
            byId.set(item.id, { preview: clean, force });
          }
        }
        if (item.conversationId && force) {
          byConversation.set(item.conversationId, { preview: clean, force });
        }
      }
      if (!byId.size && !byConversation.size) return;
      const recovered = recoveredPreviewsRef.current;
      const isConversations = queryRef.current.listMode !== "messages";
      const pickPatch = (m: Mail) =>
        byId.get(m.id) ??
        (isConversations && m.conversationId
          ? byConversation.get(m.conversationId)
          : undefined);
      const canApply = (
        current: string | undefined,
        patch: { preview: string; force: boolean },
      ) =>
        patch.force
          ? patch.preview !== (current ?? "").trim()
          : shouldReplacePreview(current, patch.preview);
      const applyList = (list: Mail[]) => {
        let changed = false;
        const messages = list.map((m) => {
          const patch = pickPatch(m);
          if (patch && canApply(m.preview, patch)) {
            changed = true;
            const key = previewCacheKey(m);
            recovered.delete(key);
            recovered.set(key, patch);
            return { ...m, preview: patch.preview };
          }
          return m;
        });
        while (recovered.size > 512) {
          const oldest = recovered.keys().next().value;
          if (oldest === undefined) break;
          recovered.delete(oldest);
        }
        return { changed, messages };
      };
      setData((prev) => {
        const { changed, messages } = applyList(prev.messages);
        return changed ? { ...prev, messages } : prev;
      });
      for (const [scope, cached] of pageCacheRef.current.entries()) {
        const { changed, messages } = applyList(cached.messages);
        if (changed) pageCacheRef.current.set(scope, { ...cached, messages });
      }
      setHeaderMail((current) => {
        if (!current) return current;
        const patch = pickPatch(current);
        return patch && canApply(current.preview, patch)
          ? { ...current, preview: patch.preview }
          : current;
      });
    },
    [],
  );
  const previewFilled = useRef<Set<string>>(new Set());
  const previewInFlight = useRef<Set<string>>(new Set());
  const previewRetryAfter = useRef<Map<string, number>>(new Map());
  const prevSyncActive = useRef(false);
  const [previewRetryTick, setPreviewRetryTick] = useState(0);
  // 当后台同步或全夹收取从活跃转为结束时，放开此前因忙跳过的目录重试窗口。
  useEffect(() => {
    const active = Boolean(syncProgress.active || syncingAll);
    if (prevSyncActive.current && !active && previewRetryAfter.current.size) {
      previewRetryAfter.current.clear();
      setPreviewRetryTick((n) => n + 1);
    }
    prevSyncActive.current = active;
  }, [syncProgress.active, syncingAll]);
  // 预览补救暂停：不再按定时器轮询。打开文件夹时的 backfill_folder_previews
  // 已改为带退避的受控补全（同步持锁/进程内并发时返回 busy_skipped 而不锁死
  // 重试机会），取不到正文的邮件按 5 分钟→3 天退避，不再 40 秒空转重取一次。
  useEffect(() => {
    if (!native || demo) return;
    if (query.view === "starred") return;
    const targets = query.accountId
      ? data.accounts.filter((account) => account.id === query.accountId)
      : data.accounts.filter((account) => account.enabled);
    if (!targets.length) return;
    // The default "全部邮件" / account-wide view has no single IMAP folder:
    // warm INBOX plus up to 2 visible folders whose top rows still lack clean previews.
    const desiredTargets: Array<{ account: Account; folder: string }> = [];
    const seenPairs = new Set<string>();
    const addTarget = (account: Account, folder: string) => {
      const key = `${account.id}:${folder}`;
      if (seenPairs.has(key)) return;
      seenPairs.add(key);
      desiredTargets.push({ account, folder });
    };
    const defaultFolder = query.remoteFolder || "INBOX";
    for (const account of targets) {
      addTarget(account, defaultFolder);
    }
    if (!query.remoteFolder) {
      const targetById = new Map(targets.map((a) => [a.id, a]));
      let extraFolders = 0;
      for (const m of data.messages.slice(0, 40)) {
        if (extraFolders >= 2) break;
        const folder = m.sourceFolder?.trim();
        if (!folder || folder === "INBOX" || folder === "Sent") continue;
        if (!needsPreviewBackfill(m.preview)) continue;
        const account = targetById.get(m.accountId);
        if (!account) continue;
        const key = `${account.id}:${folder}`;
        if (seenPairs.has(key)) continue;
        addTarget(account, folder);
        extraFolders += 1;
      }
    }
    const now = Date.now();
    const pending = desiredTargets.filter(({ account, folder }) => {
      const key = `${account.id}:${folder}`;
      if (previewFilled.current.has(key) || previewInFlight.current.has(key))
        return false;
      const retryAfter = previewRetryAfter.current.get(key) ?? 0;
      return now >= retryAfter;
    });
    if (!pending.length) return;
    for (const { account, folder } of pending)
      previewInFlight.current.add(`${account.id}:${folder}`);
    void Promise.all(
      pending.map(async ({ account, folder }) => {
        const key = `${account.id}:${folder}`;
        try {
          const raw = await call<PreviewBackfillResult | number>(
            "backfill_folder_previews",
            {
              id: account.id,
              folder,
              limit: 120,
            },
          );
          const result: PreviewBackfillResult =
            typeof raw === "number"
              ? { filled: raw, status: raw > 0 ? "filled" : "no_pending" }
              : (raw ?? { filled: 0, status: "no_pending" });
          if (result.status === "busy_skipped") {
            // 同步正忙时跳过：不加入 previewFilled，待冷却或同步结束后仍可补齐。
            previewRetryAfter.current.set(key, Date.now() + 15_000);
          } else if (result.status === "unanswered") {
            previewRetryAfter.current.set(key, Date.now() + 60_000);
          } else {
            previewRetryAfter.current.delete(key);
            previewFilled.current.add(key);
            if (previewFilled.current.size > 128) {
              const oldest = previewFilled.current.values().next().value;
              if (oldest !== undefined) previewFilled.current.delete(oldest);
            }
          }
          return result.filled;
        } catch {
          // 请求异常同样不永久锁死，保留短冷却避免抖动重试。
          previewRetryAfter.current.set(key, Date.now() + 15_000);
          return 0;
        } finally {
          previewInFlight.current.delete(key);
        }
      }),
    ).then((counts) => {
      if (counts.some((count) => count > 0)) void refresh();
    });
  }, [
    native,
    demo,
    query.accountId,
    query.remoteFolder,
    query.view,
    data.accounts,
    data.messages,
    previewRetryTick,
  ]);
  useEffect(() => {
    if (!selected || page !== "mail") setReaderExpanded(false);
  }, [selected, page]);
  useEffect(() => {
    if (!readerExpanded) return;
    const restore = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" &&
        !document.querySelector('[role="dialog"]')
      ) {
        event.preventDefault();
        setReaderExpanded(false);
      }
    };
    window.addEventListener("keydown", restore);
    return () => window.removeEventListener("keydown", restore);
  }, [readerExpanded]);
  async function openMailtoDraft(href: string) {
    let fields: ReturnType<typeof parseMailtoLink>;
    try {
      fields = parseMailtoLink(href);
    } catch {
      throw new Error(t("app.mailLinkMalformed"));
    }
    if (draft && hasDraftContent(draft)) {
      const accepted = await askConfirmation({
        title: t("app.openMailLink"),
        description: t("compose.currentMessageSavedDraft"),
        action: t("compose.saveDraftContinue"),
      });
      if (!accepted) return;
      await call("save_draft", { draft });
    }
    const accountId =
      (detail &&
        data.accounts.find(
          (account) => account.id === detail.mail.accountId && account.enabled,
        )?.id) ||
      data.accounts.find((account) => account.enabled)?.id ||
      "";
    setDraft({ ...newDraft(accountId), ...fields });
    setPage("mail");
  }
  async function openMailLink(href: string) {
    const url = mailLink(href);
    if (!url) throw new Error(t("app.enterValidHttpHttps"));
    if (url.protocol === "mailto:") {
      await openMailtoDraft(href);
    } else if (native) {
      await invoke("open_mail_link", { url: url.href });
    } else {
      window.open(url.href, "_blank", "noopener,noreferrer");
    }
  }
  const openMailLinkRef = useRef(openMailLink);
  openMailLinkRef.current = openMailLink;
  const openMailtoDraftRef = useRef(openMailtoDraft);
  openMailtoDraftRef.current = openMailtoDraft;
  // 搜索计时的起点：敲键那一刻。数字落到 anser.log 的 perf 行，
  // 界面不出现任何计时控件。
  const perfInputAt = useRef(0);
  const perfReported = useRef(0);
  useEffect(() => {
    // 列表数据到了之后再等一帧，等浏览器真正画完，才算「结果出现在屏幕上」。
    const seq = perfReported.current;
    void seq;
    if (!perfInputAt.current) return;
    const at = perfInputAt.current;
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (perfInputAt.current !== at) return;
        void call("record_frontend_timing", {
          label: "search.paint",
          ms: performance.now() - at,
        }).catch(() => {});
        // 这一次的计时到此为止，下一次敲键重新记起点。不重置的话
        // 后续查询会把「从第一次输入到现在的累计时长」当成单次耗时。
        perfInputAt.current = 0;
      }),
    );
  }, [data.messages]);
  const bootRefreshed = useRef(false);
  const refreshAction = useRef<() => Promise<void>>(async () => {});
  refreshAction.current = async () => {
    // 冷启动首屏：窗口显示到第一次 mail_page 之间到底等了多久，这里落盘。
    if (!bootRefreshed.current) {
      bootRefreshed.current = true;
      void call("record_frontend_timing", {
        label: "boot.first-refresh",
        ms: performance.now(),
      }).catch(() => {});
    }
    const seq = ++request.current;
    const currentQuery = queryRef.current;
    const targetScope = queryScope(currentQuery);
    const cachedPage =
      dataScope.current !== targetScope
        ? pageCacheRef.current.get(targetScope)
        : undefined;
    if (cachedPage) {
      dataScope.current = targetScope;
      dataRef.current = cachedPage;
      setData(cachedPage);
      setLoading(false);
    }
    const settledChanges = new Map(localChanges.current);
    try {
      const value = await mailPage({ ...currentQuery, limit: 200 });
      if (perfInputAt.current && currentQuery.search) {
        void call("record_frontend_timing", {
          label: `search.fetch q="${currentQuery.search}"`,
          ms: performance.now() - perfInputAt.current,
        }).catch(() => {});
      }
      if (seq === request.current && currentQuery === queryRef.current) {
        const same =
          dataScope.current === targetScope &&
          dataRef.current.revision === value.revision;
        const previous = dataRef.current;
        const mergedRaw =
          same && previous.messages.length > value.messages.length
            ? {
                ...value,
                messages: [
                  ...value.messages,
                  ...previous.messages.slice(value.messages.length),
                ],
                nextCursor: previous.nextCursor,
              }
            : value;
        const recovered = recoveredPreviewsRef.current;
        const merged =
          recovered.size > 0
            ? {
                ...mergedRaw,
                messages: mergedRaw.messages.map((m) => {
                  const kept = recovered.get(previewCacheKey(m));
                  if (!kept) return m;
                  const replace =
                    !m.preview ||
                    isDirtyPreview(m.preview) ||
                    (kept.force
                      ? kept.preview !== m.preview
                      : shouldReplacePreview(m.preview, kept.preview));
                  return replace ? { ...m, preview: kept.preview } : m;
                }),
              }
            : mergedRaw;
        for (const [id, change] of settledChanges) {
          // The open message may have left the filtered list. Reconcile it
          // with the metadata read below, even when it isn't in this page.
          if (
            id !== selectionRef.current &&
            localChanges.current.get(id) === change
          )
            localChanges.current.delete(id);
        }
        const sameScope = dataScope.current === targetScope;
        dataScope.current = targetScope;
        dataRef.current = merged;
        putPageCache(targetScope, merged);
        const unchanged =
          sameScope &&
          previous.revision === merged.revision &&
          previous.matched === merged.matched &&
          previous.totalPending === merged.totalPending &&
          previous.stats.total === merged.stats.total &&
          previous.stats.unread === merged.stats.unread &&
          previous.stats.saved === merged.stats.saved &&
          previous.logs.length === merged.logs.length &&
          previous.logs[0] === merged.logs[0] &&
          previous.messages.length === merged.messages.length &&
          previous.messages.every((pm, idx) => {
            const nm = merged.messages[idx];
            return (
              pm.id === nm.id &&
              pm.isRead === nm.isRead &&
              pm.starred === nm.starred &&
              pm.pinned === nm.pinned &&
              pm.preview === nm.preview &&
              pm.conversationCount === nm.conversationCount &&
              pm.savedLocally === nm.savedLocally
            );
          });
        if (!unchanged) setData(merged);
      }
      const reading = selectionRef.current;
      if (reading) {
        const settledChange = localChanges.current.get(reading);
        const metadata = await call<Mail>("mail_metadata", {
          id: reading,
        }).catch(() => null);
        if (
          metadata &&
          selectionRef.current === reading &&
          seq === request.current
        ) {
          if (localChanges.current.get(reading) === settledChange)
            localChanges.current.delete(reading);
          refreshedReaderMetadata.current = metadata;
          setHeaderMail(metadata);
          if (
            detailRef.current?.mail.id === reading &&
            detailRef.current.mail.hash !== metadata.hash
          ) {
            // The body and attachments must come from the same new original
            // as the metadata, especially after online mail is archived.
            setDetail(null);
            setDetailRetry((n) => n + 1);
          } else
            setDetail((current) =>
              current?.mail.id === reading
                ? {
                    ...current,
                    mail: {
                      ...metadata,
                      body: current.mail.body,
                      hasAttachments: current.mail.hasAttachments,
                    },
                  }
                : current,
            );
        }
      }
    } catch (e) {
      toast.error(String(e));
    } finally {
      if (seq === request.current && currentQuery === queryRef.current)
        setLoading(false);
    }
  };
  const [refresh] = useState(() =>
    coalesceRefresh(() => refreshAction.current()),
  );
  // 实时刷新走同一个队列：以前 refresh()（筛选项/活动变化）和
  // refreshLive()（mail-updated 事件）是两个独立队列，同步高峰时同一个
  // 搜索会同时发两次 mail_page，两条都在等锁，耗时翻倍。
  const [refreshLive] = useState(() => throttledRefresh(() => refresh()));
  useEffect(() => {
    void refresh();
  }, [query, refresh]);
  useEffect(() => {
    const changed = () => void refresh();
    window.addEventListener("anser-activity-changed", changed);
    return () => window.removeEventListener("anser-activity-changed", changed);
  }, [refresh]);
  useEffect(() => {
    // An unchanged search must retain the query identity. The startup debounce
    // otherwise looks like navigation and cancels a pending notification open.
    if (search === queryRef.current.search) return;
    const timer = setTimeout(
      () =>
        setQuery((q) => {
          if (q.search === search) return q;
          const prev = q.search.trim();
          const next = search.trim();
          if (!prev && next) {
            // Entering a new search defaults to whole-account search (clears active folder filter).
            return {
              ...q,
              view: "all",
              folder: "",
              remoteFolder: "",
              remoteFolderTree: false,
              remoteFolderDelimiter: "",
              tag: "",
              unreadOnly: false,
              excludeSent: true,
              search,
              limit: 200,
            };
          }
          return { ...q, search, limit: 200 };
        }),
      140,
    );
    return () => clearTimeout(timer);
  }, [search]);
  useEffect(() => {
    let live = true;
    const metadataAtStart = refreshedReaderMetadata.current;
    // A read message may leave an unread list while it remains open.
    // Keep its content during list refreshes, and clear only on selection changes.
    setDetail((current) => (current?.mail.id === selected ? current : null));
    setDetailError(null);
    if (selected) {
      const listedMail = dataRef.current.messages.find((m) => m.id === selected);
      if (listedMail?.hash && detailRetry === 0) {
        const hit = detailCacheRef.current.get(
          `${selected}\0${listedMail.hash}`,
        );
        if (hit) {
          setDetail(hit.detail);
          const cachedPreview = chooseBestPreview(
            hit.detail.mail.preview,
            hit.detail.mail.body,
          );
          if (cachedPreview)
            patchMailPreviews([
              { id: hit.detail.mail.id, preview: cachedPreview },
            ]);
        }
      }
      void call<Detail>("mail_detail", { id: selected })
        .then((d) => {
          if (live) {
            const freshMetadata = refreshedReaderMetadata.current;
            const metadata =
              freshMetadata !== metadataAtStart &&
              freshMetadata?.id === d.mail.id
                ? freshMetadata
                : d.mail;
            if (metadata.hash !== d.mail.hash) {
              setDetailRetry((n) => n + 1);
              return;
            }
            const resolvedPreview = chooseBestPreview(
              d.mail.preview,
              d.mail.body,
            );
            const nextDetail: Detail = {
              ...d,
              mail: {
                ...metadata,
                preview: resolvedPreview || metadata.preview,
                body: d.mail.body,
                hasAttachments: d.mail.hasAttachments,
              },
            };
            putDetailCache(nextDetail);
            setDetail(nextDetail);
            if (resolvedPreview) {
              patchMailPreviews([{ id: d.mail.id, preview: resolvedPreview }]);
            }
            if (notificationReading.current === d.mail.id) {
              notificationReading.current = "";
              if (!d.mail.isRead)
                void updateMail(d.mail.id, "read", "true")
                  .then(() => refresh())
                  .catch((error) => toast.error(String(error)));
            }
          }
        })
        .catch((e) => {
          if (live) {
            setDetailError({ id: selected, message: String(e) });
            toast.error(String(e));
          }
        });
    }
    return () => {
      live = false;
    };
  }, [selected, detailRetry]);
  useEffect(() => {
    if (!selected) {
      setHeaderMail(null);
      return;
    }
    let live = true;
    const metadataAtStart = refreshedReaderMetadata.current;
    setHeaderMail((current) => (current?.id === selected ? current : null));
    const listed = dataRef.current.messages.find((m) => m.id === selected);
    if (listed) {
      setHeaderMail(listed);
      return;
    }
    // Header metadata is local and cheap; only needed when the list does not
    // already contain the message (e.g., opened from a notification).
    void call<Mail>("mail_metadata", { id: selected })
      .then((mail) => {
        if (live && refreshedReaderMetadata.current === metadataAtStart)
          setHeaderMail(mail);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [selected]);
  useEffect(() => {
    if (!native) return;
    if (syncProgress.active) return;
    const list = data.messages;
    if (!list.length) return;
    const candidates: string[] = [];
    const pushIfOnline = (mail: Mail | undefined) => {
      if (
        !mail ||
        mail.savedLocally !== false ||
        mail.id === selected ||
        (mail.size || 0) > 2 * 1024 * 1024 ||
        candidates.includes(mail.id)
      ) {
        return;
      }
      candidates.push(mail.id);
    };
    const idx = selected ? list.findIndex((m) => m.id === selected) : -1;
    if (idx >= 0) {
      pushIfOnline(list[idx + 1]);
      pushIfOnline(list[idx + 2]);
      pushIfOnline(list[idx - 1]);
    } else {
      for (let i = 0; i < Math.min(list.length, 6) && candidates.length < 3; i++) {
        pushIfOnline(list[i]);
      }
    }
    let blankAdded = 0;
    for (
      let i = 0;
      i < Math.min(list.length, 12) && blankAdded < 3 && candidates.length < 6;
      i++
    ) {
      const m = list[i];
      if (
        !m ||
        m.id === selected ||
        !needsPreviewBackfill(m.preview) ||
        (m.size || 0) > 2 * 1024 * 1024 ||
        candidates.includes(m.id)
      ) {
        continue;
      }
      candidates.push(m.id);
      blankAdded += 1;
    }
    if (!candidates.length) return;
    const timer = window.setTimeout(() => {
      void call("prefetch_mail_details", { ids: candidates }).catch(() => {});
    }, 350);
    return () => window.clearTimeout(timer);
  }, [native, data.messages, selected, syncProgress.active]);
  useEffect(() => {
    if (detail?.mail.id === selected) setHeaderMail(detail.mail);
  }, [detail, selected]);
  useEffect(() => {
    setChecked((ids) =>
      ids.filter((id) => data.messages.some((m) => m.id === id)),
    );
  }, [data.messages]);
  useEffect(() => {
    const open = () => {
      setSettingsSection("composing");
      setPage("settings");
    };
    window.addEventListener(mailAiSettingsEvent, open);
    return () => window.removeEventListener(mailAiSettingsEvent, open);
  }, []);
  const syncProgressTickRef = useRef<() => void>(() => {});
  useEffect(() => {
    if (!native) return;
    let live = true;
    const tick = () => {
      void call<{
        active: boolean;
        folder: string;
        index: number;
        folders: number;
        round: number;
        server_total: number;
        local_total: number;
        all_server_total: number;
        all_local_total: number;
        totals_pending: boolean;
      }>("sync_progress")
        .then((next) => {
          if (!live) return;
          // 浅比较：补齐 folder/index 字段，值没变沿用旧对象跳过重渲。
          setSyncProgress((prev) =>
            prev.active === next.active &&
            prev.folder === next.folder &&
            prev.index === next.index &&
            prev.round === next.round &&
            prev.folders === next.folders &&
            prev.server_total === next.server_total &&
            prev.local_total === next.local_total &&
            prev.all_server_total === next.all_server_total &&
            prev.all_local_total === next.all_local_total &&
            prev.totals_pending === next.totals_pending
              ? prev
              : next,
          );
        })
        .catch(() => {});
    };
    syncProgressTickRef.current = tick;
    tick();
    const timer = setInterval(tick, syncProgress.active ? 1000 : 5000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [syncProgress.active]);
  // Keep the bar on screen between rounds: hiding it the instant `active`
  // drops made it flash at every folder boundary.
  useEffect(() => {
    if (syncProgress.active) {
      setSyncVisible(true);
      return;
    }
    const timer = setTimeout(() => setSyncVisible(false), 1600);
    return () => clearTimeout(timer);
  }, [syncProgress.active]);
  useEffect(() => {
    if (!native) return;
    let cleanup = () => {};
    let active = true;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      const a = await listen<{ accountEmail: string }>(
        "sync-progress",
        ({ payload }) => {
          setSyncEmail(payload.accountEmail);
          syncProgressTickRef.current();
        },
      );
      const b = await listen("mail-updated", () => {
        setSyncEmail("");
        void refreshLive();
      });
      const removePreviewListener = await listen<
        Array<{
          id: string;
          conversationId?: string;
          preview: string;
          force?: boolean;
        }>
      >("mail-previews-updated", ({ payload }) => {
        if (Array.isArray(payload) && payload.length) {
          patchMailPreviews(payload);
        }
      });
      const c = await listen<{
        status: string;
        subject: string;
        message: string;
      }>("send-result", ({ payload }) => {
        const message = t("common.value", {
          value0: payload.subject || t("outbox.noSubject"),
          value1: payload.message,
        });
        if (payload.status === "sent") toast.success(message);
        else if (payload.status === "uncertain")
          toast.warning(message, { duration: 10000 });
        else toast.error(message, { duration: 10000 });
      });
      const d = await listen<string>("mail-link-open", ({ payload }) => {
        void openMailLinkRef
          .current(payload)
          .catch((error) =>
            toast.error(t("app.openLinkFailed", { value0: String(error) })),
          );
      });
      const openPendingMailto = async () => {
        try {
          const links = await call<string[]>("take_mailto_links");
          if (!active) return;
          for (const link of links) {
            await openMailtoDraftRef.current(link).catch((error) =>
              toast.error(
                t("app.openMailLinkFailed", {
                  value0: String(error),
                }),
              ),
            );
          }
        } catch (error) {
          toast.error(
            t("app.openMailLinkFailed", {
              value0: String(error),
            }),
          );
        }
      };
      const mailtoListener = await listen(
        "mailto-open",
        () => void openPendingMailto(),
      );
      await openPendingMailto();
      const openPendingExternalMail = async () => {
        try {
          const requests = await call<Array<{ mailId: string; query: string }>>(
            "take_external_mail_links",
          );
          if (!active || !requests.length) return;
          const req = requests[requests.length - 1];
          const q = (req.query || "").trim();
          setChecked([]);
          setPage("mail");
          setSearch(q);
          if (req.mailId) {
            try {
              const mail = await call<Mail>("mail_metadata", {
                id: req.mailId,
              });
              if (!active) return;
              setQuery({
                view: mail.trashed ? "trash" : "all",
                accountId: mail.accountId,
                folder: "",
                remoteFolder: "",
                search: q,
                unreadOnly: false,
                excludeSent: false,
                limit: 200,
                listMode: queryRef.current.listMode,
              });
              notificationReading.current = mail.id;
              readingNeighbors.current = null;
              setHeaderMail(mail);
              setSelected(mail.id);
              setDetailRetry((value) => value + 1);
              return;
            } catch {
              // Fall back to search-only if mail metadata lookup fails.
            }
          }
          if (q) {
            setQuery({
              view: "all",
              accountId: "",
              folder: "",
              remoteFolder: "",
              search: q,
              unreadOnly: false,
              excludeSent: false,
              limit: 200,
              listMode: queryRef.current.listMode,
            });
          }
        } catch {
          // Ignore transient startup drain errors.
        }
      };
      const externalMailListener = await listen(
        "external-mail-open",
        () => void openPendingExternalMail(),
      );
      await openPendingExternalMail();
      const removeAiListener = await listen(mailAiSettingsEvent, () =>
        window.dispatchEvent(new Event(mailAiSettingsEvent)),
      );
      const removeReminderListener = await listen<WorkItem>(
        "anser-open-mail-reminder",
        ({ payload }) => {
          if (!showWorkbenchRef.current) {
            toast.info(t("workbench.reminder.enableToOpen"));
            return;
          }
          setWorkSeed(payload);
          setPage("workbench");
        },
      );
      if (!active) {
        a();
        b();
        removePreviewListener();
        c();
        d();
        mailtoListener();
        externalMailListener();
        removeAiListener();
        removeReminderListener();
      } else
        cleanup = () => {
          a();
          b();
          removePreviewListener();
          c();
          d();
          mailtoListener();
          removeAiListener();
          removeReminderListener();
        };
    });
    const timer = setInterval(() => {
      if (typeof document !== "undefined" && document.hidden) return;
      void refresh();
    }, 20000);
    return () => {
      active = false;
      cleanup();
      clearInterval(timer);
    };
  }, [refresh, refreshLive]);
  async function changeWorkbenchVisibility(visible: boolean) {
    if (
      savingWorkbenchPreference ||
      !workbenchPreferenceReady ||
      visible === showWorkbench
    )
      return;
    const previous = showWorkbench;
    setShowWorkbench(visible);
    setSavingWorkbenchPreference(true);
    try {
      const preferences = await call<Preferences>("get_preferences");
      await call("save_preferences", {
        preferences: { ...preferences, showWorkbench: visible },
      });
    } catch (error) {
      setShowWorkbench(previous);
      toast.error(String(error));
    } finally {
      setSavingWorkbenchPreference(false);
    }
  }
  async function changeEnglishQuoteHeader(enabled: boolean) {
    if (
      savingQuotePreference ||
      !workbenchPreferenceReady ||
      enabled === englishQuoteHeader
    )
      return;
    const previous = englishQuoteHeader;
    setEnglishQuoteHeader(enabled);
    setSavingQuotePreference(true);
    try {
      const preferences = await call<Preferences>("get_preferences");
      await call("save_preferences", {
        preferences: { ...preferences, englishQuoteHeader: enabled },
      });
    } catch (error) {
      setEnglishQuoteHeader(previous);
      toast.error(String(error));
    } finally {
      setSavingQuotePreference(false);
    }
  }
  const autoLoadedAccountsKey = data.accounts.map((a) => a.id).join("\0");
  useEffect(() => {
    for (const account of data.accounts) {
      if (!foldersFetchedInSession.current.has(account.id)) {
        void loadFolders(account.id);
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoLoadedAccountsKey]);
  async function changeComposeDefaults(next: ReadingComposeDefaults) {
    if (savingComposeDefaults || !workbenchPreferenceReady) return;
    const previous = composeDefaults;
    setComposeDefaults(next);
    setSavingComposeDefaults(true);
    try {
      const preferences = await call<Preferences>("get_preferences");
      await call("save_preferences", {
        preferences: {
          ...preferences,
          previewLines: next.previewLines,
          composeFontFamily: next.fontFamily ?? "",
          composeFontSize: next.fontSize ?? 14,
          composeTextColor: next.textColor ?? "",
          composeLineHeight: next.lineHeight ?? "1.65",
        },
      });
    } catch (error) {
      setComposeDefaults(previous);
      toast.error(String(error));
    } finally {
      setSavingComposeDefaults(false);
    }
  }
  const compose = useCallback(
    (mail?: Mail, forward = false, all = false, origin?: Detail) => {
      if (clearingDraftsNow.current) return;
      if (!data.accounts.some((a) => a.enabled)) {
        setAccountDialog(true);
        return;
      }
      const accountId =
        mail && data.accounts.some((a) => a.id === mail.accountId && a.enabled)
          ? mail.accountId
          : data.accounts.find((a) => a.enabled)!.id;
      const d = newDraft(accountId);
      if (mail) {
        const source =
          origin ||
          (detail?.mail.id === mail.id
            ? detail
            : { mail, html: "", attachments: [] });
        const recipients = replyRecipients(
          source,
          data.accounts.map((a) => a.email),
          all,
          data.accounts.find((a) => a.id === accountId)!.email,
        );
        if (!forward) Object.assign(d, replyHeaders(source.mail));
        d.to = forward ? "" : recipients.to;
        d.cc = forward ? "" : recipients.cc;
        d.subject = `${forward ? "Fwd" : "Re"}: ${mail.subject.replace(/^(Re|Fwd):\s*/i, "")}`;
        d.quote = {
          kind: forward ? "forward" : "reply",
          included: forward,
          sender: mail.sender,
          recipients: (source.to || []).map(formatAddress).join(", "),
          date: mail.date,
          subject: mail.subject,
          body: mail.body,
          html: source.html,
        };
        if (forward && native && !isDemo() && source.attachments.length) {
          d.forwardSource = {
            id: source.mail.id,
            hash: source.originalHash || "",
          };
        }
      }
      setDraft(d);
    },
    [data.accounts, detail],
  );
  const composeAddress = useCallback(
    (address: Address) => {
      if (clearingDraftsNow.current) return;
      const account = data.accounts.find((item) => item.enabled);
      if (!account) {
        setAccountDialog(true);
        return;
      }
      setDraft({ ...newDraft(account.id), to: formatAddress(address) });
    },
    [data.accounts],
  );
  const reeditSent = useCallback(
    (source: Detail) => {
      const account = data.accounts.find(
        (a) => a.id === source.mail.accountId && a.enabled,
      );
      if (!account) {
        toast.error(t("compose.originalSendingAccountDisabled"));
        return;
      }
      const draft = newDraft(account.id);
      draft.to = (source.to || []).map(formatAddress).join(", ");
      draft.cc = (source.cc || []).map(formatAddress).join(", ");
      draft.subject = source.mail.subject;
      draft.body = source.mail.body;
      draft.signature = {
        accountId: account.id,
        included: false,
        body: "",
        html: "",
      };
      if (source.html && !/<img\b/i.test(source.html)) {
        draft.format = "rich";
        draft.html = sanitizeComposeHtml(source.html);
      } else {
        draft.format = "plain";
      }
      if (native && !isDemo() && source.attachments.length) {
        if (!source.originalHash) {
          toast.error(t("reader.originalMessageSnapshotMissing"));
          return;
        }
        draft.forwardSource = { id: source.mail.id, hash: source.originalHash };
      }
      setDraft(draft);
    },
    [data.accounts],
  );
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      if (
        e.defaultPrevented ||
        e.isComposing ||
        e.repeat ||
        draft ||
        target?.closest(
          'input, textarea, select, [contenteditable]:not([contenteditable="false"]), [role="combobox"]',
        ) ||
        document.querySelector(
          '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]',
        )
      )
        return;
      if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        if (checked.length > 0) {
          e.preventDefault();
          setChecked([]);
        }
        return;
      }
      if (
        (e.metaKey || e.ctrlKey) &&
        !e.altKey &&
        !e.shiftKey &&
        (e.key.toLowerCase() === "a" || e.code === "KeyA")
      ) {
        if (
          page === "mail" &&
          data.messages.length > 0 &&
          !target?.closest(".reader")
        ) {
          e.preventDefault();
          setChecked(data.messages.map((m) => m.id));
        }
        return;
      }
      if (
        e.key === " " &&
        !e.metaKey &&
        !e.ctrlKey &&
        !e.altKey &&
        page === "mail" &&
        selected &&
        !target?.closest(
          'button:not(.mail-row-main), a, [role="checkbox"], [role="switch"]',
        )
      ) {
        const reader = readerRef.current;
        if (reader && reader.scrollHeight > reader.clientHeight + 4) {
          e.preventDefault();
          const step = Math.max(240, Math.round(reader.clientHeight * 0.85));
          reader.scrollBy({
            top: e.shiftKey ? -step : step,
            behavior: "smooth",
          });
          return;
        }
      }
      if (
        !e.metaKey &&
        !e.ctrlKey &&
        e.shiftKey &&
        !e.altKey &&
        ["ArrowUp", "ArrowDown"].includes(e.key)
      ) {
        if (page !== "mail" || !data.messages.length) return;
        const delta = e.key === "ArrowUp" ? -1 : 1;
        const currentAnchor =
          selectionAnchorRef.current || selected || data.messages[0].id;
        if (!selectionAnchorRef.current)
          selectionAnchorRef.current = currentAnchor;
        const currentCursor = selectionCursorRef.current || currentAnchor;
        const idx = data.messages.findIndex((m) => m.id === currentCursor);
        const nextIdx =
          idx < 0
            ? 0
            : Math.max(0, Math.min(data.messages.length - 1, idx + delta));
        const targetId = data.messages[nextIdx]?.id;
        if (targetId) {
          e.preventDefault();
          selectionCursorRef.current = targetId;
          setChecked(
            computeRangeSelection(data.messages, currentAnchor, targetId),
          );
          const escapedId =
            typeof CSS !== "undefined" && typeof CSS.escape === "function"
              ? CSS.escape(targetId)
              : targetId.replace(/["\\]/g, "\\$&");
          const rowEl = document.querySelector<HTMLElement>(
            `.mail-rows .mail-row[data-mail-id="${escapedId}"]`,
          );
          rowEl?.scrollIntoView?.({ block: "nearest" });
        }
        return;
      }
      if (
        !e.metaKey &&
        !e.ctrlKey &&
        !e.shiftKey &&
        ["ArrowUp", "ArrowDown"].includes(e.key)
      ) {
        if (
          !e.altKey &&
          target?.closest(
            'button[aria-haspopup], [role="tab"], [role="tablist"], [role="radiogroup"], [role="slider"]',
          )
        )
          return;
        if (page !== "mail") return;
        if (!selected) {
          if (data.messages.length > 0) {
            e.preventDefault();
            const first = data.messages[0];
            selectionAnchorRef.current = first.id;
            selectionCursorRef.current = first.id;
            void openMail(first);
          }
          return;
        }
        const direction = e.key === "ArrowUp" ? "previous" : "next";
        if (canNavigate(direction)) {
          e.preventDefault();
          if (checked.length > 0) setChecked([]);
          void navigateReading(direction);
        }
        return;
      }
      const action = mailShortcut(e);
      if (action) {
        if (action === "delete") {
          if (page !== "mail" || loading || shortcutMutationPending.current)
            return;
          if (checked.length > 0) {
            e.preventDefault();
            shortcutMutationPending.current = true;
            void mutate(
              checked,
              "trash",
              query.view === "trash" ? "false" : "true",
              grouped,
            ).finally(() => {
              shortcutMutationPending.current = false;
            });
            return;
          }
          if (
            !detail ||
            detail.mail.id !== selected ||
            navigationPending.current ||
            !canSeek()
          )
            return;
          e.preventDefault();
          const mail = detail.mail;
          shortcutMutationPending.current = true;
          void mutate(
            [mail.id],
            "trash",
            String(!mail.trashed),
            false,
            [mail],
          ).finally(() => {
            shortcutMutationPending.current = false;
          });
          return;
        }
        if (
          page !== "mail" ||
          loading ||
          checked.length ||
          !detail ||
          detail.mail.id !== selected ||
          navigationPending.current ||
          !canSeek()
        )
          return;
        e.preventDefault();
        const mail = detail.mail;
        if (action === "read" && isNonUnreadMail(mail)) return;
        if (
          action === "reply" ||
          action === "replyAll" ||
          action === "forward"
        ) {
          compose(mail, action === "forward", action === "replyAll", detail);
        } else if (action === "archive") {
          void queueArchives([mail.id], grouped);
        } else if (action === "move") {
          setMoveIds([mail.id]);
          setMoveThreads(false);
          setMoveFolder(mail.localFolder);
        } else if (action === "print") {
          void printMail(detail).catch((error) =>
            toast.error(
              t("common.printingFailed", { value0: String(error) }),
            ),
          );
        } else if (!shortcutMutationPending.current) {
          shortcutMutationPending.current = true;
          void mutate(
            [mail.id],
            action,
            String(action === "read" ? !mail.isRead : !mail.starred),
            false,
            [mail],
          ).finally(() => {
            shortcutMutationPending.current = false;
          });
        }
        return;
      }
      const globalAction = globalMailShortcut(e);
      if (!globalAction) return;
      if (globalAction === "compose") {
        e.preventDefault();
        compose();
      } else if (globalAction === "syncAll") {
        if (!data.accounts.length || syncingAll) return;
        e.preventDefault();
        void syncAll();
      } else if (globalAction === "toggleUnreadFilter") {
        e.preventDefault();
        if (page !== "mail") setPage("mail");
        setQuery((q) => ({ ...q, unreadOnly: !q.unreadOnly }));
      } else if (globalAction === "searchMailbox") {
        e.preventDefault();
        if (page !== "mail") setPage("mail");
        requestAnimationFrame(() => searchRef.current?.focus());
      } else if (globalAction === "toggleSidebar") {
        e.preventDefault();
        setSidebarOpen((v) => !v);
      } else if (globalAction === "settings") {
        e.preventDefault();
        setPage("settings");
      } else if (globalAction === "shortcutsHelp") {
        e.preventDefault();
        setShortcutsDialogOpen((v) => !v);
      } else if (globalAction === "mailbox1") {
        e.preventDefault();
        navigate("all");
      } else if (globalAction === "mailbox2") {
        e.preventDefault();
        navigate("starred");
      } else if (globalAction === "mailbox3") {
        e.preventDefault();
        navigate("sent");
      } else if (globalAction === "mailbox4") {
        e.preventDefault();
        void showDrafts();
      } else if (globalAction === "mailbox5") {
        e.preventDefault();
        navigate("local");
      } else if (globalAction === "mailbox6") {
        e.preventDefault();
        navigate("trash");
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [
    compose,
    page,
    draft,
    selected,
    data,
    detail,
    query,
    search,
    loading,
    checked,
  ]);
  function navigate(
    view: string,
    accountId = "",
    folder = "",
    remoteFolder = "",
    remoteFolderTree = false,
    remoteFolderDelimiter = "",
    tag = "",
    clearSearch = false,
  ) {
    ++notificationGeneration.current;
    setNotificationToken(null);
    setNotificationSelected(null);
    notificationReading.current = "";
    const activeSearch = clearSearch ? "" : search.trim();
    setPage("mail");
    if (!activeSearch) setSearch("");
    setSelected("");
    setChecked([]);
    setQuery({
      view,
      accountId,
      folder,
      remoteFolder,
      remoteFolderTree,
      remoteFolderDelimiter,
      tag,
      search: activeSearch,
      limit: 200,
      unreadOnly: false,
      excludeSent: !tag,
      listMode: query.listMode,
    });
  }
  function openActivityDay(day: string) {
    const accountId = data.accounts.some(
      (account) => account.id === activityScope.accountId,
    )
      ? activityScope.accountId
      : "";
    navigate(
      activityScope.direction === "sent" ? "sent" : "all",
      accountId,
      "",
      "",
      false,
      "",
      "",
      true,
    );
    setQuery((current) => ({
      ...current,
      ...activityDayBounds(day),
      excludeSent: activityScope.direction === "received",
      excludeDrafts: true,
    }));
  }
  async function mutate(
    ids: string[],
    action: string,
    value: string,
    whole = false,
    originals: Mail[] = [],
  ) {
    let currentMessages = [
      ...new Map(
        [...data.messages, ...(detail ? [detail.mail] : []), ...originals].map(
          (m) => [m.id, m],
        ),
      ).values(),
    ];
    if (whole) {
      try {
        const threads = await Promise.all(
          ids.map((id) => call<Mail[]>("mail_conversation", { id })),
        );
        currentMessages = [
          ...new Map(threads.flat().map((m) => [m.id, m])).values(),
        ];
        ids = currentMessages.map((m) => m.id);
      } catch (e) {
        toast.error(String(e));
        return;
      }
    }
    const before = currentMessages
      .filter((m) => ids.includes(m.id))
      .map((m) => ({
        id: m.id,
        value:
          action === "read"
            ? String(m.isRead)
            : action === "star"
              ? String(m.starred)
              : action === "pin"
                ? String(Boolean(m.pinned))
                : action === "trash"
                  ? String(m.trashed)
                  : m.localFolder,
      }));
    try {
      if (action === "pin" && value === "false" && !whole && grouped) {
        const threadIds = await Promise.all(
          ids.map((id) =>
            call<Mail[]>("mail_conversation", { id }).catch(() => []),
          ),
        );
        const allIds = [
          ...new Set([
            ...ids,
            ...threadIds.flat().filter((m) => m.pinned).map((m) => m.id),
          ]),
        ];
        if (allIds.length > 1) await updateMailsBatch(allIds, action, value);
        else if (allIds.length === 1) await updateMail(allIds[0], action, value);
      } else if (ids.length > 1) {
        await updateMailsBatch(ids, action, value);
      } else if (ids.length === 1) {
        await updateMail(ids[0], action, value);
      }
      pageCacheRef.current.clear();
      detailCacheRef.current.clear();
      detailCacheBytesRef.current = 0;
      await refresh();
      setChecked([]);
      toast.success(t("app.messageUpdated"), {
        action: {
          label: t("common.undo"),
          onClick: () => {
            void (async () => {
              try {
                for (const old of before)
                  await updateMail(old.id, action, old.value);
                pageCacheRef.current.clear();
                detailCacheRef.current.clear();
                detailCacheBytesRef.current = 0;
                await refresh();
              } catch (e) {
                toast.error(String(e));
              }
            })();
          },
        },
      });
    } catch (e) {
      toast.error(String(e));
      void refresh();
    }
  }
  async function updateMailsBatch(
    ids: string[],
    action: string,
    value: string,
  ) {
    if (!ids.length) return;
    if (ids.length === 1) {
      await updateMail(ids[0], action, value);
      return;
    }
    const pendingChanges = localChanges.current;
    await call("update_mails_batch", { ids, action, value });
    if (pendingChanges !== localChanges.current) return;
    const change: Partial<Mail> =
      action === "read"
        ? { isRead: value === "true" }
        : action === "star"
          ? { starred: value === "true" }
          : action === "trash"
            ? { trashed: value === "true" }
            : { localFolder: value };
    const idSet = new Set(ids);
    for (const id of ids) {
      localChanges.current.set(id, {
        ...localChanges.current.get(id),
        ...change,
      });
    }
    setHeaderMail((current) =>
      current && idSet.has(current.id) ? { ...current, ...change } : current,
    );
    setDetail((current) =>
      current && idSet.has(current.mail.id)
        ? { ...current, mail: { ...current.mail, ...change } }
        : current,
    );
  }
  async function updateMail(id: string, action: string, value: string) {
    const pendingChanges = localChanges.current;
    await call("update_mail", { id, action, value });
    if (pendingChanges !== localChanges.current) return;
    const change: Partial<Mail> =
      action === "read"
        ? { isRead: value === "true" }
        : action === "star"
          ? { starred: value === "true" }
          : action === "trash"
            ? { trashed: value === "true" }
            : { localFolder: value };
    localChanges.current.set(id, {
      ...localChanges.current.get(id),
      ...change,
    });
    setHeaderMail((current) =>
      current?.id === id ? { ...current, ...change } : current,
    );
    setDetail((current) =>
      current?.mail.id === id
        ? { ...current, mail: { ...current.mail, ...change } }
        : current,
    );
  }
  function readingScope() {
    return queryScope(query);
  }
  useEffect(() => {
    navigationRequest.current++;
    navigationPending.current = false;
    setNavigationLoading(false);
    return () => {
      navigationRequest.current++;
      navigationPending.current = false;
    };
  }, [query, selected, page, demo, search]);
  function neighboringMail(
    direction: "previous" | "next",
    messages = data.messages,
  ) {
    if (dataScope.current !== readingScope()) return undefined;
    const conversationId =
      detail?.mail.id === selected ? detail.mail.conversationId : undefined;
    const index = messages.findIndex(
      (m) =>
        m.id === selected ||
        (grouped && !!m.conversationId && m.conversationId === conversationId),
    );
    if (index >= 0)
      return messages[index + (direction === "previous" ? -1 : 1)];
    const anchor = readingNeighbors.current;
    if (anchor?.scope !== readingScope()) return undefined;
    const byId = new Map(messages.map((m) => [m.id, m]));
    const id = anchor[direction].find((id) => byId.has(id));
    if (id) return byId.get(id);
    // An opened unread mail can leave the list before the next page arrives.
    // Only newly loaded older results may extend its recorded next boundary.
    const known = new Set(anchor.known);
    return direction === "next"
      ? messages.find(
          (mail) =>
            !known.has(mail.id) &&
            new Date(mail.date).getTime() <= new Date(anchor.date).getTime(),
        )
      : undefined;
  }
  function canSeek() {
    if (
      !selected ||
      dataScope.current !== readingScope() ||
      search !== query.search
    )
      return false;
    const conversationId =
      detail?.mail.id === selected ? detail.mail.conversationId : undefined;
    return (
      readingNeighbors.current?.scope === readingScope() ||
      data.messages.some(
        (mail) =>
          mail.id === selected ||
          (grouped &&
            !!conversationId &&
            mail.conversationId === conversationId),
      )
    );
  }
  function canNavigate(direction: "previous" | "next") {
    if (neighboringMail(direction)) return true;
    return (
      canSeek() &&
      !(
        neighborHints?.id === selected &&
        neighborHints.scope === readingScope() &&
        neighborHints[direction] === false
      )
    );
  }
  useEffect(() => {
    pageTicket.current++;
    pagePending.current = false;
    setPageLoading(false);
  }, [query, demo, page, search]);
  useEffect(() => {
    let live = true;
    neighborRequests.current = null;
    if (!canSeek()) {
      setNeighborHints(null);
      return;
    }
    const currentQuery = queryRef.current,
      id = selected!,
      scope = readingScope();
    const cache: {
      id: string;
      scope: string;
      revision: number;
      previous?: Promise<MailNeighbor>;
      next?: Promise<MailNeighbor>;
    } = { id, scope, revision: data.revision };
    neighborRequests.current = cache;
    setNeighborHints({
      id,
      scope,
      previous: neighboringMail("previous") ? true : null,
      next: neighboringMail("next") ? true : null,
    });
    for (const direction of ["previous", "next"] as const) {
      if (neighboringMail(direction)) continue;
      const promise = mailNeighbor(currentQuery, id, direction);
      cache[direction] = promise;
      void promise
        .then((result) => {
          if (
            live &&
            currentQuery === queryRef.current &&
            selectionRef.current === id &&
            result.revision >= dataRef.current.revision
          ) {
            setNeighborHints((current) =>
              current?.id === id && current.scope === scope
                ? { ...current, [direction]: !!result.mail }
                : current,
            );
          }
        })
        .catch(() => {
          if (neighborRequests.current === cache) cache[direction] = undefined;
        });
    }
    return () => {
      live = false;
    };
  }, [query, selected, data.revision, demo, page, search]);
  async function loadNextPage() {
    const base = dataRef.current,
      currentQuery = queryRef.current;
    if (
      pagePending.current ||
      !base.nextCursor ||
      dataScope.current !== queryScope(currentQuery)
    )
      return;
    const cursor = base.nextCursor,
      ticket = ++pageTicket.current,
      seq = ++request.current;
    pagePending.current = true;
    setPageLoading(true);
    try {
      const value = await mailPage({ ...currentQuery, limit: 200 }, cursor);
      if (
        ticket !== pageTicket.current ||
        seq !== request.current ||
        currentQuery !== queryRef.current ||
        cursor !== dataRef.current.nextCursor
      )
        return;
      const reset = value.reset || value.revision !== dataRef.current.revision;
      const merged = reset
        ? value
        : {
            ...value,
            messages: [
              ...dataRef.current.messages,
              ...value.messages.filter(
                (mail) =>
                  !dataRef.current.messages.some(
                    (existing) => existing.id === mail.id,
                  ),
              ),
            ],
          };
      dataRef.current = merged;
      dataScope.current = queryScope(currentQuery);
      setData(merged);
      if (reset) toast.info(t("app.messageListChangedLatest"));
    } catch (e) {
      if (ticket === pageTicket.current && currentQuery === queryRef.current)
        toast.error(t("app.loadMoreMessagesFailed", { value0: String(e) }));
    } finally {
      if (ticket === pageTicket.current) {
        pagePending.current = false;
        setPageLoading(false);
      }
    }
  }
  async function navigateReading(direction: "previous" | "next") {
    if (navigationPending.current) return;
    const neighbor = neighboringMail(direction);
    if (neighbor) {
      await openMail(neighbor);
      return;
    }
    if (!canSeek()) return;
    const currentQuery = queryRef.current,
      reading = selectionRef.current!,
      ticket = ++navigationRequest.current;
    navigationPending.current = true;
    setNavigationLoading(true);
    try {
      const cache = neighborRequests.current;
      const pending =
        cache?.id === reading &&
        cache.scope === readingScope() &&
        cache.revision === dataRef.current.revision
          ? cache[direction]
          : undefined;
      let value = await (pending ||
        mailNeighbor(currentQuery, reading, direction));
      if (
        ticket !== navigationRequest.current ||
        currentQuery !== queryRef.current ||
        reading !== selectionRef.current
      )
        return;
      if (value.revision < dataRef.current.revision)
        value = await mailNeighbor(currentQuery, reading, direction);
      if (
        ticket !== navigationRequest.current ||
        currentQuery !== queryRef.current ||
        reading !== selectionRef.current ||
        value.revision < dataRef.current.revision
      )
        return;
      if (value.mail)
        await openMail(
          value.mail,
          dataRef.current.messages.some((mail) => mail.id === value.mail!.id)
            ? dataRef.current.messages
            : [value.mail],
        );
      else
        setNeighborHints((current) =>
          current?.id === reading
            ? { ...current, [direction]: false }
            : current,
        );
    } catch (e) {
      if (
        ticket === navigationRequest.current &&
        currentQuery === queryRef.current
      ) {
        if (neighborRequests.current?.id === reading)
          neighborRequests.current[direction] = undefined;
        toast.error(
          t("app.loadNeighboringMessagesFailed", {
            value0: String(e),
          }),
        );
      }
    } finally {
      if (ticket === navigationRequest.current) {
        navigationPending.current = false;
        setNavigationLoading(false);
      }
    }
  }
  async function openWorkMail(id: string) {
    const generation = ++notificationGeneration.current;
    try {
      const mail = await call<Mail>("mail_metadata", { id });
      if (
        generation !== notificationGeneration.current ||
        (notificationContext.current.page !== "workbench" &&
          notificationContext.current.page !== "rules")
      )
        return;
      setPage("mail");
      notificationReading.current = "";
      setNotificationToken(null);
      setNotificationSelected(null);
      setSelected(mail.id);
      setHeaderMail(mail);
    } catch {
      if (generation === notificationGeneration.current)
        toast.error(t("app.linkedEmailNoLonger"));
    }
  }

  function selectReaderTab(id: string) {
    if (selected === id) return;
    ++notificationGeneration.current;
    setNotificationToken(null);
    readingNeighbors.current = null;
    setSelected(id);
  }
  function closeReaderTabs(remaining: MailReaderTab[], fallbackId: string) {
    if (!remaining.some((tab) => tab.id === selected)) {
      selectReaderTab(fallbackId);
    }
    setMailTabs(remaining);
  }
  async function changeMailTabsEnabled(enabled: boolean) {
    if (savingMailTabsPreference || enabled === mailTabsEnabled) return;
    setSavingMailTabsPreference(true);
    try {
      await call("set_mail_tabs_enabled", { enabled });
      setMailTabsEnabled(enabled);
      if (!enabled) setMailTabs([]);
    } catch (error) {
      toast.error(String(error));
    } finally {
      setSavingMailTabsPreference(false);
    }
  }
  async function openMail(m: Mail, messages = data.messages) {
    if (mailTabsEnabled) {
      const existing = mailTabs.find(
        (tab) =>
          tab.id === m.id ||
          (grouped &&
            !!m.conversationId &&
            tab.conversationId === m.conversationId),
      );
      if (existing) {
        selectReaderTab(existing.id);
        return;
      }
    }
    ++notificationGeneration.current;
    setNotificationToken(null);
    setNotificationSelected(null);
    notificationReading.current = "";
    const index = messages.findIndex(
      (item) =>
        item.id === m.id ||
        (grouped &&
          !!m.conversationId &&
          item.conversationId === m.conversationId),
    );
    if (index >= 0)
      readingNeighbors.current = {
        scope: readingScope(),
        previous: messages
          .slice(0, index)
          .reverse()
          .map((item) => item.id),
        next: messages.slice(index + 1).map((item) => item.id),
        known: messages.map((item) => item.id),
        date: m.date,
      };
    setHeaderMail(m);
    setSelected(m.id);
    selectionAnchorRef.current = m.id;
    selectionCursorRef.current = m.id;
    requestAnimationFrame(() => {
      const escapedId =
        typeof CSS !== "undefined" && typeof CSS.escape === "function"
          ? CSS.escape(m.id)
          : m.id.replace(/["\\]/g, "\\$&");
      const rowEl = document.querySelector<HTMLElement>(
        `.mail-rows .mail-row[data-mail-id="${escapedId}"]`,
      );
      rowEl?.scrollIntoView?.({ block: "nearest" });
    });
    try {
      const mode = query.listMode;
      // 已读单封邮件直接跳过冗余的 mail_conversation 与整表 refresh；
      // 多封会话只把未读项并行标为已读，且真有状态变更时才刷新列表，避免
      // 点击已读邮件白跑一次全表查询并把 revision 抬高打断 ConversationReader 定位。
      const needsConversationCheck =
        grouped && (!m.isRead || (m.conversationCount ?? 1) > 1);
      const conversation = needsConversationCheck
        ? await call<Mail[]>("mail_conversation", { id: m.id })
        : [m];
      if (queryRef.current.listMode !== mode) return;
      const unread = conversation.filter((mail) => !mail.isRead);
      if (unread.length > 0) {
        await Promise.all(
          unread.map((mail) => updateMail(mail.id, "read", "true")),
        );
        void refresh();
      }
    } catch (e) {
      toast.error(String(e));
    }
  }

  async function sync() {
    if (syncing) return;
    if (demo) {
      toast.info(t("mail.folder.demoModeNotConnect"));
      return;
    }
    setSyncing(true);
    try {
      let n: number;
      if (query.remoteFolderTree && query.accountId && query.remoteFolder) {
        const prefix = query.remoteFolder + query.remoteFolderDelimiter;
        const children = (
          loadedFolders[query.accountId] || serverFolders
        ).filter(
          (folder) =>
            folder.accountId === query.accountId &&
            folder.selectable &&
            !folder.syncError &&
            (folder.name === query.remoteFolder ||
              (!!query.remoteFolderDelimiter &&
                folder.name.startsWith(prefix))),
        );
        n = 0;
        for (const folder of children)
          n += await call<number>("sync_remote_folder", {
            id: query.accountId,
            folder: folder.name,
          });
      } else if (query.remoteFolder && query.accountId) {
        n = await call<number>("sync_remote_folder", {
          id: query.accountId,
          folder: query.remoteFolder,
        });
      } else {
        n = await call<number>("sync_mail");
      }
      toast.success(t("mail.sync.mailCheckedNewMessages", { value0: n }));
    } catch (e) {
      toast.error(String(e), { duration: 8000 });
    } finally {
      setSyncing(false);
      setSyncEmail("");
      void refresh();
    }
  }
  async function syncAccount(account: Account) {
    if (syncing || demo || publicPreview) return;
    setSyncing(true);
    try {
      const count = await call<number>("sync_remote_folder", {
        id: account.id,
        folder: "INBOX",
      });
      toast.success(t("mail.sync.mailCheckedNewMessages", { value0: count }));
      await refresh();
    } catch (error) {
      toast.error(String(error), { duration: 8000 });
    } finally {
      setSyncing(false);
    }
  }
  // 逐文件夹对账：服务器 EXISTS 对比本机存量，只读不改。
  async function openRecon(account: Account) {
    if (reconLoading) return;
    setReconLoading(true);
    setRecon({ account: account.name, rows: [] });
    try {
      const rows = await call<FolderRecon[]>("folder_reconciliation", {
        id: account.id,
        limit: 40,
      });
      setRecon({ account: account.name, rows });
    } catch (error) {
      toast.error(String(error), { duration: 8000 });
      setRecon(null);
    } finally {
      setReconLoading(false);
    }
  }

  // 顶栏「全部文件夹同步」：由后端 sync_all_folders 统一负责全夹扫描、
  // 多轮收敛、互斥与取消，不再由前端循环调用只查 INBOX 的 sync_mail。
  async function syncAll() {
    if (syncingAll || demo || publicPreview) return;
    stopAllRequested.current = false;
    setSyncingAll(true);
    try {
      const outcome = await call<SyncAllOutcome>("sync_all_folders");
      await refresh();
      if (stopAllRequested.current || outcome.status === "cancelled") {
        toast.info(
          t("mail.sync.allCancelled", {
            value0: outcome.added.toLocaleString(),
          }),
        );
      } else if (outcome.status === "incomplete") {
        const detail =
          outcome.errors.join("；") || t("mail.sync.mailNotComplete");
        toast.error(
          t("mail.sync.allIncomplete", {
            value0: outcome.added.toLocaleString(),
            value1: detail,
          }),
          { duration: 8000 },
        );
      } else if (outcome.totalsPending) {
        toast.info(
          t("mail.sync.allDonePending", {
            value0: outcome.added.toLocaleString(),
          }),
        );
      } else {
        toast.success(
          t("mail.sync.allDone", {
            value0: outcome.added.toLocaleString(),
          }),
        );
      }
    } catch (error) {
      toast.error(String(error), { duration: 8000 });
    } finally {
      setSyncingAll(false);
      stopAllRequested.current = false;
    }
  }
  function stopSyncAll() {
    stopAllRequested.current = true;
    void call("cancel_sync").catch(() => {});
  }
  async function toggleAccount(account: Account) {
    try {
      await call("account_action", { id: account.id, remove: false });
      await refresh();
    } catch (error) {
      toast.error(String(error));
    }
  }
  function updateRemoteFolders(accountId: string, folders: RemoteFolder[]) {
    foldersFetchedInSession.current.add(accountId);
    setLoadedFolders((all) => ({ ...all, [accountId]: folders }));
    setServerFolders((all) => [
      ...all.filter((folder) => folder.accountId !== accountId),
      ...folders,
    ]);
  }
  function chooseRemoteFolderAction(
    folder: RemoteFolder,
    action: "rename" | "delete",
  ) {
    const account = data.accounts.find((item) => item.id === folder.accountId);
    if (!account) return;
    const target = { account, folder };
    if (action === "rename") setRenameRemoteFolderTarget(target);
    else setDeleteRemoteFolderTarget(target);
  }
  function remoteFolderWasActive(folder: RemoteFolder) {
    if (query.accountId !== folder.accountId) return false;
    const selectedPath = query.remoteFolder || "";
    return (
      selectedPath === folder.name ||
      (!!folder.delimiter &&
        selectedPath.startsWith(`${folder.name}${folder.delimiter}`))
    );
  }
  function finishRemoteFolderChange(
    accountId: string,
    folders: RemoteFolder[],
    previousFolder: RemoteFolder,
  ) {
    const active = remoteFolderWasActive(previousFolder);
    updateRemoteFolders(accountId, folders);
    if (active) navigate("all", accountId);
    void refresh();
  }
  function demoMode() {
    localChanges.current = new Map();
    refreshedReaderMetadata.current = null;
    if (demo) {
      leaveDemo();
      setDemo(false);
    } else {
      enterDemo();
      setDemo(true);
    }
    setSelected("");
    setPage("mail");
    setQuery({
      view: "all",
      accountId: "",
      folder: "",
      search: "",
      limit: 200,
      unreadOnly: false,
      excludeSent: true,
      listMode: query.listMode,
    });
    setSearch("");
    void refresh();
  }
  async function reloadDrafts() {
    const ticket = ++draftRequest.current;
    try {
      const list = await call<Compose[]>("list_drafts");
      if (ticket === draftRequest.current) setDrafts(list);
    } catch (e) {
      if (ticket === draftRequest.current) toast.error(String(e));
    }
  }
  async function createLocalFolder(returnFocus = false) {
    const name = folderValue.trim();
    const duplicate = data.folders.some(
      (folder) => folder.toLowerCase() === name.toLowerCase(),
    );
    const showTrigger = () => {
      if (returnFocus) folderCreateTrigger.current?.focus();
    };
    if (!name) {
      skipFolderBlur.current = true;
      setFolderInputOpen(false);
      setFolderValue("");
      setFolderError("");
      showTrigger();
      return;
    }
    if (name.length > 120 || name === "全部存档" || duplicate) {
      setFolderError(
        duplicate
          ? t("archive.localFolderNameAlready")
          : t("file.error.enterLocalFolderName"),
      );
      if (returnFocus) folderNameInput.current?.focus();
      return;
    }
    if (creatingFolderPending.current) return;
    creatingFolderPending.current = true;
    setCreatingFolder(true);
    try {
      await call("create_local_folder", { name });
      skipFolderBlur.current = true;
      setFolderInputOpen(false);
      setFolderValue("");
      setFolderError("");
      setSidebarSections((current) => ({ ...current, saved: true }));
      showTrigger();
      await refresh();
      toast.success(t("archive.localFolderCreated", { value0: name }));
    } catch (error) {
      setFolderError(String(error));
    } finally {
      creatingFolderPending.current = false;
      setCreatingFolder(false);
    }
  }
  async function renameLocalFolder() {
    const current = renameFolder;
    const replacement = renameValue.trim();
    if (
      !current ||
      !replacement ||
      replacement.length > 120 ||
      replacement === current ||
      data.folders.some(
        (folder) =>
          folder.toLowerCase() === replacement.toLowerCase() &&
          folder.toLowerCase() !== current.toLowerCase(),
      ) ||
      renamingFolderPending.current
    )
      return;
    renamingFolderPending.current = true;
    setRenamingFolder(true);
    try {
      await call("rename_local_folder", { current, replacement });
      setRenameFolder("");
      if (query.folder === current)
        setQuery((value) => ({ ...value, folder: replacement }));
      await refresh();
      toast.success(t("archive.localFolderRenamed"));
    } catch (error) {
      toast.error(String(error));
    } finally {
      renamingFolderPending.current = false;
      setRenamingFolder(false);
    }
  }
  async function deleteLocalFolder(folderName: string) {
    if (
      !(await askConfirmation({
        title: t("archive.deleteLocalFolder"),
        description: t("mail.folder.permanentlyDeleteEveryMessage", {
          value0: folderName,
        }),
        action: t("mail.folder.deleteFolder"),
        destructive: true,
      }))
    )
      return;
    try {
      const deleted = await call<number>("delete_local_folder", {
        folder: folderName,
      });
      if (query.folder === folderName) navigate("local");
      await refresh();
      toast.success(
        t("mail.folder.deletedFolderMessages", {
          value0: deleted,
        }),
      );
    } catch (error) {
      toast.error(String(error));
    }
  }
  function mailHasTag(mail: Mail, tag: string) {
    return (mail.tags || []).some(
      (value) => value.toLowerCase() === tag.toLowerCase(),
    );
  }
  function openTagManager(ids: string[], threads: boolean, mails: Mail[]) {
    const initial = (data.tags || []).filter(
      (tag) => mails.length > 0 && mails.every((mail) => mailHasTag(mail, tag)),
    );
    setTagManager({
      ids,
      threads,
      initial,
      selection: initial,
    });
  }
  function selectTagForMail(tag: string, selected: boolean) {
    setTagManager((current) =>
      current
        ? {
            ...current,
            selection: selected
              ? [...new Set([...current.selection, tag])]
              : current.selection.filter((value) => value !== tag),
          }
        : current,
    );
  }
  async function saveTagName() {
    if (!tagNameDialog || savingTagName) return;
    const value = tagNameDialog.value.trim();
    if (!value || value.length > 48) return;
    setSavingTagName(true);
    try {
      if (tagNameDialog.mode === "create") {
        await call("create_mail_tag", { name: value });
        toast.success(t("app.tagCreated"));
      } else {
        await call("rename_mail_tag", {
          current: tagNameDialog.current,
          replacement: value,
        });
        if (query.tag === tagNameDialog.current)
          setQuery((current) => ({ ...current, tag: value, limit: 200 }));
        toast.success(t("app.tagRenamed"));
      }
      setTagNameDialog(null);
      await refresh();
    } catch (error) {
      toast.error(String(error));
    } finally {
      setSavingTagName(false);
    }
  }
  async function deleteTag(name: string) {
    if (
      !(await askConfirmation({
        title: t("app.deleteTag"),
        description: t("mail.list.removeEveryMessageMessages", {
          value0: name,
        }),
        action: t("mail.tag.delete"),
        destructive: true,
      }))
    )
      return;
    try {
      const affected = await call<number>("delete_mail_tag", { name });
      if (query.tag === name)
        setQuery((current) => ({ ...current, tag: "", limit: 200 }));
      await refresh();
      toast.success(t("app.tagRemovedMessages", { value0: affected }));
    } catch (error) {
      toast.error(String(error));
    }
  }
  async function saveMailTags() {
    if (!tagManager || savingMailTags) return;
    setSavingMailTags(true);
    try {
      let ids = tagManager.ids;
      if (tagManager.threads) {
        const threads = await Promise.all(
          ids.map((id) => call<Mail[]>("mail_conversation", { id })),
        );
        ids = [...new Set(threads.flat().map((mail) => mail.id))];
      }
      const initial = new Set(tagManager.initial);
      const selected = new Set(tagManager.selection);
      const changes = [...new Set([...initial, ...selected])].flatMap((tag) =>
        initial.has(tag) === selected.has(tag)
          ? []
          : [{ tag, enabled: selected.has(tag) }],
      );
      for (const id of ids)
        for (const change of changes)
          await call("set_mail_tag", {
            id,
            name: change.tag,
            enabled: change.enabled,
          });
      setTagManager(null);
      await refresh();
      toast.success(t("app.tagsUpdated"));
    } catch (error) {
      toast.error(String(error));
    } finally {
      setSavingMailTags(false);
    }
  }
  async function showDrafts() {
    setPage("drafts");
    await reloadDrafts();
  }
  async function clearDrafts() {
    if (!drafts.length || draft || clearingDraftsNow.current) return;
    const expected = drafts;
    clearingDraftsNow.current = true;
    setClearingDrafts(true);
    try {
      if (
        !(await askConfirmation({
          title: t("compose.clearDrafts"),
          description: t("compose.deleteLocalDraftsPermanently", {
            value0: expected.length,
          }),
          action: t("compose.draft.clear"),
          destructive: true,
        }))
      )
        return;
      ++draftRequest.current;
      const result = await call<{ deleted: number; cleanupPending: number }>(
        "clear_drafts",
        { drafts: expected },
      );
      ++draftRequest.current;
      const ids = new Set(expected.map((draft) => draft.id));
      setDrafts((current) => current.filter((draft) => !ids.has(draft.id)));
      await reloadDrafts();
      toast.success(t("compose.deletedDrafts", { value0: result.deleted }));
      if (result.cleanupPending)
        toast.warning(t("compose.draftsClearedTemporaryAttachments"));
    } catch (e) {
      toast.error(String(e));
      await reloadDrafts();
    } finally {
      clearingDraftsNow.current = false;
      setClearingDrafts(false);
    }
  }
  async function queueArchives(ids: string[], conversations = false) {
    if (archiving) return;
    setArchiving(true);
    try {
      const result = await call<{
        queued: number;
        alreadySaved: number;
        blocked: number;
      }>("queue_archives", { ids, conversations });
      toast.success(
        t("archive.queuedMessagesSavingAlready", {
          value0: result.queued,
          value1: result.alreadySaved,
          value2: result.blocked,
        }),
        {
          action: {
            label: t("reader.viewTasks"),
            onClick: () => {
              setSettingsSection("tasks");
              setPage("settings");
            },
          },
        },
      );
    } catch (e) {
      toast.error(String(e));
    } finally {
      setArchiving(false);
    }
  }
  async function printListed(m: Mail) {
    try {
      // Printing needs the sanitized body, which the list row does not carry.
      const loaded =
        detail?.mail.id === m.id
          ? detail
          : await call<Detail>("mail_detail", { id: m.id });
      await printMail(loaded);
    } catch (error) {
      toast.error(t("common.printingFailed", { value0: String(error) }));
    }
  }
  async function exportMail(m: Mail) {
    if (!native || demo) {
      toast.info(t("app.exportOriginalMailFiles"));
      return;
    }
    try {
      const extension = await call<string>("mail_original_format", {
        id: m.id,
      });
      if (!["eml", "emlx", "msg", "mbox"].includes(extension))
        throw new Error(t("app.determineOriginalMailFormat"));
      const { save } = await import("@tauri-apps/plugin-dialog");
      const path = await save({
        defaultPath: `${m.subject.replace(/[\\/:*?"<>|]/g, "-").slice(0, 80)}.${extension}`,
        filters: [
          { name: t("reader.originalMessage"), extensions: [extension] },
        ],
      });
      if (path) {
        await call("export_mail", { id: m.id, path });
        toast.success(t("app.fullMessageExported"));
      }
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function attachment(index: number, name: string, mail = detail?.mail) {
    if (!mail || !native || demo) {
      toast.info(t("app.downloadRealAttachmentsDesktop"));
      return;
    }
    const { save } = await import("@tauri-apps/plugin-dialog");
    const path = await save({ defaultPath: name.replace(/[\\/]/g, "-") });
    if (path)
      try {
        await call("save_attachment", { id: mail.id, index, path });
        toast.success(t("app.attachmentSaved"));
      } catch (e) {
        toast.error(String(e));
      }
  }
  async function backup(restore = false) {
    if (!native || demo) {
      toast.info(t("archive.backRealArchivesDesktop"));
      return;
    }
    const { open } = await import("@tauri-apps/plugin-dialog");
    const path = await open({
      directory: true,
      multiple: false,
      title: restore
        ? t("archive.selectAnserBackupFolder")
        : t("archive.chooseBackupDestination"),
    });
    if (path)
      try {
        const result = await call<string | number>(
          restore ? "restore_archive" : "backup_archive",
          { path },
        );
        toast.success(
          restore
            ? t("app.restoredMessages", { value0: result })
            : t("archive.backupSaved", { value0: result }),
          { duration: 7000 },
        );
        void refresh();
      } catch (e) {
        toast.error(String(e));
      }
  }
  const foldersFetchedInSession = useRef(new Set<string>());
  const folderRefreshInFlight = useRef(new Set<string>());
  const accountDragSession = useRef<{
    scope: "sidebar" | "settings";
    pointerId: number;
    sourceId: string;
    startX: number;
    startY: number;
    offsetX: number;
    offsetY: number;
    width: number;
    height: number;
    initialOrder: string[];
    currentOrder: string[];
    active: boolean;
    container: HTMLElement | null;
    cleanup: (() => void) | null;
  } | null>(null);
  const floatingDragRef = useRef<HTMLDivElement | null>(null);
  const flipBeforeRef = useRef<Map<string, number> | null>(null);
  const flipRestingRef = useRef<Map<string, { top: number; height: number }>>(
    new Map(),
  );
  const suppressedAccountClick = useRef<string | null>(null);
  const displayedAccounts = useMemo(
    () =>
      accountDragOrder
        ? applyAccountOrder(data.accounts, accountDragOrder)
        : data.accounts,
    [data.accounts, accountDragOrder],
  );
  const accountColorIndex = useMemo(
    () =>
      new Map(data.accounts.map((account, index) => [account.id, index % 4])),
    [data.accounts],
  );
  useEffect(() => {
    document.body.classList.toggle("account-dragging", !!accountDrag);
    return () => {
      document.body.classList.remove("account-dragging");
    };
  }, [accountDrag]);
  useEffect(() => {
    return () => {
      accountDragSession.current?.cleanup?.();
      accountDragSession.current = null;
    };
  }, []);
  useLayoutEffect(() => {
    const before = flipBeforeRef.current;
    const container = accountDragSession.current?.container;
    const sourceId = accountDragSession.current?.sourceId;
    if (!before || !container) return;
    flipBeforeRef.current = null;
    const items = [
      ...container.querySelectorAll<HTMLElement>("[data-account-drag-id]"),
    ];
    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const resting = new Map<string, { top: number; height: number }>();
    const moves: { el: HTMLElement; id: string; deltaY: number }[] = [];
    for (const el of items) {
      el.style.transition = "";
      el.style.transform = "";
      delete el.dataset.flipping;
      const id = el.dataset.accountDragId || "";
      if (!id) continue;
      const rect = el.getBoundingClientRect();
      resting.set(id, { top: rect.top, height: rect.height });
      if (id === sourceId || reduced) continue;
      const prevTop = before.get(id);
      if (prevTop === undefined) continue;
      const deltaY = prevTop - rect.top;
      if (Math.abs(deltaY) > 0.5) {
        moves.push({ el, id, deltaY });
      }
    }
    flipRestingRef.current = resting;
    if (!moves.length) return;
    for (const { el, deltaY } of moves) {
      el.dataset.flipping = "true";
      el.style.transform = `translate3d(0, ${deltaY}px, 0)`;
    }
    // Force layout flush so the transition starts from the inverted position.
    void container.offsetHeight;
    for (const { el } of moves) {
      el.style.transition = "transform 150ms cubic-bezier(0.22, 1, 0.36, 1)";
      el.style.transform = "";
      const clear = () => {
        el.style.transition = "";
        delete el.dataset.flipping;
        el.removeEventListener("transitionend", clear);
      };
      el.addEventListener("transitionend", clear);
      window.setTimeout(clear, 190);
    }
  }, [accountDragOrder]);
  const cachedFoldersByAccount = useMemo(() => {
    const grouped: Record<string, RemoteFolder[]> = {};
    for (const folder of serverFolders) {
      (grouped[folder.accountId] ??= []).push(folder);
    }
    return grouped;
  }, [serverFolders]);
  const remoteFolderUnreadByAccount = useMemo(() => {
    const grouped: Record<
      string,
      Record<string, { direct: number; tree: number }>
    > = {};
    for (const count of data.remoteFolderUnread || []) {
      (grouped[count.accountId] ??= {})[count.name] = {
        direct: count.direct,
        tree: count.tree,
      };
    }
    return grouped;
  }, [data.remoteFolderUnread]);
  const accountStarredUnreadByAccount = useMemo(() => {
    const grouped: Record<string, number> = {};
    for (const count of data.accountStarredUnread || []) {
      grouped[count.accountId] = count.unread;
    }
    return grouped;
  }, [data.accountStarredUnread]);
  function sameRemoteFolders(a: RemoteFolder[], b: RemoteFolder[]) {
    if (a.length !== b.length) return false;
    return a.every((item, index) => {
      const other = b[index];
      return (
        item.name === other.name &&
        item.displayName === other.displayName &&
        item.delimiter === other.delimiter &&
        item.selectable === other.selectable &&
        item.syncError === other.syncError &&
        (item.roles || []).join(",") === (other.roles || []).join(",")
      );
    });
  }
  async function loadFolders(id: string, options?: { force?: boolean }) {
    const cached = loadedFolders[id] ?? cachedFoldersByAccount[id] ?? [];
    if (
      !options?.force &&
      foldersFetchedInSession.current.has(id) &&
      !folderErrors[id] &&
      cached.length > 0
    )
      return;
    if (folderRefreshInFlight.current.has(id)) return;
    folderRefreshInFlight.current.add(id);
    const silent = !options?.force && cached.length > 0;
    if (!silent) {
      setFolderLoading((ids) => (ids.includes(id) ? ids : [...ids, id]));
      setFolderErrors((errors) =>
        errors[id] ? { ...errors, [id]: "" } : errors,
      );
    }
    try {
      const folders = await call<RemoteFolder[]>("account_folders", { id });
      foldersFetchedInSession.current.add(id);
      const changed = !sameRemoteFolders(cached, folders);
      setLoadedFolders((all) =>
        all[id] && sameRemoteFolders(all[id], folders)
          ? all
          : { ...all, [id]: folders },
      );
      if (changed) {
        setServerFolders((all) => [
          ...all.filter((f) => f.accountId !== id),
          ...folders,
        ]);
        await refresh();
      }
    } catch (e) {
      if (!silent) {
        setFolderErrors((errors) => ({ ...errors, [id]: String(e) }));
        await refresh();
      }
    } finally {
      folderRefreshInFlight.current.delete(id);
      if (!silent) {
        setFolderLoading((ids) => ids.filter((value) => value !== id));
      }
    }
  }
  async function reorderAccounts(ids: string[]) {
    const previous = dataRef.current.accounts;
    const ordered = applyAccountOrder(previous, ids);
    if (ordered.every((account, index) => account.id === previous[index]?.id))
      return;
    const optimistic = { ...dataRef.current, accounts: ordered };
    dataRef.current = optimistic;
    setData(optimistic);
    try {
      await call("reorder_accounts", { ids });
    } catch (e) {
      const reverted = { ...dataRef.current, accounts: previous };
      dataRef.current = reverted;
      setData(reverted);
      toast.error(t("account.saveAccountOrderFailed", { value0: String(e) }));
    }
  }
  function snapshotAccountItemTops(container: HTMLElement | null) {
    const tops = new Map<string, number>();
    if (!container) return tops;
    for (const item of container.querySelectorAll<HTMLElement>(
      "[data-account-drag-id]",
    )) {
      const id = item.dataset.accountDragId || "";
      if (id) tops.set(id, item.getBoundingClientRect().top);
    }
    return tops;
  }
  function computeLiveAccountOrder(
    container: HTMLElement | null,
    currentOrder: string[],
    sourceId: string,
    dragCenterY: number,
  ): string[] | null {
    if (!container || currentOrder.length < 2) return null;
    const sourceIndex = currentOrder.indexOf(sourceId);
    if (sourceIndex < 0) return null;
    const itemsById = new Map<string, HTMLElement>();
    for (const item of container.querySelectorAll<HTMLElement>(
      "[data-account-drag-id]",
    )) {
      const id = item.dataset.accountDragId || "";
      if (id) itemsById.set(id, item);
    }
    let targetIndex = sourceIndex;
    for (let index = 0; index < currentOrder.length; index++) {
      if (index === sourceIndex) continue;
      const id = currentOrder[index];
      const item = itemsById.get(id);
      if (!item) continue;
      const resting =
        item.dataset.flipping === "true"
          ? flipRestingRef.current.get(id)
          : undefined;
      const rect = resting ?? item.getBoundingClientRect();
      const mid = rect.top + rect.height / 2;
      if (index < sourceIndex && dragCenterY < mid) {
        targetIndex = Math.min(targetIndex, index);
      } else if (index > sourceIndex && dragCenterY > mid) {
        targetIndex = Math.max(targetIndex, index);
      }
    }
    if (targetIndex === sourceIndex) return null;
    const next = [...currentOrder];
    const [moved] = next.splice(sourceIndex, 1);
    next.splice(targetIndex, 0, moved);
    return next;
  }
  function finishAccountDrag(pointerId: number | null, cancelled = false) {
    const session = accountDragSession.current;
    if (!session || (pointerId !== null && session.pointerId !== pointerId))
      return;
    session.cleanup?.();
    const shouldCommit =
      session.active &&
      !cancelled &&
      session.currentOrder.some(
        (id, index) => id !== session.initialOrder[index],
      );
    const nextIds = shouldCommit ? [...session.currentOrder] : null;
    if (session.active && !cancelled) {
      suppressedAccountClick.current = session.sourceId;
      window.setTimeout(() => {
        if (suppressedAccountClick.current === session.sourceId)
          suppressedAccountClick.current = null;
      }, 0);
    }
    accountDragSession.current = null;
    flipBeforeRef.current = null;
    flipRestingRef.current.clear();
    setAccountDrag(null);
    setAccountDragOrder(null);
    if (nextIds) void reorderAccounts(nextIds);
  }
  function beginAccountDrag(
    event: ReactPointerEvent<HTMLElement>,
    scope: "sidebar" | "settings",
    sourceId: string,
  ) {
    if (
      data.accounts.length < 2 ||
      !event.isPrimary ||
      event.pointerType === "touch" ||
      event.button !== 0
    )
      return;
    if (
      scope === "sidebar" &&
      (event.target as Element).closest("[data-no-account-drag]")
    )
      return;
    accountDragSession.current?.cleanup?.();
    suppressedAccountClick.current = null;
    const container = event.currentTarget.closest<HTMLElement>(
      scope === "sidebar" ? ".account-nav" : ".settings-accounts",
    );
    const itemEl = event.currentTarget.closest<HTMLElement>(
      "[data-account-drag-id]",
    );
    const triggerRect = event.currentTarget.getBoundingClientRect();
    const itemRect = itemEl?.getBoundingClientRect() ?? triggerRect;
    const baseRect =
      scope === "sidebar"
        ? triggerRect.height > 0
          ? triggerRect
          : itemRect
        : itemRect.height > 0
          ? itemRect
          : triggerRect;
    const initialOrder = dataRef.current.accounts.map((account) => account.id);
    const session = {
      scope,
      pointerId: event.pointerId,
      sourceId,
      startX: event.clientX,
      startY: event.clientY,
      offsetX: event.clientX - baseRect.left,
      offsetY: event.clientY - baseRect.top,
      width: baseRect.width || 210,
      height: baseRect.height,
      initialOrder,
      currentOrder: [...initialOrder],
      active: false,
      container,
      cleanup: null as (() => void) | null,
    };
    const onMove = (moveEvent: PointerEvent) => {
      if (
        accountDragSession.current !== session ||
        moveEvent.pointerId !== session.pointerId
      )
        return;
      if (
        !session.active &&
        Math.hypot(
          moveEvent.clientX - session.startX,
          moveEvent.clientY - session.startY,
        ) < 5
      )
        return;
      moveEvent.preventDefault();
      const x = moveEvent.clientX - session.offsetX;
      const y = moveEvent.clientY - session.offsetY;
      if (!session.active) {
        session.active = true;
        setAccountDrag({
          scope: session.scope,
          sourceId: session.sourceId,
          x,
          y,
          width: session.width,
          height: session.height,
        });
      } else if (floatingDragRef.current) {
        floatingDragRef.current.style.transform = `translate3d(${x}px, ${y}px, 0)`;
      }
      const dragCenterY =
        session.height > 0 ? y + session.height / 2 : moveEvent.clientY;
      const nextOrder = computeLiveAccountOrder(
        session.container,
        session.currentOrder,
        session.sourceId,
        dragCenterY,
      );
      if (nextOrder) {
        flipBeforeRef.current = snapshotAccountItemTops(session.container);
        session.currentOrder = nextOrder;
        setAccountDragOrder(nextOrder);
      }
    };
    const onUp = (upEvent: PointerEvent) => {
      if (upEvent.pointerId !== session.pointerId) return;
      if (session.active) upEvent.preventDefault();
      finishAccountDrag(upEvent.pointerId, false);
    };
    const onCancel = (cancelEvent: PointerEvent) => {
      if (cancelEvent.pointerId !== session.pointerId) return;
      finishAccountDrag(cancelEvent.pointerId, true);
    };
    const onKeyDown = (keyEvent: KeyboardEvent) => {
      if (keyEvent.key !== "Escape") return;
      keyEvent.preventDefault();
      finishAccountDrag(null, true);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKeyDown);
    session.cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKeyDown);
    };
    accountDragSession.current = session;
  }
  function remoteFolder(accountId: string, name: string) {
    return (loadedFolders[accountId] || serverFolders).find(
      (folder) => folder.accountId === accountId && folder.name === name,
    );
  }
  function isNonUnreadMail(mail: Mail) {
    if (query.view === "sent") return true;
    const selectedFolder = query.remoteFolder
      ? remoteFolder(mail.accountId, query.remoteFolder)
      : undefined;
    const folder = remoteFolder(mail.accountId, mail.sourceFolder);
    return (
      !!selectedFolder?.roles?.some(
        (role) => role === "sent" || role === "drafts",
      ) ||
      !!folder?.roles?.some((role) => role === "sent" || role === "drafts") ||
      ((mail.sourceFolder === "Sent" || mail.sourceFolder === "Drafts") &&
        !folder)
    );
  }
  async function openRemoteFolder(
    accountId: string,
    folder: string,
    tree = false,
    delimiter = "",
  ) {
    navigate("remote", accountId, "", folder, tree, delimiter);
    if (demo || tree || remoteFolder(accountId, folder)?.syncError) return;
    try {
      await call("sync_remote_folder", { id: accountId, folder });
      await refresh();
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function markRemoteFolderRead(
    accountId: string,
    folder: string,
    tree: boolean,
    delimiter: string,
    starred: boolean,
  ) {
    const key = `${accountId}\u0000${starred ? "starred" : folder}`;
    if (markingFolders.current.has(key)) return;
    markingFolders.current.add(key);
    try {
      const changed = await call<number>("mark_folder_read", {
        accountId,
        folder,
        tree,
        delimiter,
        starred,
      });
      await refresh();
      toast.success(
        changed
          ? t("reader.markedMessagesRead", { value0: changed })
          : t("reader.noUnreadMessages"),
      );
    } catch (error) {
      toast.error(String(error));
      await refresh();
    } finally {
      markingFolders.current.delete(key);
    }
  }
  const activeAccount = data.accounts.find((a) => a.id === query.accountId),
    title = query.tag
      ? query.tag
      : query.remoteFolder
        ? (() => {
            const folder = remoteFolder(query.accountId, query.remoteFolder);
            return folder ? remoteFolderLabel(folder) : query.remoteFolder;
          })()
        : query.folder ||
          (query.view === "starred" && query.accountId
            ? t("common.starredMail")
            : activeAccount?.name) ||
          viewNames[query.view];
  const nav = (view: string, Icon: typeof Inbox, count?: number) => {
    const dropKind =
      view === "starred"
        ? "starred"
        : view === "local"
          ? "archive"
          : view === "trash"
            ? "trash"
            : undefined;
    return (
      <Button
        variant="ghost"
        className={`nav-item ${page === "mail" && query.view === view && !query.accountId && !query.folder && !query.tag ? "active" : ""}`}
        onClick={() => navigate(view)}
        key={view}
        data-mail-drop-kind={dropKind}
        data-mail-drop-label={dropKind ? viewNames[view] : undefined}
      >
        <Icon size={16} className={`nav-icon nav-icon-${view}`} />
        <span>{viewNames[view]}</span>
        {!!count && (
          <em className={view === "all" ? "nav-unread-count" : "nav-total-count"}>
            {count}
          </em>
        )}
      </Button>
    );
  };
  const activeMailBase =
    detail?.mail.id === selected
      ? detail.mail
      : headerMail?.id === selected
        ? headerMail
        : null;
  const activeMail = activeMailBase
    ? {
        ...activeMailBase,
        ...localChanges.current.get(activeMailBase.id),
      }
    : null;
  useLayoutEffect(() => {
    if (!mailTabsEnabled || !activeMailBase) return;
    const { id, subject, conversationId } = activeMailBase;
    setMailTabs((tabs) =>
      tabs.some((tab) => tab.id === id)
        ? tabs
        : [...tabs, { id, subject, conversationId }],
    );
  }, [activeMailBase, mailTabsEnabled]);
  const tagNameValue = tagNameDialog?.value.trim() || "";
  const tagNameInvalid =
    !tagNameValue ||
    tagNameValue.length > 48 ||
    (data.tags || []).some(
      (tag) =>
        tag.toLowerCase() === tagNameValue.toLowerCase() &&
        (tagNameDialog?.mode !== "rename" ||
          tag.toLowerCase() !== tagNameDialog.current.toLowerCase()),
    );
  const mailTagSelectionChanged =
    !!tagManager &&
    [...new Set([...tagManager.initial, ...tagManager.selection])].some(
      (tag) =>
        tagManager.initial.includes(tag) !== tagManager.selection.includes(tag),
    );
  const bodyReady = detail?.mail.id === selected;
  const formatListTime = useMemo(
    () => createMailListTimeFormatter(),
    // data.messages 刷新或切换语言时重建（兼顾跨天时间显示），点击/输入时复用同一组 Intl.DateTimeFormat
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [language, data.messages],
  );
  const accountColorById = useMemo(() => {
    const map = new Map<string, number>();
    data.accounts.forEach((account, index) => {
      map.set(account.id, index % 4);
    });
    return map;
  }, [data.accounts]);
  const checkedSet = useMemo(() => new Set(checked), [checked]);
  const mailDragIdSet = useMemo(
    () => new Set(mailDrag?.ids ?? []),
    [mailDrag?.ids],
  );
  const foldersByAccountId = useMemo(() => {
    const map = new Map<string, RemoteFolder[]>();
    for (const folder of serverFolders) {
      const list = map.get(folder.accountId);
      if (list) list.push(folder);
      else map.set(folder.accountId, [folder]);
    }
    for (const [accountId, folders] of Object.entries(loadedFolders)) {
      if (folders.length) map.set(accountId, folders);
    }
    return map;
  }, [loadedFolders, serverFolders]);
  async function transferMailsToServerFolder(
    ids: string[],
    accountId: string,
    targetFolder: string,
    kind: "move" | "copy",
    targetLabel?: string,
  ) {
    if (!ids.length) return;
    if (demo) {
      toast.info(t("demo.modeNotPerformServer"));
      return;
    }
    const mailPool = new Map<string, Mail>();
    for (const item of dataRef.current.messages) mailPool.set(item.id, item);
    if (detail?.mail) mailPool.set(detail.mail.id, detail.mail);
    const targets = ids
      .map((id) => mailPool.get(id))
      .filter((item): item is Mail => !!item && item.accountId === accountId);
    if (!targets.length) {
      toast.warning(t("mail.drag.crossAccountBlocked"));
      return;
    }
    const accountFolders = foldersByAccountId.get(accountId) ?? [];
    const resolvedLabel =
      targetLabel ||
      accountFolders.find((f) => f.name === targetFolder)?.displayName ||
      targetFolder;
    let queued = 0;
    let skipped = 0;
    let lastError = "";
    const activeRemoteFolder =
      queryRef.current.view === "remote" &&
      !queryRef.current.remoteFolderTree &&
      queryRef.current.remoteFolder
        ? queryRef.current.remoteFolder
        : "";
    const resolvedItems = await Promise.all(
      targets.map(async (mail) => {
        try {
          let source: string;
          if (
            activeRemoteFolder &&
            (!mail.sourceFolder || mail.sourceFolder === activeRemoteFolder)
          ) {
            source = activeRemoteFolder;
          } else {
            const sources = await call<string[]>("copy_sources", {
              id: mail.id,
            });
            try {
              source = directorySource(
                mail,
                sources,
                accountFolders,
                queryRef.current.view,
                queryRef.current.remoteFolder,
              );
            } catch (err) {
              if (sources.length === 1) source = sources[0];
              else if (mail.sourceFolder && sources.includes(mail.sourceFolder))
                source = mail.sourceFolder;
              else throw err;
            }
          }
          if (
            kind === "move" &&
            source.toLowerCase() === targetFolder.toLowerCase()
          ) {
            return { kind: "skip" as const };
          }
          return { kind: "item" as const, id: mail.id, source };
        } catch (e) {
          return { kind: "error" as const, error: String(e) };
        }
      }),
    );
    const batchItems: { id: string; source: string }[] = [];
    for (const item of resolvedItems) {
      if (item.kind === "skip") skipped++;
      else if (item.kind === "error") lastError = item.error;
      else batchItems.push({ id: item.id, source: item.source });
    }
    if (batchItems.length === 1) {
      try {
        await call(
          kind === "move" ? "queue_server_move" : "queue_server_copy",
          {
            id: batchItems[0].id,
            source: batchItems[0].source,
            target: targetFolder,
          },
        );
        queued++;
      } catch (e) {
        lastError = String(e);
      }
    } else if (batchItems.length > 1) {
      try {
        const res = await call<{
          queued: number;
          skipped: number;
          lastError?: string | null;
        }>("queue_server_transfer_batch", {
          items: batchItems,
          target: targetFolder,
          kind,
        });
        queued += res.queued;
        skipped += res.skipped;
        if (res.lastError) lastError = res.lastError;
      } catch (e) {
        lastError = String(e);
      }
    }
    if (queued > 0) {
      toast.success(
        t(
          kind === "move"
            ? "mail.drag.queuedMoveToast"
            : "mail.drag.queuedCopyToast",
          { value0: queued, value1: resolvedLabel },
        ),
        {
          action: {
            label: t("reader.viewTasks"),
            onClick: () => {
              setSettingsSection("tasks");
              setPage("settings");
            },
          },
        },
      );
      if (checked.length > 0 && ids.length >= checked.length) setChecked([]);
    } else if (lastError) {
      toast.error(lastError);
    } else if (skipped > 0) {
      toast.info(t("mail.drag.alreadyInFolder", { value0: resolvedLabel }));
    }
  }
  async function applyTagToMails(ids: string[], tag: string) {
    if (!ids.length || !tag) return;
    try {
      let allIds = ids;
      if (grouped) {
        const threads = await Promise.all(
          ids.map((id) => call<Mail[]>("mail_conversation", { id })),
        );
        allIds = [...new Set(threads.flat().map((m) => m.id))];
      }
      await Promise.all(
        allIds.map((id) =>
          call("set_mail_tag", { id, name: tag, enabled: true }),
        ),
      );
      await refresh();
      toast.success(
        t("mail.drag.taggedToast", { value0: ids.length, value1: tag }),
      );
    } catch (e) {
      toast.error(String(e));
    }
  }
  function executeMailDrop(
    target: MailDropTarget,
    mails: Mail[],
    copyMode: boolean,
  ) {
    const evalResult = evaluateMailDrop(
      target,
      mails,
      copyMode,
      queryRef.current.remoteFolder,
    );
    if (!evalResult.valid || !evalResult.eligibleMails.length) return;
    const ids = evalResult.eligibleMails.map((m) => m.id);
    switch (target.kind) {
      case "remote":
        if (target.accountId && target.folder) {
          void transferMailsToServerFolder(
            ids,
            target.accountId,
            target.folder,
            copyMode ? "copy" : "move",
            target.label,
          );
        }
        break;
      case "local-folder":
        if (target.folder) {
          void mutate(ids, "folder", target.folder, grouped);
          if (checked.length > 0) setChecked([]);
        }
        break;
      case "archive":
        void queueArchives(ids, grouped);
        if (checked.length > 0) setChecked([]);
        break;
      case "starred":
        void mutate(ids, "star", "true", grouped);
        if (checked.length > 0) setChecked([]);
        break;
      case "trash":
        void mutate(ids, "trash", "true", grouped);
        if (checked.length > 0) setChecked([]);
        break;
      case "tag":
        if (target.tag) {
          void applyTagToMails(ids, target.tag);
          if (checked.length > 0) setChecked([]);
        }
        break;
    }
  }
  function beginMailDrag(event: ReactPointerEvent<HTMLElement>, mail: Mail) {
    if (
      !event.isPrimary ||
      event.pointerType === "touch" ||
      event.button !== 0
    )
      return;
    const el = event.target as Element | null;
    if (el?.closest('.row-check, [role="checkbox"]')) return;
    mailDragSessionRef.current?.cleanup?.();

    const startX = event.clientX;
    const startY = event.clientY;
    const pointerId = event.pointerId;
    let active = false;
    let draggedMails: Mail[] = [];
    let draggedIds: string[] = [];
    let lastX = startX;
    let lastY = startY;
    let copyMode = event.altKey;
    let hoveredEl: HTMLElement | null = null;
    let hoveredTarget: MailDropTarget | null = null;
    let lastTargetKey = "";
    let expandEl: HTMLElement | null = null;
    let expandTimer: number | null = null;

    const clearExpandTimer = () => {
      if (expandTimer !== null) {
        window.clearTimeout(expandTimer);
        expandTimer = null;
      }
      expandEl = null;
    };
    const clearHovered = () => {
      if (hoveredEl) {
        delete hoveredEl.dataset.mailDropActive;
        hoveredEl = null;
      }
      hoveredTarget = null;
    };
    const updateHit = (clientX: number, clientY: number, alt: boolean) => {
      lastX = clientX;
      lastY = clientY;
      copyMode = alt;
      if (mailDragFloatingRef.current) {
        mailDragFloatingRef.current.style.transform = `translate3d(${clientX + 14}px, ${clientY + 12}px, 0)`;
      }
      const expandCandidate = findDragExpandElement(clientX, clientY);
      if (expandCandidate !== expandEl) {
        clearExpandTimer();
        if (expandCandidate) {
          expandEl = expandCandidate;
          expandTimer = window.setTimeout(() => {
            if (!active || expandEl !== expandCandidate) return;
            const kind = expandCandidate.dataset.mailDragExpand;
            if (kind === "account") {
              const accId = expandCandidate.dataset.mailDragExpandAccount;
              if (accId) {
                setCollapsedAccounts((prev) =>
                  prev.filter((id) => id !== accId),
                );
              }
            } else if (kind === "folder") {
              const trigger = expandCandidate.querySelector<HTMLElement>(
                '[data-mail-drag-expand-trigger="true"]',
              );
              trigger?.click();
            }
            clearExpandTimer();
          }, 480);
        }
      }

      const target = findMailDropTarget(clientX, clientY);
      if (hoveredEl && hoveredEl !== target?.element) {
        delete hoveredEl.dataset.mailDropActive;
      }
      hoveredTarget = target;
      hoveredEl = target?.element ?? null;

      let targetLabel = "";
      let targetMode:
        | "move"
        | "copy"
        | "local-folder"
        | "archive"
        | "star"
        | "trash"
        | "tag"
        | null = null;
      let targetValid = false;

      if (target) {
        const res = evaluateMailDrop(
          target,
          draggedMails,
          copyMode,
          queryRef.current.remoteFolder,
        );
        targetValid = res.valid;
        targetMode = res.mode;
        targetLabel = target.label;
        target.element.dataset.mailDropActive = res.valid
          ? res.mode === "copy"
            ? "copy"
            : "valid"
          : "invalid";
      }

      const nextKey = `${copyMode ? 1 : 0}|${targetValid ? 1 : 0}|${targetMode ?? ""}|${targetLabel}`;
      if (nextKey !== lastTargetKey) {
        lastTargetKey = nextKey;
        setMailDrag({
          mails: draggedMails,
          ids: draggedIds,
          x: clientX + 14,
          y: clientY + 12,
          copyMode,
          targetLabel,
          targetMode,
          targetValid,
        });
      }
    };

    const cleanup = () => {
      clearExpandTimer();
      clearHovered();
      delete document.body.dataset.mailDragging;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keyup", onKey);
      mailDragSessionRef.current = null;
    };

    const finish = (cancelled: boolean) => {
      const wasActive = active;
      const dropTarget = hoveredTarget;
      const finalCopy = copyMode;
      const finalMails = draggedMails;
      active = false;
      cleanup();
      setMailDrag(null);
      if (wasActive) {
        suppressedMailClickRef.current = true;
        window.setTimeout(() => {
          suppressedMailClickRef.current = false;
        }, 0);
        if (!cancelled && dropTarget && finalMails.length) {
          executeMailDrop(dropTarget, finalMails, finalCopy);
        }
      }
    };

    const onMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      if (!active) {
        if (
          Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) < 6
        )
          return;
        active = true;
        const currentChecked = checked;
        if (currentChecked.length > 0 && currentChecked.includes(mail.id)) {
          const checkedLookup = new Set(currentChecked);
          draggedMails = dataRef.current.messages.filter((item) =>
            checkedLookup.has(item.id),
          );
          if (!draggedMails.length) draggedMails = [mail];
        } else {
          draggedMails = [mail];
        }
        draggedIds = draggedMails.map((item) => item.id);
        document.body.dataset.mailDragging = "true";
        lastTargetKey = "";
        setMailDrag({
          mails: draggedMails,
          ids: draggedIds,
          x: moveEvent.clientX + 14,
          y: moveEvent.clientY + 12,
          copyMode: moveEvent.altKey,
          targetLabel: "",
          targetMode: null,
          targetValid: false,
        });
      }
      moveEvent.preventDefault();
      updateHit(moveEvent.clientX, moveEvent.clientY, moveEvent.altKey);
    };
    const onUp = (upEvent: PointerEvent) => {
      if (upEvent.pointerId !== pointerId) return;
      if (active) upEvent.preventDefault();
      finish(false);
    };
    const onCancel = (cancelEvent: PointerEvent) => {
      if (cancelEvent.pointerId !== pointerId) return;
      finish(true);
    };
    const onKey = (keyEvent: KeyboardEvent) => {
      if (!active) return;
      if (keyEvent.key === "Escape") {
        keyEvent.preventDefault();
        finish(true);
        return;
      }
      if (keyEvent.key === "Alt") {
        updateHit(lastX, lastY, keyEvent.altKey);
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKey);
    window.addEventListener("keyup", onKey);
    mailDragSessionRef.current = { cleanup };
  }
  const remoteFolderByKey = useMemo(() => {
    const map = new Map<string, RemoteFolder>();
    for (const folder of serverFolders) {
      map.set(`${folder.accountId}\0${folder.name}`, folder);
    }
    for (const [accountId, folders] of Object.entries(loadedFolders)) {
      for (const folder of folders) {
        map.set(`${accountId}\0${folder.name}`, folder);
      }
    }
    return map;
  }, [loadedFolders, serverFolders]);
  const mailListRowActionsRef = useRef<MailListRowActions>({
    openMail: () => {},
    toggleChecked: () => {},
    mutate: () => {},
    openTagManager: () => {},
    queueArchive: () => {},
    exportMail: () => {},
    printListed: () => {},
    openMoveFolder: () => {},
    compose: () => {},
  });
  mailListRowActionsRef.current = {
    openMail: (m) => void openMail(m),
    clickMail: (m, event: ReactMouseEvent<HTMLElement>) => {
      if (suppressedMailClickRef.current) return;
      if (event.metaKey || event.ctrlKey) {
        event.preventDefault();
        setChecked((prev) =>
          computeCmdClickSelection(prev, selectionRef.current, m.id),
        );
        selectionAnchorRef.current = m.id;
        selectionCursorRef.current = m.id;
        return;
      }
      if (event.shiftKey) {
        event.preventDefault();
        const anchor = selectionAnchorRef.current || selectionRef.current || m.id;
        if (!selectionAnchorRef.current) selectionAnchorRef.current = anchor;
        selectionCursorRef.current = m.id;
        setChecked(computeRangeSelection(dataRef.current.messages, anchor, m.id));
        return;
      }
      if (checked.length > 0) setChecked([]);
      selectionAnchorRef.current = m.id;
      selectionCursorRef.current = m.id;
      void openMail(m);
    },
    doubleClickMail: (m, event: ReactMouseEvent<HTMLElement>) => {
      if (event.metaKey || event.ctrlKey || event.shiftKey) return;
      if (selectionRef.current !== m.id) void openMail(m);
      setReaderExpanded((v) => !v);
    },
    beginMailDrag,
    getSelectedIds: () => (checked.length > 0 ? checked : []),
    toggleChecked: (id, v) => {
      selectionAnchorRef.current = id;
      selectionCursorRef.current = id;
      setChecked((ids) =>
        v ? (ids.includes(id) ? ids : [...ids, id]) : ids.filter((x) => x !== id),
      );
    },
    mutate: (ids, field, value, whole = false) =>
      void mutate(ids, field, value, whole),
    openTagManager: (m, useSelection = false) => {
      if (useSelection && checked.length > 1) {
        const selectedMails = dataRef.current.messages.filter((item) =>
          checkedSet.has(item.id),
        );
        openTagManager(checked, grouped, selectedMails);
        return;
      }
      openTagManager([m.id], grouped, [m]);
    },
    queueArchive: (id, useSelection = false) =>
      void queueArchives(
        useSelection && checked.length > 1 ? checked : [id],
        useSelection && checked.length > 1 ? grouped : false,
      ),
    exportMail: (m) => void exportMail(m),
    printListed: (m) => void printListed(m),
    openMoveFolder: (m, useSelection = false) => {
      if (useSelection && checked.length > 1) {
        setMoveIds(checked);
        setMoveThreads(grouped);
        setMoveFolder("");
        return;
      }
      setMoveIds([m.id]);
      setMoveThreads(false);
      setMoveFolder(m.localFolder);
    },
    serverTransfer: (ids, accountId, targetFolder, kind) =>
      void transferMailsToServerFolder(ids, accountId, targetFolder, kind),
    compose: (m, forward, all) => compose(m, forward, all),
  };
  const activeConversationId = grouped ? detail?.mail.conversationId || "" : "";
  const shell = (
    <SidebarProvider
      className={`app-shell ${readerExpanded ? "reader-expanded" : ""}`}
      open={sidebarOpen}
      onOpenChange={setSidebarOpen}
    >
      <DesktopTitlebar />
      <Toaster
        position="bottom-center"
        theme={theme.mode}
        closeButton
        toastOptions={{
          classNames: {
            toast: "anser-toast",
            success: "anser-toast-success",
            warning: "anser-toast-warning",
            error: "anser-toast-error",
            info: "anser-toast-info",
            actionButton: "anser-toast-action",
          },
        }}
      />
      <div className="top-actions app-actions">
        <EmlViewer />
        {publicPreview && (
          <Badge variant="secondary">
            {t("reader.webPreviewFictionalData")}
          </Badge>
        )}
        {demo && !publicPreview && (
          <Button variant="ghost" className="demo-badge" onClick={demoMode}>
            {t("app.demoModeExit")}
          </Button>
        )}
        <Button
          variant="ghost"
          size="sm"
          className="connection"
          title={
            syncEmail
              ? `${t("app.backgroundTasks")} · ${t("mail.sync.checkingAccount", { value0: syncEmail })}`
              : syncing
                ? `${t("app.backgroundTasks")} · ${t("mail.sync.checkingMail")}`
                : t("app.backgroundTasks")
          }
          onClick={() => {
            setSettingsSection("tasks");
            setPage("settings");
          }}
        >
          <i
            className={syncing || syncEmail ? "pulse" : ""}
            aria-hidden="true"
          />
          <span className="truncate">
            {demo
              ? t("app.sampleData")
              : syncEmail
                ? t("mail.sync.checkingAccount", { value0: syncEmail })
                : syncing
                  ? t("mail.sync.checkingMail")
                  : data.accounts.length
                    ? t("mail.sync.mailStatus")
                    : t("mail.folder.noMailboxConnected")}
          </span>
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          title={`${t("app.keyboardShortcuts")} · ${mailShortcutKeys.shortcutsHelp}`}
          aria-label={t("app.keyboardShortcuts")}
          onClick={() => setShortcutsDialogOpen(true)}
        >
          <Keyboard size={15} />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          title={
            theme.mode === "light"
              ? t("app.lightModeSwitchDark")
              : theme.mode === "dark"
                ? t("app.darkModeSwitchFollow")
                : t("app.followingSystemAppearanceSwitch")
          }
          aria-label={
            theme.mode === "light"
              ? t("app.lightModeSwitchDark")
              : theme.mode === "dark"
                ? t("app.darkModeSwitchFollow")
                : t("app.followingSystemAppearanceSwitch")
          }
          onClick={theme.cycleMode}
        >
          {theme.mode === "light" ? (
            <Sun size={16} />
          ) : theme.mode === "dark" ? (
            <Moon size={16} />
          ) : (
            <Monitor size={16} />
          )}
        </Button>
      </div>
      <NavigationLayout
        open={sidebarOpen}
        expanded={readerExpanded}
        sidebar={
          <Sidebar variant="inset" collapsible="none" className="mail-sidebar">
            <SidebarHeader className="mail-sidebar-header">
              <div className="brand">
                <img
                  src={`${import.meta.env.BASE_URL}app-icon.png`}
                  alt={t("app.anserAppIcon")}
                />
                <strong>{t("app.name")}</strong>
              </div>
              <Button
                className="compose-button"
                disabled={clearingDrafts}
                onClick={() => compose()}
              >
                <SquarePen size={15} />
                {t("compose.compose")}
                <kbd>{shortcut("⌘N")}</kbd>
              </Button>
            </SidebarHeader>
            <SidebarContent className="sidebar" ref={sidebarScrollFade}>
              <nav className="primary-nav">
                {nav("all", Inbox, data.stats.unread)}
                {nav("starred", Star)}
                {nav("sent", Send)}
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "drafts" ? "active" : ""}`}
                  onClick={() => void showDrafts()}
                >
                  <FileText size={17} className="nav-icon-blue" />
                  <span>{t("mail.folder.drafts")}</span>
                </Button>
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "outbox" ? "active" : ""}`}
                  onClick={() => setPage("outbox")}
                >
                  <History size={17} className="nav-icon-blue" />
                  <span>{t("outbox.sendHistory")}</span>
                </Button>
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "bulk" ? "active" : ""}`}
                  onClick={() => setPage("bulk")}
                >
                  <Mails size={17} className="nav-icon-blue" />
                  <span>{t("bulk.title")}</span>
                </Button>
              </nav>
              {displayedAccounts.length === 0 ? (
                <Collapsible
                  open={sidebarSections.accounts}
                  onOpenChange={(open) =>
                    setSidebarSections((current) => ({
                      ...current,
                      accounts: open,
                    }))
                  }
                >
                  <div className="nav-section-heading">
                    <CollapsibleTrigger asChild>
                      <Button
                        variant="ghost"
                        className="sidebar-section-trigger"
                        aria-label={t("account.myAccounts")}
                      >
                        <ChevronRight
                          size={13}
                          className={sidebarSections.accounts ? "rotate-90" : ""}
                        />
                        <span>{t("account.myAccounts")}</span>
                      </Button>
                    </CollapsibleTrigger>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      title={t("account.addEmailAccount")}
                      aria-label={t("account.addEmailAccount")}
                      disabled={publicPreview}
                      onClick={() => setAccountDialog(true)}
                    >
                      <Plus size={15} />
                    </Button>
                  </div>
                  <CollapsibleContent className="account-nav">
                    <Button
                      variant="ghost"
                      className="add-account-dashed"
                      onClick={() => setAccountDialog(true)}
                    >
                      <Plus size={14} />
                      {t("mail.folder.connectFirstMailbox")}
                    </Button>
                  </CollapsibleContent>
                </Collapsible>
              ) : (
                <div className="account-nav">
                  {displayedAccounts.map((a, i) => {
                    const foldersForAccount =
                      loadedFolders[a.id] ?? cachedFoldersByAccount[a.id] ?? [];
                    const dragging =
                      accountDrag?.scope === "sidebar" &&
                      accountDrag.sourceId === a.id;
                    const accountOpen = !collapsedAccounts.includes(a.id);
                    const accountMenuItems = (
                      <>
                        <ContextMenuItem
                          onSelect={() => {
                            setEditingAccount(a);
                            setAccountDialog(true);
                          }}
                        >
                          {t("account.editAccountSettings")}
                        </ContextMenuItem>
                        <ContextMenuItem
                          disabled={
                            publicPreview ||
                            demo ||
                            !a.enabled ||
                            a.protocol !== "imap"
                          }
                          onSelect={() => setCreateRemoteFolderAccount(a)}
                        >
                          {t("account.createRemoteFolder")}
                        </ContextMenuItem>
                        {a.protocol === "imap" && (
                          <ContextMenuItem
                            onSelect={() => setMappingAccount(a)}
                          >
                            {t("mail.folder.specialFolders")}
                          </ContextMenuItem>
                        )}
                        <ContextMenuItem
                          disabled={
                            publicPreview || demo || !a.enabled || syncing
                          }
                          onSelect={() => void syncAccount(a)}
                        >
                          {t("account.checkNow")}
                        </ContextMenuItem>
                        <ContextMenuItem
                          disabled={publicPreview || demo || reconLoading}
                          onSelect={() => void openRecon(a)}
                        >
                          {t("account.reconcile")}
                        </ContextMenuItem>
                        <ContextMenuItem
                          disabled={publicPreview || demo}
                          onSelect={() => void toggleAccount(a)}
                        >
                          {a.enabled
                            ? t("mail.sync.pauseMailChecks")
                            : t("mail.sync.enableMailChecks")}
                        </ContextMenuItem>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          onSelect={() => {
                            setRetentionIntro(false);
                            setRetentionAccount(a);
                          }}
                        >
                          {t("archive.localStorageSettings")}
                        </ContextMenuItem>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          variant="destructive"
                          onSelect={() => setRemovingAccount(a)}
                        >
                          {t("mail.list.removeAccount")}
                        </ContextMenuItem>
                      </>
                    );
                    const hasFlatFolders =
                      !folderErrors[a.id] && foldersForAccount.length > 0;
                    const accountActive =
                      page === "mail" &&
                      query.accountId === a.id &&
                      !query.folder &&
                      !query.remoteFolder &&
                      query.view !== "starred";
                    return (
                      <Collapsible
                        key={a.id}
                        open={accountOpen}
                        onOpenChange={(open) =>
                          setCollapsedAccounts((prev) =>
                            open
                              ? prev.filter((id) => id !== a.id)
                              : prev.includes(a.id)
                                ? prev
                                : [...prev, a.id],
                          )
                        }
                        className="account-nav-group account-nav-flat"
                        data-account-drag-id={a.id}
                        data-drag-ghost={dragging ? "true" : undefined}
                      >
                        <ContextMenu>
                          <ContextMenuTrigger asChild>
                            <div
                              className={`account-section-header${accountActive ? " is-active" : ""}`}
                              data-mail-drag-expand={
                                !accountOpen ? "account" : undefined
                              }
                              data-mail-drag-expand-account={a.id}
                              onPointerDown={(event) =>
                                beginAccountDrag(event, "sidebar", a.id)
                              }
                            >
                              <Button
                                variant="ghost"
                                className="account-section-title"
                                title={a.email}
                                onClick={() => navigate("all", a.id)}
                              >
                                <span className="truncate">{a.name}</span>
                                {!a.enabled && (
                                  <PauseCircle
                                    size={12}
                                    className="paused-account-icon shrink-0 text-muted-foreground"
                                    aria-label={t("account.paused")}
                                  />
                                )}
                              </Button>
                              <div className="account-section-actions">
                                {folderErrors[a.id] ? (
                                  <Button
                                    variant="ghost"
                                    size="icon-xs"
                                    className="account-section-action-btn is-visible"
                                    aria-label={t("app.loadRetryFailed")}
                                    onClick={() =>
                                      void loadFolders(a.id, { force: true })
                                    }
                                  >
                                    <RefreshCw size={12} />
                                  </Button>
                                ) : (
                                  sidebarAccountError(a, serverFolders) && (
                                    <Button
                                      variant="ghost"
                                      size="icon-xs"
                                      className="account-section-action-btn is-visible"
                                      onClick={() => {
                                        setSettingsSection("tasks");
                                        setPage("settings");
                                      }}
                                      aria-label={t("mail.sync.mailFailed", {
                                        value0: a.name,
                                      })}
                                    >
                                      <AlertCircle
                                        size={13}
                                        className="text-destructive"
                                      />
                                    </Button>
                                  )
                                )}
                                {i === 0 && (
                                  <Button
                                    variant="ghost"
                                    size="icon-xs"
                                    className="account-section-action-btn"
                                    title={t("account.addEmailAccount")}
                                    aria-label={t("account.addEmailAccount")}
                                    disabled={publicPreview}
                                    onClick={() => setAccountDialog(true)}
                                  >
                                    <Plus size={13} />
                                  </Button>
                                )}
                                <CollapsibleTrigger asChild>
                                  <Button
                                    variant="ghost"
                                    size="icon-xs"
                                    className="account-section-action-btn"
                                    aria-label={a.name}
                                  >
                                    <ChevronRight
                                      size={12}
                                      className={accountOpen ? "rotate-90" : ""}
                                    />
                                  </Button>
                                </CollapsibleTrigger>
                              </div>
                            </div>
                          </ContextMenuTrigger>
                          <ContextMenuContent className="w-56">
                            {accountMenuItems}
                          </ContextMenuContent>
                        </ContextMenu>
                        {hasFlatFolders && (
                          <CollapsibleContent className="remote-folder-list">
                            <RemoteFolderList
                              folders={foldersForAccount}
                              order={folderOrder[a.id] ?? []}
                              onReorder={(names) => saveFolderOrder(a.id, names)}
                              accountMenuItems={accountMenuItems}
                              selected={
                                query.accountId === a.id
                                  ? query.remoteFolder || ""
                                  : ""
                              }
                              selectedTree={!!query.remoteFolderTree}
                              starredSelected={
                                query.accountId === a.id &&
                                query.view === "starred"
                              }
                              unread={remoteFolderUnreadByAccount[a.id] || {}}
                              starredUnread={
                                accountStarredUnreadByAccount[a.id] || 0
                              }
                              onSelect={(name, tree, delimiter) =>
                                void openRemoteFolder(a.id, name, tree, delimiter)
                              }
                              onSelectStarred={
                                data.accounts.length > 1
                                  ? () => navigate("starred", a.id)
                                  : undefined
                              }
                              onMarkRead={(name, tree, delimiter, starred) =>
                                void markRemoteFolderRead(
                                  a.id,
                                  name,
                                  tree,
                                  delimiter,
                                  starred,
                                )
                              }
                              onRenameFolder={
                                publicPreview || demo
                                  ? undefined
                                  : (folder) =>
                                      chooseRemoteFolderAction(folder, "rename")
                              }
                              onDeleteFolder={
                                publicPreview || demo
                                  ? undefined
                                  : (folder) =>
                                      chooseRemoteFolderAction(folder, "delete")
                              }
                            />
                          </CollapsibleContent>
                        )}
                      </Collapsible>
                    );
                  })}
                </div>
              )}
              <Collapsible
                open={sidebarSections.saved}
                onOpenChange={(open) => {
                  setSidebarSections((current) => ({
                    ...current,
                    saved: open,
                  }));
                  if (!open) {
                    skipFolderBlur.current = true;
                    setFolderInputOpen(false);
                    setFolderValue("");
                    setFolderError("");
                  }
                }}
              >
                <div className="nav-section-heading">
                  <CollapsibleTrigger asChild>
                    <Button
                      variant="ghost"
                      className="sidebar-section-trigger"
                      aria-label={t("common.storage.savedOnDevice")}
                    >
                      <ChevronRight
                        size={13}
                        className={sidebarSections.saved ? "rotate-90" : ""}
                      />
                      <span>{t("common.storage.savedOnDevice")}</span>
                    </Button>
                  </CollapsibleTrigger>
                  <div className="flex items-center gap-1">
                    <Button
                      ref={folderCreateTrigger}
                      variant="ghost"
                      size="icon-xs"
                      title={t("archive.import.newLocalFolder")}
                      aria-label={t("archive.import.newLocalFolder")}
                      onClick={() => {
                        skipFolderBlur.current = false;
                        setFolderValue("");
                        setFolderError("");
                        setFolderInputOpen(true);
                        setSidebarSections((current) => ({
                          ...current,
                          saved: true,
                        }));
                      }}
                    >
                      <Plus size={15} />
                    </Button>
                    <HardDrive size={13} />
                  </div>
                </div>
                <CollapsibleContent className="sidebar-folder-nav">
                  {nav("local", Archive, data.stats.saved)}
                  {data.folders.map((f) => (
                    <ContextMenu key={f}>
                      <ContextMenuTrigger asChild>
                        <Button
                          variant="ghost"
                          className={`nav-item folder-item ${query.folder === f && page === "mail" ? "active" : ""}`}
                          title={f}
                          onClick={() => navigate("local", "", f)}
                          data-mail-drop-kind="local-folder"
                          data-mail-drop-folder={f}
                          data-mail-drop-label={f}
                        >
                          <Folder size={16} />
                          <span>{f}</span>
                        </Button>
                      </ContextMenuTrigger>
                      <ContextMenuContent>
                        <ContextMenuItem
                          onSelect={() => {
                            setRenameFolder(f);
                            setRenameValue(f);
                          }}
                        >
                          <PenLine />
                          {t("app.rename")}
                        </ContextMenuItem>
                        <ContextMenuItem
                          variant="destructive"
                          onSelect={() => void deleteLocalFolder(f)}
                        >
                          <Trash2 />
                          {t("mail.folder.deleteFolder")}
                        </ContextMenuItem>
                      </ContextMenuContent>
                    </ContextMenu>
                  ))}
                  {nav("trash", Trash2)}
                  {folderInputOpen && (
                    <>
                      <div className="sidebar-folder-create">
                        <Input
                          ref={folderNameInput}
                          autoFocus
                          aria-label={t("archive.localFolderName")}
                          aria-invalid={!!folderError}
                          aria-describedby={
                            folderError ? "local-folder-name-error" : undefined
                          }
                          placeholder={t("archive.localFolderName")}
                          value={folderValue}
                          maxLength={120}
                          disabled={creatingFolder}
                          onChange={(event) => {
                            setFolderValue(event.target.value);
                            setFolderError("");
                          }}
                          onBlur={() => {
                            if (skipFolderBlur.current) {
                              skipFolderBlur.current = false;
                              return;
                            }
                            void createLocalFolder();
                          }}
                          onKeyDown={(event) => {
                            if (event.key === "Enter") {
                              event.preventDefault();
                              void createLocalFolder(true);
                            } else if (event.key === "Escape") {
                              event.preventDefault();
                              skipFolderBlur.current = true;
                              setFolderInputOpen(false);
                              setFolderValue("");
                              setFolderError("");
                              folderCreateTrigger.current?.focus();
                            }
                          }}
                        />
                      </div>
                      {folderError && (
                        <p
                          id="local-folder-name-error"
                          role="alert"
                          className="folder-name-error sidebar-folder-error"
                        >
                          {folderError}
                        </p>
                      )}
                    </>
                  )}
                </CollapsibleContent>
              </Collapsible>
              <Collapsible
                open={sidebarSections.tags}
                onOpenChange={(open) =>
                  setSidebarSections((current) => ({
                    ...current,
                    tags: open,
                  }))
                }
              >
                <div className="nav-section-heading">
                  <CollapsibleTrigger asChild>
                    <Button
                      variant="ghost"
                      className="sidebar-section-trigger"
                      aria-label={t("app.tags")}
                    >
                      <ChevronRight
                        size={13}
                        className={sidebarSections.tags ? "rotate-90" : ""}
                      />
                      <span>{t("app.tags")}</span>
                    </Button>
                  </CollapsibleTrigger>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    title={t("app.newTag")}
                    aria-label={t("app.newTag")}
                    onClick={() =>
                      setTagNameDialog({
                        mode: "create",
                        current: "",
                        value: "",
                      })
                    }
                  >
                    <Plus size={15} />
                  </Button>
                </div>
                <CollapsibleContent className="sidebar-tag-nav">
                  {(data.tags || []).map((tag) => (
                    <ContextMenu key={tag}>
                      <ContextMenuTrigger asChild>
                        <Button
                          variant="ghost"
                          className={`nav-item folder-item tag-item ${query.tag === tag && page === "mail" ? "active" : ""}`}
                          title={tag}
                          onClick={() =>
                            navigate("all", "", "", "", false, "", tag)
                          }
                          data-mail-drop-kind="tag"
                          data-mail-drop-tag={tag}
                          data-mail-drop-label={tag}
                        >
                          <span
                            className={`tag-dot ${tagColorClass(tag)}`}
                            aria-hidden="true"
                          />
                          <span>{tag}</span>
                        </Button>
                      </ContextMenuTrigger>
                      <ContextMenuContent>
                        <ContextMenuItem
                          onSelect={() =>
                            setTagNameDialog({
                              mode: "rename",
                              current: tag,
                              value: tag,
                            })
                          }
                        >
                          <PenLine />
                          {t("reader.renameTag")}
                        </ContextMenuItem>
                        <ContextMenuItem
                          variant="destructive"
                          onSelect={() => void deleteTag(tag)}
                        >
                          <Trash2 />
                          {t("mail.tag.delete")}
                        </ContextMenuItem>
                      </ContextMenuContent>
                    </ContextMenu>
                  ))}
                  {!(data.tags || []).length && (
                    <Button
                      variant="ghost"
                      className="sidebar-tag-empty"
                      onClick={() =>
                        setTagNameDialog({
                          mode: "create",
                          current: "",
                          value: "",
                        })
                      }
                    >
                      <Plus size={14} />
                      {t("app.createFirstTag")}
                    </Button>
                  )}
                </CollapsibleContent>
              </Collapsible>
            </SidebarContent>
            <SidebarFooter className="mail-sidebar-footer">
              {syncVisible &&
                (syncProgress.active || syncProgress.folders > 0) && (
                <div
                  key={syncProgress.round}
                  className="sync-overlay sidebar-activity"
                  role="status"
                  aria-live="polite"
                >
                  <div className="sync-overlay-track">
                    <div
                      className="sync-overlay-fill"
                      style={{
                        width: `${
                          !syncProgress.active
                            ? 100
                            : !syncProgress.totals_pending &&
                                syncProgress.all_server_total > 0 &&
                                syncProgress.all_local_total <
                                  syncProgress.all_server_total
                              ? Math.min(
                                  99,
                                  Math.max(
                                    4,
                                    Math.round(
                                      (syncProgress.all_local_total /
                                        syncProgress.all_server_total) *
                                        100,
                                    ),
                                  ),
                                )
                              : syncProgress.folders > 0
                                ? Math.min(
                                    99,
                                    Math.max(
                                      5,
                                      Math.round(
                                        ((Math.max(0, syncProgress.index - 1) +
                                          (syncProgress.server_total > 0
                                            ? Math.min(
                                                1,
                                                syncProgress.local_total /
                                                  syncProgress.server_total,
                                              )
                                            : 0)) /
                                          Math.max(1, syncProgress.folders)) *
                                          100,
                                      ),
                                    ),
                                  )
                                : 12
                        }%`,
                      }}
                    />
                  </div>
                  <div className="sync-overlay-text">
                    <span
                      className="sync-overlay-title"
                      title={syncProgress.folder}
                    >
                      {t("app.syncingMessages")}
                      {syncProgress.folder ? ` · ${syncProgress.folder}` : ""}
                    </span>
                    {syncProgress.folders > 0 && (
                      <span>
                        {syncProgress.index} / {syncProgress.folders}
                      </span>
                    )}
                  </div>
                  {(syncProgress.server_total > 0 ||
                    syncProgress.all_server_total > 0 ||
                    syncProgress.totals_pending) && (
                    <div
                      className="sync-overlay-totals"
                      title={
                        syncProgress.all_server_total > 0
                          ? t("app.syncTotals", {
                              value0:
                                syncProgress.all_local_total.toLocaleString(),
                              value1:
                                syncProgress.all_server_total.toLocaleString(),
                            })
                          : syncProgress.server_total > 0
                            ? t("app.syncTotals", {
                                value0:
                                  syncProgress.local_total.toLocaleString(),
                                value1:
                                  syncProgress.server_total.toLocaleString(),
                              })
                            : t("app.syncTotalsPending")
                      }
                    >
                      {syncProgress.all_server_total > 0
                        ? t("app.syncTotals", {
                            value0:
                              syncProgress.all_local_total.toLocaleString(),
                            value1:
                              syncProgress.all_server_total.toLocaleString(),
                          })
                        : syncProgress.server_total > 0
                          ? t("app.syncTotals", {
                              value0:
                                syncProgress.local_total.toLocaleString(),
                              value1:
                                syncProgress.server_total.toLocaleString(),
                            })
                          : t("app.syncTotalsPending")}
                    </div>
                  )}
                </div>
              )}
              <div className="sidebar-bottom">
                {showWorkbench && (
                  <Button
                    variant="ghost"
                    className={`nav-item ${page === "workbench" ? "active" : ""}`}
                    aria-current={page === "workbench" ? "page" : undefined}
                    onClick={() => setPage("workbench")}
                  >
                    <CalendarDays size={17} />
                    <span>{t("app.workbench")}</span>
                  </Button>
                )}
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "contacts" ? "active" : ""}`}
                  onClick={() => {
                    setContactSeed(null);
                    setPage("contacts");
                  }}
                >
                  <UsersRound size={17} />
                  <span>{t("app.contacts")}</span>
                </Button>
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "rules" ? "active" : ""}`}
                  onClick={() => setPage("rules")}
                >
                  <SlidersHorizontal size={17} />
                  <span>{t("rules.editor.mailRules")}</span>
                  {data.rules.length > 0 && <small>{data.rules.length}</small>}
                </Button>
                <Button
                  variant="ghost"
                  className={`nav-item ${page === "settings" ? "active" : ""}`}
                  onClick={() => setPage("settings")}
                >
                  <Settings size={17} />
                  <span>{t("common.settingsAccounts")}</span>
                </Button>
              </div>
            </SidebarFooter>
          </Sidebar>
        }
      >
        <SidebarInset
          className={`main-area ${page === "mail" ? "mail-layout" : ""}`}
        >
          {page === "contacts" ? (
            <ContactsPanel
              initial={contactSeed}
              onCompose={(address) => {
                const account = data.accounts.find((a) => a.enabled);
                if (!account) {
                  setAccountDialog(true);
                  return;
                }
                setDraft({
                  ...newDraft(account.id),
                  to: formatAddress(address),
                });
              }}
              onComposeGroup={(to) => {
                const account = data.accounts.find((a) => a.enabled);
                if (!account) {
                  setAccountDialog(true);
                  return;
                }
                setDraft({
                  ...newDraft(account.id),
                  to,
                });
              }}
            />
          ) : page === "workbench" ? (
            <section className="workspace-panel workbench-workspace">
              <div className="panel-heading">
                <div className="page-title-row">
                  <SidebarTrigger
                    title={t("app.toggleSidebar")}
                    aria-label={t("app.toggleSidebar")}
                  />
                  <h1>{t("app.workbench")}</h1>
                </div>
              </div>
              <Workbench
                seed={workSeed}
                onSeedConsumed={() => setWorkSeed(undefined)}
                openMail={(id) => void openWorkMail(id)}
                writeMail={(subject, body) => {
                  if (draft) return;
                  const account =
                    data.accounts.find(
                      (account) =>
                        account.id === query.accountId && account.enabled,
                    ) ??
                    data.accounts.find((account) => account.enabled) ??
                    data.accounts[0];
                  if (!account) {
                    setAccountDialog(true);
                    return;
                  }
                  setDraft({ ...newDraft(account.id), subject, body });
                }}
              />
            </section>
          ) : page === "bulk" ? (
            <BulkComposePanel
              accounts={data.accounts}
              defaultAccountId={query.accountId}
              composeDefaults={composeDefaults}
              englishQuoteHeader={englishQuoteHeader}
              onSent={() => void refresh()}
              onOpenAccountDialog={() => setAccountDialog(true)}
            />
          ) : page === "outbox" ? (
            <OutboxPanel onDraft={setDraft} />
          ) : page === "rules" ? (
            <RulesPanel
              data={data}
              onChange={() => void refresh()}
              onRulesSaved={(nextRules) => {
                const updated = { ...dataRef.current, rules: nextRules };
                dataRef.current = updated;
                setData((prev) => ({ ...prev, rules: nextRules }));
                for (const [k, cached] of pageCacheRef.current.entries()) {
                  pageCacheRef.current.set(k, { ...cached, rules: nextRules });
                }
              }}
              onShowTasks={() => {
                setSettingsSection("tasks");
                setPage("settings");
              }}
              onOpenMail={(id) => void openWorkMail(id)}
            />
          ) : page === "settings" || page === "storage" ? (
            <section className="workspace-panel settings-workspace">
              <div className="panel-heading">
                <div className="page-title-row">
                  <SidebarTrigger
                    title={t("app.toggleSidebar")}
                    aria-label={t("app.toggleSidebar")}
                  />
                  <h1>{t("common.settingsAccounts")}</h1>
                </div>
              </div>
              <Separator className="settings-heading-divider" />
              <SettingsLayout
                value={settingsSection}
                onValueChange={setSettingsSection}
                accountCount={data.accounts.length}
                accounts={
                  <>
                    <div className="settings-section-heading">
                      <h2>{t("account.emailAccounts")}</h2>
                      {!!data.accounts.length && (
                        <Button
                          disabled={publicPreview}
                          onClick={() => setAccountDialog(true)}
                        >
                          <Plus data-icon="inline-start" />
                          {t("account.addAccount")}
                        </Button>
                      )}
                    </div>
                    <div className="settings-accounts">
                      {displayedAccounts.map((a, index) => {
                        const canReorder = displayedAccounts.length > 1;
                        const dragging =
                          accountDrag?.scope === "settings" &&
                          accountDrag.sourceId === a.id;
                        return (
                          <Card
                            className={`settings-account-card ${canReorder ? "has-drag-handle" : ""}`}
                            key={a.id}
                            data-account-drag-id={a.id}
                            data-drag-ghost={dragging ? "true" : undefined}
                          >
                            {canReorder && (
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon-xs"
                                className="account-drag-handle"
                                title={t("app.dragReorder", {
                                  value0: a.name,
                                })}
                                aria-label={t("app.dragReorder", {
                                  value0: a.name,
                                })}
                                onPointerDown={(event) =>
                                  beginAccountDrag(event, "settings", a.id)
                                }
                              >
                                <GripVertical size={15} />
                              </Button>
                            )}
                            <MailProviderIcon provider={a.provider} />
                            <div className="settings-account-details">
                              <h3>
                                {a.name}
                                <Badge variant="secondary">
                                  {a.protocol.toUpperCase()}
                                </Badge>
                              </h3>
                              <p title={a.email}>{a.email}</p>
                              <small
                                className={`tabular-nums ${a.error ? "account-check-error" : ""}`}
                              >
                                {a.error && (
                                  <AlertCircle aria-hidden="true" size={14} />
                                )}
                                {a.error ||
                                  (!a.enabled
                                    ? t("account.paused")
                                    : a.lastSync
                                      ? t("mail.sync.lastChecked", {
                                          value0: new Date(
                                            a.lastSync,
                                          ).toLocaleString(dateLocale()),
                                        })
                                      : t("account.connectedWaitingFirstMail"))}
                                {a.error && (
                                  <Button
                                    type="button"
                                    variant="link"
                                    size="xs"
                                    className="h-auto px-1 py-0 text-xs"
                                    onClick={() => setSettingsSection("tasks")}
                                  >
                                    {t("app.resolve")}
                                  </Button>
                                )}
                              </small>
                            </div>
                            <div className="settings-account-policy">
                              <span>{t("archive.defaultStorage")}</span>
                              <strong>
                                {a.saveLocally === false
                                  ? t("archive.retention.readOnline")
                                  : t("app.saveLocally")}
                              </strong>
                            </div>
                            <div className="settings-account-actions">
                              <Button
                                variant="outline"
                                size="sm"
                                title={t("account.editAccountSettings")}
                                aria-label={t("settings.editAccount", {
                                  value0: a.name,
                                })}
                                onClick={() => {
                                  setEditingAccount(a);
                                  setAccountDialog(true);
                                }}
                              >
                                <PenLine data-icon="inline-start" />
                                <span>{t("app.editSettings")}</span>
                              </Button>
                              <DropdownMenu>
                                <DropdownMenuTrigger asChild>
                                  <Button
                                    variant="ghost"
                                    size="icon-sm"
                                    title={t("account.actions")}
                                    data-reveal-row-action=""
                                    aria-label={t("app.actions", {
                                      value0: a.name,
                                    })}
                                  >
                                    <MoreHorizontal size={18} />
                                  </Button>
                                </DropdownMenuTrigger>
                                <DropdownMenuContent align="end">
                                  <DropdownMenuGroup>
                                    {canReorder && index > 0 && (
                                      <DropdownMenuItem
                                        onClick={() => {
                                          const nextIds = moveAccountId(
                                            data.accounts,
                                            a.id,
                                            -1,
                                          );
                                          if (nextIds)
                                            void reorderAccounts(nextIds);
                                        }}
                                      >
                                        {t("mail.list.move")}
                                      </DropdownMenuItem>
                                    )}
                                    {canReorder &&
                                      index < data.accounts.length - 1 && (
                                        <DropdownMenuItem
                                          onClick={() => {
                                            const nextIds = moveAccountId(
                                              data.accounts,
                                              a.id,
                                              1,
                                            );
                                            if (nextIds)
                                              void reorderAccounts(nextIds);
                                          }}
                                        >
                                          {t("mail.list.moveDown")}
                                        </DropdownMenuItem>
                                      )}
                                    {canReorder && <DropdownMenuSeparator />}
                                    <DropdownMenuItem
                                      onClick={() => {
                                        setRetentionIntro(false);
                                        setRetentionAccount(a);
                                      }}
                                    >
                                      {a.protocol === "imap"
                                        ? t("mail.folder.retentionScope")
                                        : t("archive.localStorageSettings")}
                                    </DropdownMenuItem>
                                    {a.protocol === "imap" && (
                                      <DropdownMenuItem
                                        onClick={() => setMappingAccount(a)}
                                      >
                                        {t("mail.folder.specialFolders")}
                                      </DropdownMenuItem>
                                    )}
                                    <DropdownMenuItem
                                      onClick={() => void toggleAccount(a)}
                                    >
                                      {a.enabled
                                        ? t("mail.sync.pauseMailChecks")
                                        : t("mail.sync.enableMailChecks")}
                                    </DropdownMenuItem>
                                    <DropdownMenuSeparator />
                                    <DropdownMenuItem
                                      variant="destructive"
                                      onClick={() => setRemovingAccount(a)}
                                    >
                                      {t("mail.list.removeAccount")}
                                    </DropdownMenuItem>
                                  </DropdownMenuGroup>
                                </DropdownMenuContent>
                              </DropdownMenu>
                            </div>
                          </Card>
                        );
                      })}
                    </div>
                    {!data.accounts.length && (
                      <Empty>
                        <EmptyHeader>
                          <EmptyMedia variant="icon">
                            <MailIcon />
                          </EmptyMedia>
                          <EmptyTitle>
                            {t("mail.folder.startConnectingMailbox")}
                          </EmptyTitle>
                          <EmptyDescription>
                            {t("mail.folder.supportedProviders")}
                          </EmptyDescription>
                        </EmptyHeader>
                        <EmptyContent>
                          <Button
                            disabled={publicPreview}
                            onClick={() => setAccountDialog(true)}
                          >
                            <Plus data-icon="inline-start" />
                            {t("account.addAccount")}
                          </Button>
                        </EmptyContent>
                      </Empty>
                    )}
                  </>
                }
                archive={
                  <>
                    <div className="settings-section-heading">
                      <h2>{t("archive.localArchive")}</h2>
                    </div>
                    <Card className="storage-card">
                      <div className="storage-card-header">
                        <span>
                          <ShieldCheck size={20} />
                        </span>
                        <div>
                          <h3>{t("app.completeOriginals")}</h3>
                          <p>{t("archive.removingAccountKeepsArchived")}</p>
                        </div>
                      </div>
                      <div className="storage-metrics">
                        <div>
                          <strong>
                            {data.stats.saved}
                            <small>
                              {t("archive.retention.messagesStorage")}
                            </small>
                          </strong>
                          <span>{t("archive.fullLocalArchives")}</span>
                        </div>
                        <div>
                          <ArchiveSizeMetric bytes={data.stats.bytes} />
                          <span>{t("reader.originalMessageSize")}</span>
                        </div>
                        <div>
                          <ArchiveSizeMetric
                            bytes={data.stats.indexBytes ?? 0}
                          />
                          <span>{t("app.builtIndexSize")}</span>
                        </div>
                      </div>
                      <ArchiveIntegrity>
                        <Button variant="outline" onClick={() => void backup()}>
                          <ArrowDownToLine size={15} />
                          {t("archive.backArchives")}
                        </Button>
                        <Button
                          variant="outline"
                          onClick={() => void backup(true)}
                        >
                          <Archive size={15} />
                          {t("archive.restoreBackup")}
                        </Button>
                        <EmlImports
                          accounts={data.accounts}
                          folders={data.folders}
                          onChanged={refresh}
                          onView={(accountId, folder) =>
                            navigate("local", accountId, folder)
                          }
                        />
                      </ArchiveIntegrity>
                      <ArchiveLocation
                        initialPath={data.dataDir}
                        onChanged={() => void refresh()}
                      />
                      <Separator className="archive-danger-separator" />
                      <div className="archive-danger-zone">
                        <div>
                          <h3>{t("archive.deletion")}</h3>
                          <p>{t("archive.removeCompleteOriginalsLocal")}</p>
                        </div>
                        <DeleteArchiveDialog
                          onDeleted={() => {
                            setSelected("");
                            setDetail(null);
                            void refresh();
                          }}
                        />
                      </div>
                    </Card>
                    <ArchiveTier onChanged={() => void refresh()} />
                  </>
                }
                preferences={
                  <>
                    <div className="settings-section-heading">
                      <h2>{t("app.preferences")}</h2>
                    </div>
                    <div className="settings-preferences-grid">
                      <AppearanceSettings theme={theme} />
                      <LanguageSettings />
                      <WorkspaceSettings
                        visible={showWorkbench}
                        ready={workbenchPreferenceReady}
                        saving={savingWorkbenchPreference}
                        onVisibilityChange={(visible) =>
                          void changeWorkbenchVisibility(visible)
                        }
                      />
                      <MailTabSettings
                        enabled={mailTabsEnabled}
                        disabled={
                          !workbenchPreferenceReady || savingMailTabsPreference
                        }
                        onChange={(enabled) =>
                          void changeMailTabsEnabled(enabled)
                        }
                      />
                      <AiPreference preference={aiPreference} />
                      <StorageTools testMailId={selected} />
                      <ReadingCacheSettings />
                      <NetworkProxySettings />
                      <FileAssociations />
                    </div>
                  </>
                }
                composing={
                  <>
                    <div className="settings-section-heading">
                      <h2>{t("reader.readingComposing")}</h2>
                    </div>
                    <ComposeDefaultsSettings
                      value={composeDefaults}
                      ready={workbenchPreferenceReady}
                      saving={savingComposeDefaults}
                      onChange={(next) => void changeComposeDefaults(next)}
                    />
                    <ComposeQuoteSettings
                      englishQuoteHeader={englishQuoteHeader}
                      ready={workbenchPreferenceReady}
                      saving={savingQuotePreference}
                      onChange={(enabled) =>
                        void changeEnglishQuoteHeader(enabled)
                      }
                    />
                    <OpenPgpSettings accounts={data.accounts} />
                    <MailSignatures accounts={data.accounts} />
                    {aiPreference.enabled && <MailTranslationSettings />}
                  </>
                }
                tasks={
                  <TaskPanelExpansionContext.Provider
                    value={taskPanelExpansion.current}
                  >
                    <div className="settings-section-heading">
                      <h2>{t("app.backgroundTasks")}</h2>
                    </div>
                    <SyncFailuresPanel
                      defaultCollapsed
                      onResolved={() => void refresh()}
                    />
                    <ArchiveJobsPanel defaultCollapsed />
                    <EmlImports
                      taskPanel
                      rememberExpansion
                      accounts={data.accounts}
                      folders={data.folders}
                      onChanged={refresh}
                      onView={(accountId, folder) =>
                        navigate("local", accountId, folder)
                      }
                    />
                    <div className="flex flex-col gap-6">
                      <ServerOperations defaultCollapsed />
                      <FolderHealthPanel defaultCollapsed />
                      <DirectoryOperationsPanel defaultCollapsed />
                    </div>
                    <TaskPanelCollapsible remember="activity">
                      <Card>
                        <TaskPanelHeader
                          title={t("app.recentActivity")}
                          description={t("compose.recentMailChecksSends")}
                          onRefresh={refresh}
                        />
                        <CollapsibleContent asChild>
                          <CardContent className="activity-list">
                            <TaskDataTable
                              label={t("app.recentActivity")}
                              fields={["time", "account", "activity"]}
                              empty={t("app.noRecentActivity")}
                              rows={data.logs.map((log, index) => {
                                const [, time, message] =
                                  /^(\d{2}-\d{2} \d{2}:\d{2})\s+([\s\S]+)$/.exec(
                                    log,
                                  ) ?? ["", "", log];
                                const [, account, activity] =
                                  /^([^\s@<>]+@[^\s@<>]+\.[^\s@<>]+)\s+([\s\S]+)$/.exec(
                                    message,
                                  ) ?? ["", "", message];
                                return {
                                  id: String(index),
                                  time: time && <TaskCellText text={time} />,
                                  account: account && (
                                    <TaskCellText text={account} />
                                  ),
                                  activity: (
                                    <TaskCellText
                                      text={
                                        activity.startsWith("收件诊断：")
                                          ? activity.endsWith("；成功")
                                            ? t("mail.sync.mailCompleted")
                                            : activity.endsWith("；失败")
                                              ? t("mail.sync.mailNotComplete")
                                              : t("mail.sync.checkingMail")
                                          : /^(?:收件箱收取|收取|目录收取|文件夹收取)失败：/.test(
                                                activity,
                                              )
                                            ? t("mail.sync.mailNotComplete")
                                            : activity
                                      }
                                      detail={log}
                                    />
                                  ),
                                };
                              })}
                            />
                          </CardContent>
                        </CollapsibleContent>
                      </Card>
                    </TaskPanelCollapsible>
                  </TaskPanelExpansionContext.Provider>
                }
                about={
                  <>
                    <div className="settings-section-heading">
                      <h2>{t("app.aboutAnser")}</h2>
                    </div>
                    <Card>
                      <CardHeader>
                        <CardTitle>{t("app.name")}</CardTitle>
                        <CardDescription>
                          {t("mail.sync.backgroundSyncScope")}
                        </CardDescription>
                        <CardAction>
                          <Badge variant="secondary" className="tabular-nums">
                            v{appVersion}
                          </Badge>
                        </CardAction>
                      </CardHeader>
                      <CardContent>
                        <p className="text-sm text-muted-foreground">
                          {t("account.checksContinueClosingWindow")}
                        </p>
                      </CardContent>
                    </Card>
                    <DiagnosticLogsCard />
                    {import.meta.env.DEV && (
                      <Button
                        variant="ghost"
                        className="text-link self-start"
                        onClick={demoMode}
                      >
                        {demo
                          ? t("app.exitDemo")
                          : t("mail.folder.sampleMailbox")}
                        <ArrowRight data-icon="inline-end" />
                      </Button>
                    )}
                  </>
                }
              />
            </section>
          ) : page === "drafts" ? (
            <section className="workspace-panel">
              <div className="panel-heading">
                <div className="page-title-row">
                  <SidebarTrigger
                    title={t("app.toggleSidebar")}
                    aria-label={t("app.toggleSidebar")}
                  />
                  <h1>{t("mail.folder.drafts")}</h1>
                </div>
                {drafts.length > 0 && (
                  <div className="flex items-center gap-2">
                    <Button
                      variant="outline"
                      className="border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive"
                      disabled={clearingDrafts || !!draft}
                      onClick={() => void clearDrafts()}
                    >
                      <Trash2 data-icon="inline-start" />
                      {clearingDrafts
                        ? t("common.clearing")
                        : t("compose.draft.clear")}
                    </Button>
                    <Button disabled={clearingDrafts} onClick={() => compose()}>
                      <SquarePen data-icon="inline-start" />
                      {t("compose.compose")}
                    </Button>
                  </div>
                )}
              </div>
              {drafts.length ? (
                drafts.map((d) => (
                  <article className="draft-card" key={d.id}>
                    <Button
                      variant="ghost"
                      disabled={clearingDrafts}
                      onClick={() => {
                        if (!clearingDraftsNow.current) {
                          const upgraded =
                            !d.format ||
                            (d.format === "plain" && d.replyAnchorId)
                              ? {
                                  ...d,
                                  format: "rich" as const,
                                  html:
                                    d.html ||
                                    (d.body ? textToHtml(d.body) : ""),
                                }
                              : d;
                          setDraft(upgraded);
                        }
                      }}
                    >
                      <h3>{d.subject || t("outbox.noSubject")}</h3>
                      <p>
                        {t("common.to")}
                        {d.to || t("app.notEntered")}
                      </p>
                      <small>
                        {d.body.slice(0, 120) || t("compose.emptyDraft")}
                      </small>
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive"
                      title={t("compose.deleteDraft")}
                      aria-label={t("compose.deleteDraft")}
                      disabled={clearingDrafts}
                      onClick={async () => {
                        if (clearingDraftsNow.current) return;
                        if (
                          await askConfirmation({
                            title: t("compose.draft.confirmDelete"),
                            description: t(
                              "compose.draftUnableRecoveredDeletion",
                            ),
                            action: t("compose.deleteDraft"),
                            destructive: true,
                          })
                        )
                          void call("delete_draft", { id: d.id })
                            .then(showDrafts)
                            .catch((e) => toast.error(String(e)));
                      }}
                    >
                      <Trash2 size={16} />
                    </Button>
                  </article>
                ))
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <FileText />
                    </EmptyMedia>
                    <EmptyTitle>{t("compose.noDraftsYet")}</EmptyTitle>
                    <EmptyDescription>
                      {t("compose.draftsSavedLocallyContinue")}
                    </EmptyDescription>
                  </EmptyHeader>
                  <EmptyContent>
                    <Button disabled={clearingDrafts} onClick={() => compose()}>
                      <SquarePen data-icon="inline-start" />
                      {t("compose.compose")}
                    </Button>
                  </EmptyContent>
                </Empty>
              )}
            </section>
          ) : (
            <MailLayout
              expanded={readerExpanded}
              single={
                isNarrowSinglePane
                  ? selected
                    ? "reader"
                    : "list"
                  : undefined
              }
              onBack={() => setSelected("")}
              list={
                <section className="message-list">
                  <div className="list-heading">
                    <div>
                      <SidebarTrigger
                        title={t("app.toggleSidebar")}
                        aria-label={t("app.toggleSidebar")}
                      />
                      <span className="list-heading-text inline-flex min-w-0 items-baseline gap-2">
                        <h1 title={title}>{title}</h1>
                        <span className="shrink-0 tabular-nums">
                          {data.totalPending
                            ? t("mail.list.counting")
                            : grouped
                            ? data.matched === 1
                              ? t("mail.list.conversation")
                              : t("mail.list.conversationCount", {
                                  value0: data.matched,
                                })
                            : data.matched === 1
                              ? t("app.message")
                              : t("mail.list.messageCount", {
                                  value0: data.matched,
                                })}
                        </span>
                      </span>
                    </div>
                    <div className="list-heading-actions">
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            variant={query.unreadOnly ? "default" : "ghost"}
                            size="icon-sm"
                            className={`unread-filter-pill ${query.unreadOnly ? "is-active" : ""}`}
                            aria-pressed={Boolean(query.unreadOnly)}
                            aria-label={
                              query.unreadOnly
                                ? t("app.showAllMessages")
                                : t("app.filterUnread")
                            }
                            onClick={() =>
                              setQuery((q) => ({
                                ...q,
                                unreadOnly: !q.unreadOnly,
                              }))
                            }
                          >
                            <ListFilter size={15} />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>
                          {query.unreadOnly
                            ? t("app.showAllMessages")
                            : t("app.filterUnread")}{" "}
                          · {mailShortcutKeys.toggleUnreadFilter}
                        </TooltipContent>
                      </Tooltip>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-busy={syncingAll || undefined}
                            aria-keyshortcuts="Meta+Shift+N Control+Shift+N"
                            disabled={!data.accounts.length}
                            title={
                              syncingAll
                                ? t("mail.sync.stopAll")
                                : t("mail.sync.allFolders")
                            }
                            onClick={() =>
                              syncingAll ? stopSyncAll() : void syncAll()
                            }
                          >
                            {syncingAll ? (
                              <Square size={14} />
                            ) : (
                              <RefreshCw size={15} />
                            )}
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>
                          {syncingAll
                            ? t("mail.sync.stopAll")
                            : `${t("mail.sync.allFolders")} · ${mailShortcutKeys.syncAll}`}
                        </TooltipContent>
                      </Tooltip>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        disabled={clearingDrafts}
                        title={`${t("compose.compose")} · ${mailShortcutKeys.compose}`}
                        aria-label={t("compose.compose")}
                        onClick={() => compose()}
                      >
                        <SquarePen size={15} />
                      </Button>
                    </div>
                  </div>
                  {!query.remoteFolderTree &&
                    remoteFolder(query.accountId, query.remoteFolder || "")
                      ?.syncError && (
                      <Alert className="mx-4 w-auto">
                        <AlertCircle />
                        <AlertTitle>
                          {t("mail.folder.sourceQuarantined")}
                        </AlertTitle>
                        <AlertDescription>
                          {t("archive.serverReturnedInconsistentResponses")}
                        </AlertDescription>
                      </Alert>
                    )}
                  <div className="mail-search-row">
                    <InputGroup className="search-box">
                      <InputGroupAddon>
                        <Search />
                      </InputGroupAddon>
                      <InputGroupInput
                        ref={searchRef}
                        value={search}
                        onChange={(e) => {
                          perfInputAt.current = performance.now();
                          setSearch(e.target.value);
                        }}
                        placeholder={t("app.searchMailScope")}
                        aria-label={t("app.searchMail")}
                      />
                      <InputGroupAddon align="inline-end">
                        {search ? (
                          <InputGroupButton
                            size="icon-sm"
                            aria-label={t("common.clearSearch")}
                            title={t("common.clearSearch")}
                            onClick={() => {
                              setSearch("");
                              searchRef.current?.focus();
                            }}
                          >
                            <X />
                          </InputGroupButton>
                        ) : (
                          <kbd>{mailShortcutKeys.searchMailbox}</kbd>
                        )}
                      </InputGroupAddon>
                    </InputGroup>
                    <MailFilters
                      query={query}
                      open={filterOpen}
                      onOpenChange={setFilterOpen}
                      excludeSentAvailable={
                        query.view !== "sent" && !query.remoteFolder
                      }
                      onChange={(filters) =>
                        setQuery((q) => ({ ...q, ...filters, limit: 200 }))
                      }
                    />
                  </div>
                  <div className="search-scope">
                    <span>
                      {activeAccount?.name || t("common.accounts")} ·{" "}
                      {query.excludeSent !== false &&
                      query.view !== "sent" &&
                      !query.remoteFolder
                        ? t("app.sentMessagesExcluded")
                        : t("app.sentMessagesIncluded")}
                    </span>
                    {query.search &&
                      (!query.searchField || query.searchField === "body") && (
                        <>
                          <Tooltip>
                            <TooltipTrigger asChild>
                              <Button
                                variant="ghost"
                                size="sm"
                                aria-label={t("app.locallyAvailableBodies")}
                              >
                                <Info data-icon="inline-start" />
                                {t("app.locallyAvailableBodies")}
                              </Button>
                            </TooltipTrigger>
                            <TooltipContent className="max-w-72">
                              <p>
                                {t("app.locallyAvailableBodiesSearched")}{" "}
                                {data.bodyCoverage.known}
                                {t("app.messagesIncomplete")}{" "}
                                {data.bodyCoverage.unknown}{" "}
                                {t("archive.messagesSaveCompleteMessages")}
                              </p>
                            </TooltipContent>
                          </Tooltip>
                        </>
                      )}
                  </div>
                  {checked.length === 0 ? (
                    <div className="list-filters">
                      <ToggleGroup
                        type="single"
                        className="mail-filter-segmented"
                        aria-label={t("reader.readStatusFilter")}
                        value={query.unreadOnly ? "unread" : "all"}
                        onValueChange={(value) => {
                          if (!value) return;
                          setQuery((q) => ({
                            ...q,
                            unreadOnly: value === "unread",
                          }));
                        }}
                      >
                        <ToggleGroupItem value="all">
                          {t("common.all")}
                        </ToggleGroupItem>
                        <ToggleGroupItem value="unread">
                          {t("reader.unread")}
                        </ToggleGroupItem>
                      </ToggleGroup>
                      <DropdownMenu>
                        <DropdownMenuTrigger asChild>
                          <Button
                            variant="ghost"
                            size="sm"
                            aria-label={t("app.messageDisplayMode")}
                          >
                            {grouped ? (
                              <MessagesSquare data-icon="inline-start" />
                            ) : (
                              <List data-icon="inline-start" />
                            )}
                            {grouped
                              ? t("mail.list.conversationTitle")
                              : t("app.individualMessages")}
                            <ChevronDown data-icon="inline-end" />
                          </Button>
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                          <DropdownMenuRadioGroup
                            value={query.listMode || "conversations"}
                            onValueChange={(value) => {
                              if (
                                value !== "conversations" &&
                                value !== "messages"
                              )
                                return;
                              setChecked([]);
                              readingNeighbors.current = null;
                              setQuery((q) => ({
                                ...q,
                                listMode: value,
                                limit: 200,
                              }));
                            }}
                          >
                            <DropdownMenuRadioItem value="conversations">
                              {t("mail.list.groupConversation")}
                            </DropdownMenuRadioItem>
                            <DropdownMenuRadioItem value="messages">
                              {t("app.individualMessages")}
                            </DropdownMenuRadioItem>
                          </DropdownMenuRadioGroup>
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </div>
                  ) : (
                    <div className="list-filters batch-toolbar">
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("mail.list.selectVisibleMessages")}
                        aria-label={t("mail.list.selectVisibleMessages")}
                        disabled={
                          loading || checked.length === data.messages.length
                        }
                        onClick={() =>
                          setChecked(data.messages.map((mail) => mail.id))
                        }
                      >
                        <ListChecks />
                      </Button>
                      <span role="status">
                        {t("mail.list.selected")}
                        {checked.length}
                        <span className="sr-only">
                          {" "}
                          {grouped
                            ? t("mail.list.conversations")
                            : t("app.messages")}
                        </span>
                      </span>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("reader.manageTags")}
                        aria-label={t("reader.manageTags")}
                        onClick={() =>
                          openTagManager(
                            checked,
                            grouped,
                            data.messages.filter((mail) =>
                              checked.includes(mail.id),
                            ),
                          )
                        }
                      >
                        <Tag size={15} />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("archive.saveCompleteMessageLocally")}
                        disabled={archiving}
                        onClick={() => void queueArchives(checked, grouped)}
                      >
                        <HardDriveDownload />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("common.markRead")}
                        onClick={() =>
                          void mutate(checked, "read", "true", grouped)
                        }
                      >
                        <CheckCheck size={15} />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("archive.moveLocalFolder")}
                        onClick={() => {
                          setMoveIds(checked);
                          setMoveThreads(grouped);
                          setMoveFolder("");
                        }}
                      >
                        <Folder size={15} />
                      </Button>
                      <Separator
                        orientation="vertical"
                        className="mx-0.5 self-center"
                      />
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t(
                          query.view === "trash"
                            ? "archive.restoreLocalMessage"
                            : "mail.folder.moveLocalTrash",
                        )}
                        className={
                          query.view === "trash"
                            ? ""
                            : "text-destructive hover:text-destructive"
                        }
                        onClick={() =>
                          void mutate(
                            checked,
                            "trash",
                            query.view === "trash" ? "false" : "true",
                            grouped,
                          )
                        }
                      >
                        {query.view === "trash" ? <Undo2 /> : <Trash2 />}
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        title={t("mail.list.clearSelection")}
                        aria-label={t("mail.list.clearSelection")}
                        onClick={() => setChecked([])}
                      >
                        <X />
                      </Button>
                    </div>
                  )}
                  <div
                    className="mail-rows"
                    ref={mailListScrollFade}
                    data-preview-lines={composeDefaults.previewLines}
                    style={
                      {
                        "--mail-preview-lines": String(
                          composeDefaults.previewLines,
                        ),
                      } as CSSProperties
                    }
                  >
                    {loading ? (
                      <MailListSkeleton />
                    ) : data.messages.length ? (
                      (visibleRowCap < data.messages.length
                        ? data.messages.slice(0, visibleRowCap)
                        : data.messages
                      ).map((m) => {
                        const selectedFolder = query.remoteFolder
                          ? remoteFolderByKey.get(
                              `${m.accountId}\0${query.remoteFolder}`,
                            )
                          : undefined;
                        const sourceFolder = remoteFolderByKey.get(
                          `${m.accountId}\0${m.sourceFolder}`,
                        );
                        const nonUnread =
                          query.view === "sent" ||
                          !!selectedFolder?.roles?.some(
                            (role) => role === "sent" || role === "drafts",
                          ) ||
                          !!sourceFolder?.roles?.some(
                            (role) => role === "sent" || role === "drafts",
                          ) ||
                          ((m.sourceFolder === "Sent" ||
                            m.sourceFolder === "Drafts") &&
                            !sourceFolder);
                        return (
                          <MailListRow
                            key={m.id}
                            mail={m}
                            selected={
                              selected === m.id ||
                              (grouped &&
                                !!m.conversationId &&
                                m.conversationId === activeConversationId)
                            }
                            checked={checkedSet.has(m.id)}
                            checkedCount={checked.length}
                            dragging={mailDragIdSet.has(m.id)}
                            grouped={grouped}
                            nonUnread={nonUnread}
                            accountColor={accountColorById.get(m.accountId) ?? 0}
                            archiving={archiving}
                            serverFolders={foldersByAccountId.get(m.accountId)}
                            formatListTime={formatListTime}
                            actionsRef={mailListRowActionsRef}
                          />
                        );
                      })
                    ) : (
                      <Empty className="list-empty">
                        <EmptyHeader>
                          <EmptyMedia variant="icon">
                            <Inbox />
                          </EmptyMedia>
                          <EmptyTitle>
                            {search
                              ? t("reader.noMessagesFound")
                              : data.accounts.length
                                ? t("reader.quiet")
                                : t("reader.inboxReady")}
                          </EmptyTitle>
                          <EmptyDescription>
                            {search
                              ? t("reader.differentKeywordsCurrentFilters")
                              : data.accounts.length
                                ? t("reader.clickRefreshAboveNew")
                                : t("mail.folder.messagesAppearConnectMailbox")}
                          </EmptyDescription>
                        </EmptyHeader>
                        {(search ||
                          query.unreadOnly ||
                          query.starredOnly ||
                          query.attachmentsOnly ||
                          query.searchField ||
                          query.tag ||
                          query.dateFrom ||
                          query.dateBefore ||
                          query.excludeSent === false) && (
                          <EmptyContent>
                            <div className="flex flex-wrap justify-center gap-2">
                              {search && (
                                <Button
                                  variant="outline"
                                  size="sm"
                                  onClick={() => setSearch("")}
                                >
                                  {t("common.clearSearch")}
                                </Button>
                              )}
                              <Button
                                variant="ghost"
                                size="sm"
                                onClick={() => setFilterOpen(true)}
                              >
                                {t("reader.reviewFilters")}
                              </Button>
                            </div>
                          </EmptyContent>
                        )}
                      </Empty>
                    )}
                    {data.nextCursor && (
                      <Button
                        variant="ghost"
                        className="load-more"
                        onClick={() => void loadNextPage()}
                        disabled={pageLoading}
                        aria-busy={pageLoading}
                      >
                        {pageLoading
                          ? t("common.loading")
                          : t("reader.loadMore", {
                              value0: data.messages.length,
                              value1: data.totalPending
                                ? "…"
                                : data.matched,
                            })}
                      </Button>
                    )}
                  </div>
                </section>
              }
            >
              <MailReaderTabs
                tabs={mailTabsEnabled ? mailTabs : []}
                value={selected}
                onSelect={selectReaderTab}
                onClose={closeReaderTabs}
              >
                {activeMail ? (
                  <>
                    {!!query.search &&
                      search === query.search &&
                      !loading &&
                      dataScope.current === queryScope(query) &&
                      !data.totalPending &&
                      data.matched === 0 && (
                        <Alert className="reader-search-notice" role="status">
                          <Info />
                          <AlertDescription>
                            {t("reader.previouslyOpenedMessageNot")}
                          </AlertDescription>
                        </Alert>
                      )}
                    <div className="reader-topbar reader-toolbar">
                      <div className="reader-toolbar-group">
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t("reader.previousMessage")}
                              aria-busy={navigationLoading}
                              disabled={
                                navigationLoading || !canNavigate("previous")
                              }
                              onClick={() => void navigateReading("previous")}
                            >
                              <ArrowLeft size={15} />
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {navigationLoading
                              ? t("reader.findingNeighboringMessages")
                              : t("reader.value", {
                                  value0: t("reader.previousMessage"),
                                  value1: "↑",
                                })}
                          </TooltipContent>
                        </Tooltip>
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t("reader.nextMessage")}
                              aria-busy={navigationLoading}
                              disabled={
                                navigationLoading || !canNavigate("next")
                              }
                              onClick={() => void navigateReading("next")}
                            >
                              <ArrowRight size={15} />
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {navigationLoading
                              ? t("reader.findingNeighboringMessages")
                              : t("reader.value", {
                                  value0: t("reader.nextMessage"),
                                  value1: "↓",
                                })}
                          </TooltipContent>
                          {navigationLoading && (
                            <span className="sr-only" role="status">
                              {t("reader.findingNeighboringMessages")}
                            </span>
                          )}
                        </Tooltip>
                        <span className="toolbar-divider" />
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          className={
                            activeMail.trashed ? "" : "hover:text-destructive"
                          }
                          title={
                            activeMail.trashed
                              ? t("archive.restoreLocalMessage")
                              : `${t("mail.folder.moveLocalTrash")} · ${mailShortcutKeys.delete}`
                          }
                          aria-label={
                            activeMail.trashed
                              ? t("archive.restoreLocalMessage")
                              : t("mail.folder.moveLocalTrash")
                          }
                          onClick={() =>
                            void mutate(
                              [activeMail.id],
                              "trash",
                              String(!activeMail.trashed),
                            )
                          }
                        >
                          {activeMail.trashed ? (
                            <Undo2 size={15} />
                          ) : (
                            <Trash2 size={15} />
                          )}
                        </Button>
                        {!isNonUnreadMail(activeMail) && (
                          <MailActionTooltip
                            action="read"
                            label={
                              activeMail.isRead
                                ? t("reader.action.markUnread")
                                : t("reader.markRead")
                            }
                          >
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              aria-label={
                                activeMail.isRead
                                  ? t("reader.action.markUnread")
                                  : t("reader.markRead")
                              }
                              aria-keyshortcuts="Meta+Shift+U Control+Shift+U"
                              onClick={() =>
                                void mutate(
                                  [activeMail.id],
                                  "read",
                                  String(!activeMail.isRead),
                                )
                              }
                            >
                              <MailOpen size={15} />
                            </Button>
                          </MailActionTooltip>
                        )}
                        <MailActionTooltip
                          action="star"
                          label={
                            activeMail.starred
                              ? t("reader.unstar")
                              : t("reader.star")
                          }
                        >
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-label={
                              activeMail.starred
                                ? t("reader.unstar")
                                : t("reader.star")
                            }
                            aria-keyshortcuts="Meta+Shift+L Control+Shift+L"
                            onClick={() =>
                              void mutate(
                                [activeMail.id],
                                "star",
                                String(!activeMail.starred),
                              )
                            }
                          >
                            <Star
                              size={15}
                              className={activeMail.starred ? "star-on" : ""}
                            />
                          </Button>
                        </MailActionTooltip>
                      </div>
                      <div className="reader-toolbar-group reader-actions">
                        <MailActionTooltip
                          action="reply"
                          label={t("reader.reply")}
                        >
                          <Button
                            variant="ghost"
                            size="sm"
                            className="reader-primary-action"
                            aria-label={t("reader.reply")}
                            aria-keyshortcuts="Meta+R Control+R"
                            disabled={!bodyReady}
                            onClick={() =>
                              compose(
                                activeMail,
                                false,
                                false,
                                detail || undefined,
                              )
                            }
                          >
                            <Reply size={15} />
                            <span className="action-label">
                              {t("reader.reply")}
                            </span>
                          </Button>
                        </MailActionTooltip>
                        <MailActionTooltip
                          action="replyAll"
                          label={t("common.reply")}
                        >
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-label={t("common.reply")}
                            aria-keyshortcuts="Meta+Shift+R Control+Shift+R"
                            disabled={!bodyReady}
                            onClick={() =>
                              detail &&
                              compose(detail.mail, false, true, detail)
                            }
                          >
                            <ReplyAll size={15} />
                          </Button>
                        </MailActionTooltip>
                        <MailActionTooltip
                          action="forward"
                          label={t("reader.forward")}
                        >
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-label={t("reader.forward")}
                            aria-keyshortcuts="Meta+Shift+F Control+Shift+F"
                            disabled={!bodyReady}
                            onClick={() =>
                              compose(
                                activeMail,
                                true,
                                false,
                                detail || undefined,
                              )
                            }
                          >
                            <ArrowRight size={15} />
                          </Button>
                        </MailActionTooltip>
                        <DropdownMenu>
                          <DropdownMenuTrigger asChild>
                            <Button
                              variant="ghost"
                              size="icon-xs"
                              className="reader-reply-options"
                              title={t("reader.moreReplyActions")}
                              aria-label={t("reader.moreReplyActions")}
                            >
                              <ChevronDown size={12} />
                            </Button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="end">
                            <DropdownMenuGroup>
                              <DropdownMenuItem
                                aria-keyshortcuts="Meta+Shift+R Control+Shift+R"
                                disabled={!bodyReady}
                                onClick={() =>
                                  detail &&
                                  compose(detail.mail, false, true, detail)
                                }
                              >
                                <ReplyAll size={15} />
                                {t("common.reply")}
                                <DropdownMenuShortcut>
                                  {mailShortcutKeys.replyAll}
                                </DropdownMenuShortcut>
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onClick={() => {
                                  const address = parseAddresses(
                                    activeMail.sender,
                                  )[0];
                                  if (!address) {
                                    toast.error(
                                      t("reader.identifySenderEmailAddress"),
                                    );
                                    return;
                                  }
                                  setContactSeed(address);
                                  setPage("contacts");
                                }}
                              >
                                <UsersRound size={15} />
                                {t("reader.addSenderContacts")}
                              </DropdownMenuItem>
                            </DropdownMenuGroup>
                          </DropdownMenuContent>
                        </DropdownMenu>
                        {query.view === "sent" && (
                          <Button
                            variant="ghost"
                            size="sm"
                            disabled={!bodyReady}
                            onClick={() => detail && reeditSent(detail)}
                          >
                            <SquarePen size={14} />
                            {t("reader.editNew")}
                          </Button>
                        )}
                        <MailUnsubscribe
                          mailId={activeMail.id}
                          onOpenLink={(url) => {
                            void openMailLink(url).catch((e) =>
                              toast.error(String(e)),
                            );
                          }}
                          onComposeUnsubscribe={(mailto) => {
                            if (clearingDraftsNow.current) return;
                            const accountId =
                              data.accounts.find(
                                (a) =>
                                  a.id === activeMail.accountId && a.enabled,
                              )?.id || data.accounts.find((a) => a.enabled)?.id;
                            if (!accountId) {
                              setAccountDialog(true);
                              return;
                            }
                            setDraft({
                              ...newDraft(accountId),
                              to: mailto,
                              subject: "Unsubscribe",
                            });
                          }}
                        />
                        <span className="toolbar-divider" />
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          title={`${t("archive.moveLocalFolder")} · ${mailShortcutKeys.move}`}
                          aria-label={t("archive.moveLocalFolder")}
                          onClick={() => {
                            setMoveIds([activeMail.id]);
                            setMoveThreads(false);
                            setMoveFolder(activeMail.localFolder);
                          }}
                        >
                          <Folder size={15} />
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          disabled={!bodyReady}
                          title={`${t("reader.printMessage")} · ${mailShortcutKeys.print}`}
                          aria-label={t("reader.printMessage")}
                          onClick={() =>
                            detail &&
                            void printMail(detail).catch((error) =>
                              toast.error(
                                t("common.printingFailed", {
                                  value0: String(error),
                                }),
                              ),
                            )
                          }
                        >
                          <Printer size={15} />
                        </Button>
                        <DropdownMenu>
                          <DropdownMenuTrigger asChild>
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t("reader.moreMessageActions")}
                              title={t("reader.moreMessageActions")}
                            >
                              <MoreHorizontal size={15} />
                            </Button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="end">
                            <DropdownMenuGroup>
                              <DropdownMenuLabel>
                                {t("archive.localMessageActions")}
                              </DropdownMenuLabel>
                              <DropdownMenuItem
                                onSelect={() =>
                                  void mutate(
                                    [activeMail.id],
                                    "pin",
                                    String(!activeMail.pinned),
                                  )
                                }
                              >
                                {activeMail.pinned ? <PinOff /> : <Pin />}
                                {activeMail.pinned
                                  ? t("mail.unpin")
                                  : t("mail.pin")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onSelect={() =>
                                  openTagManager([activeMail.id], grouped, [
                                    activeMail,
                                  ])
                                }
                              >
                                <Tag />
                                {t("reader.manageTags")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onSelect={() => {
                                  setMoveIds([activeMail.id]);
                                  setMoveThreads(false);
                                  setMoveFolder(activeMail.localFolder);
                                }}
                              >
                                <Folder />
                                {t("archive.moveLocalFolder")}
                                <DropdownMenuShortcut>
                                  {mailShortcutKeys.move}
                                </DropdownMenuShortcut>
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onSelect={() => void exportMail(activeMail)}
                              >
                                <ArrowDownToLine />
                                {t("archive.export.original")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                disabled={!bodyReady}
                                onSelect={() =>
                                  detail &&
                                  void printMail(detail).catch((error) =>
                                    toast.error(
                                      t("common.printingFailed", {
                                        value0: String(error),
                                      }),
                                    ),
                                  )
                                }
                              >
                                <Printer />
                                {t("reader.printMessage")}
                                <DropdownMenuShortcut>
                                  {mailShortcutKeys.print}
                                </DropdownMenuShortcut>
                              </DropdownMenuItem>
                            </DropdownMenuGroup>
                            <DropdownMenuSeparator />
                            <DropdownMenuGroup>
                              <DropdownMenuLabel>
                                {t("mail.folder.serverFolderActions")}
                              </DropdownMenuLabel>
                              {(["copy", "move"] as const).map((kind) => (
                                <ServerDirectoryMenu
                                  key={kind}
                                  submenu
                                  mail={activeMail}
                                  kind={kind}
                                  view={query.view}
                                  remoteFolder={query.remoteFolder}
                                  disabled={
                                    !data.accounts.some(
                                      (a) =>
                                        a.id === activeMail.accountId &&
                                        a.enabled &&
                                        a.protocol === "imap",
                                    )
                                  }
                                />
                              ))}
                            </DropdownMenuGroup>
                          </DropdownMenuContent>
                        </DropdownMenu>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          className="reader-expand-button"
                          aria-label={
                            readerExpanded
                              ? t("reader.restoreReadingPane")
                              : t("reader.pane.expand")
                          }
                          title={
                            readerExpanded
                              ? t("reader.pane.restore")
                              : t("reader.pane.expand")
                          }
                          aria-pressed={readerExpanded}
                          aria-controls="mail-reader-content"
                          onClick={() => setReaderExpanded((value) => !value)}
                        >
                          {readerExpanded ? (
                            <Minimize2 size={15} />
                          ) : (
                            <Maximize2 size={15} />
                          )}
                        </Button>
                      </div>
                    </div>
                    <div className="message-heading">
                      <div className="sender-line">
                        <div className="sender-block">
                          <span className="sender-avatar">
                            {senderName(activeMail.sender).slice(0, 1)}
                          </span>
                          <div>
                            <SenderIdentity
                              sender={activeMail.sender}
                              onComposeAddress={composeAddress}
                              onAddContact={saveContactAddress}
                            />
                            {activeMail.senderOnBehalfOf && (
                              <span
                                className="sender-on-behalf-of"
                                title={activeMail.senderOnBehalfOf}
                              >
                                {t("reader.sentBehalf", {
                                  value0: activeMail.senderOnBehalfOf,
                                })}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                      <div className="recipient-line">
                        <MailRecipients
                          key={activeMail.id}
                          to={displayAddresses(
                            bodyReady ? detail.to : undefined,
                            activeMail.recipients,
                          )}
                          cc={displayAddresses(
                            bodyReady ? detail.cc : undefined,
                            activeMail.cc,
                          )}
                          bcc={displayAddresses(
                            bodyReady ? detail.bcc : undefined,
                          )}
                          onComposeAddress={composeAddress}
                          onAddContact={saveContactAddress}
                        />
                        <div className="message-metadata">
                          {!!activeMail.tags?.length && (
                            <div
                              className="message-tags"
                              title={activeMail.tags.join(" · ")}
                            >
                              {activeMail.tags.slice(0, 2).map((tag) => (
                                <Badge
                                  key={tag}
                                  variant="secondary"
                                  className="message-tag"
                                >
                                  <span
                                    className={`tag-dot ${tagColorClass(tag)}`}
                                    aria-hidden="true"
                                  />
                                  <span>{tag}</span>
                                </Badge>
                              ))}
                              {activeMail.tags.length > 2 && (
                                <Badge
                                  variant="secondary"
                                  className="message-tag"
                                >
                                  +{activeMail.tags.length - 2}
                                </Badge>
                              )}
                            </div>
                          )}
                          <time dateTime={activeMail.date}>
                            {formatMailTime(activeMail.date)}
                          </time>
                          {detail?.mail.id === activeMail.id && (
                            <OpenPgpIndicator
                              mailId={detail.mail.id}
                              pgp={detail.pgp}
                              attachments={detail.attachments}
                              onReload={() => setDetailRetry((n) => n + 1)}
                            />
                          )}
                          <MailStorageStatus
                            savedLocally={activeMail.savedLocally}
                            demo={demo}
                          />
                          {activeMail.savedLocally === false && (
                            <Button
                              variant="ghost"
                              size="sm"
                              disabled={archiving}
                              onClick={() =>
                                void queueArchives([activeMail.id])
                              }
                            >
                              <HardDriveDownload />
                              {t("archive.saveCompleteMessageLocally")}
                            </Button>
                          )}
                        </div>
                      </div>
                      <div className="message-title-row">
                        <h1>{activeMail.subject}</h1>
                        <div className="shrink-0" ref={setTranslationActions} />
                      </div>
                      <div ref={setTranslatedSubject} />
                    </div>
                    {bodyReady ? (
                      <ConversationReader
                        key={`${selected}:${query.listMode}:${notificationSelected?.click ?? "list"}`}
                        selected={detail}
                        onReloadDetail={() => setDetailRetry((n) => n + 1)}
                        onPreviewsLoaded={patchMailPreviews}
                        singleMessage={
                          !grouped || notificationSelected?.id === selected
                        }
                        revision={data.revision}
                        accounts={data.accounts}
                        demo={demo}
                        scrollRef={readerRef}
                        onAddWorkItem={(item) => {
                          if (!showWorkbench) {
                            toast.info(t("workbench.reminder.enableToAdd"));
                            return;
                          }
                          setWorkSeed(item);
                          setPage("workbench");
                        }}
                        translationActions={translationActions}
                        subjectContainer={translatedSubject}
                        editorOpen={!!draft}
                        onReply={(source, forward = false, all = false) =>
                          compose(source.mail, forward, all, source)
                        }
                        onEdit={setDraft}
                        onReedit={reeditSent}
                        onSent={() => void refresh()}
                        onExport={(mail) => void exportMail(mail)}
                        onAttachment={(mail, index, name) =>
                          attachment(index, name, mail)
                        }
                        onAction={(mail, action, value) =>
                          action === "save"
                            ? void queueArchives([mail.id])
                            : void mutate([mail.id], action, value, false, [
                                mail,
                              ])
                        }
                        onLink={(href) =>
                          void openMailLink(href).catch((e) =>
                            toast.error(String(e)),
                          )
                        }
                        onComposeAddress={composeAddress}
                        onAddContact={saveContactAddress}
                      />
                    ) : detailError?.id === selected ? (
                      <div
                        className="reader-loading"
                        role="status"
                        aria-live="polite"
                      >
                        <AlertCircle size={24} />
                        <span>{t("reader.loadBodyFailed")}</span>
                        <p>{detailError.message}</p>
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => setDetailRetry((value) => value + 1)}
                        >
                          {t("common.reload")}
                        </Button>
                      </div>
                    ) : (
                      <ScrollArea className="reader-scroll" type="always">
                        <div className="reader-scroll-content">
                          <MailBodySkeleton />
                        </div>
                      </ScrollArea>
                    )}
                  </>
                ) : selected ? (
                  <div
                    className={`reader-loading ${detailError?.id === selected ? "" : "reader-loading-skeleton"}`}
                    role="status"
                    aria-live="polite"
                  >
                    {detailError?.id === selected ? (
                      <>
                        <AlertCircle size={24} />
                        <span>{t("reader.loadMessageFailed")}</span>
                        <p>{detailError.message}</p>
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => setDetailRetry((value) => value + 1)}
                        >
                          {t("common.reload")}
                        </Button>
                      </>
                    ) : (
                      <>
                        <MailReaderSkeleton />
                      </>
                    )}
                  </div>
                ) : overviewPage === "activity" && data.accounts.length ? (
                  <MailActivityOverview
                    key={String(demo)}
                    accounts={data.accounts}
                    scope={activityScope}
                    onScopeChange={setActivityScope}
                    revision={data.revision}
                    demo={demo}
                    selectedDay={
                      query.dateFrom ? query.dateFrom.slice(0, 10) : ""
                    }
                    onOpenDay={openActivityDay}
                    logoRef={overviewLogo}
                    onBack={toggleOverviewPage}
                  />
                ) : (
                  <ReaderWelcome
                    hasAccounts={data.accounts.length > 0}
                    unread={data.stats.unread}
                    syncing={syncing}
                    syncEmail={syncEmail}
                    showBrowserNote={!native}
                    onOpenActivity={
                      data.accounts.length ? toggleOverviewPage : undefined
                    }
                    logoRef={overviewLogo}
                    onAddAccount={() => setAccountDialog(true)}
                    onOpenDemo={demoMode}
                  />
                )}
              </MailReaderTabs>
            </MailLayout>
          )}
        </SidebarInset>
      </NavigationLayout>
      <FolderMappingDialog
        account={mappingAccount}
        onClose={() => setMappingAccount(null)}
        onSaved={() => void refresh()}
      />
      <CreateRemoteFolderDialog
        account={createRemoteFolderAccount}
        onClose={() => setCreateRemoteFolderAccount(null)}
        onCreated={(folders) => {
          const accountId = createRemoteFolderAccount?.id;
          if (accountId) updateRemoteFolders(accountId, folders);
          void refresh();
        }}
      />
      <RenameRemoteFolderDialog
        target={renameRemoteFolderTarget}
        onClose={() => setRenameRemoteFolderTarget(null)}
        onRenamed={finishRemoteFolderChange}
      />
      <DeleteRemoteFolderDialog
        target={deleteRemoteFolderTarget}
        onClose={() => setDeleteRemoteFolderTarget(null)}
        onDeleted={finishRemoteFolderChange}
      />
      <RetentionDialog
        account={retentionAccount}
        onboarding={retentionIntro}
        onClose={() => setRetentionAccount(null)}
        onSaved={() => void refresh()}
      />
      <AccountDialog
        open={accountDialog}
        editing={editingAccount}
        onOpenChange={(open) => {
          setAccountDialog(open);
          if (!open) setEditingAccount(null);
        }}
        onDone={(connected) => {
          void refresh();
          void sync();
          if (connected) {
            setRetentionIntro(true);
            setRetentionAccount(connected);
          }
        }}
      />
      <ComposeDialog
        dark={dark}
        englishQuoteHeader={englishQuoteHeader}
        composeDefaults={composeDefaults}
        draft={draft}
        onClose={() => {
          setDraft(null);
          void refresh();
          if (page === "drafts") void reloadDrafts();
        }}
        accounts={data.accounts}
        onSent={() => void refresh()}
        // 发完信不要整屏跳到发信队列：爹地要的是留在原地看这封信的结果。
        // 队列状态由顶层的发送提示和「发送记录」入口承担。
      />
      <Dialog
        open={!!recon}
        onOpenChange={(open) => {
          if (!open) setRecon(null);
        }}
      >
        <DialogContent className="sm:max-w-[540px]">
          <DialogHeader>
            <DialogTitle>
              {t("account.reconcileTitle", { value0: recon?.account ?? "" })}
            </DialogTitle>
            <DialogDescription>{t("account.reconcileHint")}</DialogDescription>
          </DialogHeader>
          {reconLoading ? (
            <div className="recon-empty">{t("account.reconcileLoading")}</div>
          ) : !recon || recon.rows.length === 0 ? (
            <div className="recon-empty">{t("account.reconcileEmpty")}</div>
          ) : (
            <div className="recon-list">
              <div className="recon-head">
                <span>{t("account.reconcileFolder")}</span>
                <span>{t("account.reconcileLocal")}</span>
                <span>{t("account.reconcileServer")}</span>
                <span>{t("account.reconcileGap")}</span>
              </div>
              {recon.rows.map((row) => {
                const gap = row.server - row.local;
                const folderName =
                  row.folder.toUpperCase() === "INBOX"
                    ? t("mail.folder.inbox")
                    : row.folder;
                return (
                  <div className="recon-row" key={row.folder}>
                    <span className="recon-folder" title={folderName}>
                      {folderName}
                    </span>
                    <span className="recon-num">
                      {row.local.toLocaleString()}
                    </span>
                    <span className="recon-num">
                      {row.error ? "—" : row.server.toLocaleString()}
                    </span>
                    {row.error ? (
                      <span className="recon-num recon-err" title={row.error}>
                        {t("account.reconcileUnreachable")}
                      </span>
                    ) : (
                      <span
                        className={`recon-num ${gap > 0 ? "recon-gap" : "recon-ok"}`}
                      >
                        {gap > 0 ? `+${gap.toLocaleString()}` : "0"}
                      </span>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </DialogContent>
      </Dialog>
      <Dialog
        open={moveIds.length > 0}
        onOpenChange={(v) => {
          if (!v) setMoveIds([]);
        }}
      >
        <DialogContent className="sm:max-w-[430px]">
          <DialogHeader>
            <DialogTitle>{t("archive.moveLocalFolder")}</DialogTitle>
            <DialogDescription>
              {moveIds.length === 1
                ? t("archive.organizeLocalMessageServer")
                : t("archive.organizeLocalMessagesServer", {
                    value0: moveIds.length,
                  })}
            </DialogDescription>
          </DialogHeader>
          <FolderInput
            value={moveFolder}
            onChange={setMoveFolder}
            folders={data.folders}
          />
          <Button
            disabled={!moveFolder.trim()}
            onClick={() => {
              void mutate(moveIds, "folder", moveFolder.trim(), moveThreads);
              setMoveIds([]);
            }}
          >
            {t("reader.confirmFiling")}
          </Button>
        </DialogContent>
      </Dialog>
      <Dialog
        open={!!renameFolder}
        onOpenChange={(open) => {
          if (!open) setRenameFolder("");
        }}
      >
        <DialogContent className="sm:max-w-[430px]">
          <DialogHeader>
            <DialogTitle>{t("archive.renameLocalFolder")}</DialogTitle>
            <DialogDescription>
              {t("reader.messageOriginalsFlagsRemain")}
            </DialogDescription>
          </DialogHeader>
          <Input
            autoFocus
            aria-label={t("archive.localFolderName")}
            value={renameValue}
            maxLength={120}
            onChange={(event) => setRenameValue(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void renameLocalFolder();
              }
            }}
          />
          {renameValue.trim() &&
            renameValue.trim() !== renameFolder &&
            data.folders.some(
              (folder) =>
                folder.toLowerCase() === renameValue.trim().toLowerCase() &&
                folder.toLowerCase() !== renameFolder.toLowerCase(),
            ) && (
              <p role="alert" className="folder-name-error">
                {t("archive.localFolderNameAlready")}
              </p>
            )}
          <div className="flex justify-end gap-2">
            <Button variant="outline" onClick={() => setRenameFolder("")}>
              {t("common.cancel")}
            </Button>
            <Button
              disabled={
                renamingFolder ||
                !renameValue.trim() ||
                renameValue.trim().length > 120 ||
                renameValue.trim() === renameFolder ||
                data.folders.some(
                  (folder) =>
                    folder.toLowerCase() === renameValue.trim().toLowerCase() &&
                    folder.toLowerCase() !== renameFolder.toLowerCase(),
                )
              }
              onClick={() => void renameLocalFolder()}
            >
              {renamingFolder ? t("reader.renaming") : t("app.rename")}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
      <Dialog
        open={!!tagNameDialog}
        onOpenChange={(open) => {
          if (!open) setTagNameDialog(null);
        }}
      >
        <DialogContent className="sm:max-w-[430px]">
          <DialogHeader>
            <DialogTitle>
              {tagNameDialog?.mode === "rename"
                ? t("reader.renameTag")
                : t("app.newTag")}
            </DialogTitle>
            <DialogDescription>
              {t("mail.folder.tagsWorkAppNever")}
            </DialogDescription>
          </DialogHeader>
          <Input
            autoFocus
            aria-label={t("reader.tagName")}
            value={tagNameDialog?.value || ""}
            maxLength={48}
            onChange={(event) =>
              setTagNameDialog((current) =>
                current ? { ...current, value: event.target.value } : current,
              )
            }
            onKeyDown={(event) => {
              if (event.key === "Enter" && !tagNameInvalid) {
                event.preventDefault();
                void saveTagName();
              }
            }}
          />
          {tagNameValue && tagNameInvalid && (
            <p role="alert" className="folder-name-error">
              {t("reader.tagNameAlreadyExists")}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button variant="outline" onClick={() => setTagNameDialog(null)}>
              {t("common.cancel")}
            </Button>
            <Button
              disabled={savingTagName || tagNameInvalid}
              onClick={() => void saveTagName()}
            >
              {savingTagName
                ? t("common.saving")
                : tagNameDialog?.mode === "rename"
                  ? t("reader.renameTag")
                  : t("reader.createTag")}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
      <Dialog
        open={!!tagManager}
        onOpenChange={(open) => {
          if (!open) setTagManager(null);
        }}
      >
        <DialogContent className="tag-manager-dialog sm:max-w-[430px]">
          <DialogHeader>
            <DialogTitle>{t("reader.manageTags")}</DialogTitle>
            <DialogDescription>
              {t("mail.list.selectTagsSelectionMessages")}
            </DialogDescription>
          </DialogHeader>
          {(data.tags || []).length ? (
            <div className="tag-selection-list">
              {(data.tags || []).map((tag) => (
                <div
                  key={tag}
                  className="tag-selection-row"
                  onClick={(event) => {
                    if (
                      (event.target as HTMLElement).closest('[role="checkbox"]')
                    )
                      return;
                    selectTagForMail(tag, !tagManager?.selection.includes(tag));
                  }}
                >
                  <Checkbox
                    aria-label={t("reader.assignTag", { value0: tag })}
                    checked={!!tagManager?.selection.includes(tag)}
                    onCheckedChange={(checked) =>
                      selectTagForMail(tag, checked === true)
                    }
                  />
                  <span
                    className={`tag-dot ${tagColorClass(tag)}`}
                    aria-hidden="true"
                  />
                  <span>{tag}</span>
                </div>
              ))}
            </div>
          ) : (
            <div className="tag-manager-empty">
              <p>{t("reader.createTagFirstAssign")}</p>
              <Button
                variant="outline"
                size="sm"
                onClick={() =>
                  setTagNameDialog({
                    mode: "create",
                    current: "",
                    value: "",
                  })
                }
              >
                <Plus />
                {t("app.newTag")}
              </Button>
            </div>
          )}
          <div className="flex justify-end gap-2">
            <Button variant="outline" onClick={() => setTagManager(null)}>
              {t("common.cancel")}
            </Button>
            <Button
              disabled={
                savingMailTags ||
                !(data.tags || []).length ||
                !mailTagSelectionChanged
              }
              onClick={() => void saveMailTags()}
            >
              {savingMailTags ? t("common.saving") : t("reader.saveTags")}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
      {confirmationDialog}
      <ShortcutsDialog
        open={shortcutsDialogOpen}
        onOpenChange={setShortcutsDialogOpen}
      />
      <RemoveAccountDialog
        account={removingAccount}
        onRemoved={() => {
          setRemovingAccount(null);
          void refresh();
        }}
      />
      {mailDrag &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={mailDragFloatingRef}
            className={`mail-drag-floating${mailDrag.targetValid ? " is-valid" : ""}${mailDrag.targetMode === "copy" ? " is-copy" : ""}`}
            aria-hidden="true"
            style={{
              transform: `translate3d(${mailDrag.x}px, ${mailDrag.y}px, 0)`,
            }}
          >
            <div className="mail-drag-floating-head">
              {mailDrag.targetMode === "copy" ? (
                <Copy size={13} className="shrink-0" />
              ) : mailDrag.targetMode === "star" ? (
                <Star size={13} className="shrink-0" />
              ) : mailDrag.targetMode === "trash" ? (
                <Trash2 size={13} className="shrink-0" />
              ) : mailDrag.targetMode === "tag" ? (
                <Tag size={13} className="shrink-0" />
              ) : (
                <FolderInputIcon size={13} className="shrink-0" />
              )}
              <span className="mail-drag-floating-title">
                {mailDrag.mails.length === 1
                  ? mailDrag.mails[0].subject || t("outbox.noSubject")
                  : t("mail.drag.countLabel", {
                      value0: mailDrag.mails.length,
                    })}
              </span>
              {mailDrag.mails.length > 1 && (
                <span className="mail-drag-floating-count">
                  {mailDrag.mails.length}
                </span>
              )}
            </div>
            {mailDrag.targetValid && mailDrag.targetLabel && (
              <div className="mail-drag-floating-target">
                {mailDrag.targetMode === "copy"
                  ? t("mail.drag.hintCopyTo", { value0: mailDrag.targetLabel })
                  : mailDrag.targetMode === "star"
                    ? t("mail.drag.hintStar")
                    : mailDrag.targetMode === "trash"
                      ? t("mail.drag.hintTrash")
                      : mailDrag.targetMode === "archive"
                        ? t("mail.drag.hintArchive")
                        : mailDrag.targetMode === "tag"
                          ? t("mail.drag.hintTag", {
                              value0: mailDrag.targetLabel,
                            })
                          : t("mail.drag.hintMoveTo", {
                              value0: mailDrag.targetLabel,
                            })}
              </div>
            )}
          </div>,
          document.body,
        )}
      {accountDrag &&
        typeof document !== "undefined" &&
        (() => {
          const dragged = data.accounts.find(
            (account) => account.id === accountDrag.sourceId,
          );
          if (!dragged) return null;
          const colorIndex = accountColorIndex.get(dragged.id) ?? 0;
          return createPortal(
            <div
              ref={floatingDragRef}
              className={`account-drag-floating account-drag-floating-${accountDrag.scope}`}
              aria-hidden="true"
              style={{
                width: `${accountDrag.width}px`,
                transform: `translate3d(${accountDrag.x}px, ${accountDrag.y}px, 0)`,
              }}
            >
              {accountDrag.scope === "sidebar" ? (
                <div className="account-drag-floating-sidebar-row">
                  <span className={`account-dot color-${colorIndex}`} />
                  <span className="account-drag-floating-copy">
                    <span className="account-drag-floating-name">
                      {dragged.name}
                    </span>
                    <small className="account-drag-floating-email">
                      {dragged.email}
                    </small>
                  </span>
                  <ChevronRight size={13} className="shrink-0 opacity-60" />
                </div>
              ) : (
                <div className="account-drag-floating-settings-row">
                  <GripVertical size={15} className="shrink-0 opacity-60" />
                  <MailProviderIcon provider={dragged.provider} />
                  <div className="account-drag-floating-copy">
                    <div className="account-drag-floating-title">
                      <span>{dragged.name}</span>
                      <Badge variant="secondary">
                        {dragged.protocol.toUpperCase()}
                      </Badge>
                    </div>
                    <small className="account-drag-floating-email">
                      {dragged.email}
                    </small>
                  </div>
                </div>
              )}
            </div>,
            document.body,
          );
        })()}
    </SidebarProvider>
  );
  return (
    <AiEnabledContext.Provider value={aiPreference.enabled}>
      {shell}
    </AiEnabledContext.Provider>
  );
}
import { shortcut } from "./lib/platform";
