import { calendarLocale, formatMailListTime, t, type TranslationKey } from "@/lib/i18n";
import { useConfirmation } from "@/hooks/use-confirmation";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "./ui/empty";
import { SelectField, SelectOption } from "@/components/ui/select-field";
import { findMailTag } from "@/lib/mail-tags";
import { useEffect, useRef, useState } from "react";
import { format } from "date-fns";
import {
  Plus,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ArrowUpToLine,
  ArrowRight,
  CalendarDays,
  CheckCircle2,
  Clock3,
  Copy,
  Download,
  GripVertical,
  History,
  LoaderCircle,
  RefreshCw,
  SlidersHorizontal,
  Trash2,
  Folder,
  Tag,
  Star,
  MailCheck,
  Pencil,
} from "lucide-react";
import { RoundedPlayIcon } from "./rounded-play-icon";
import { SidebarTrigger } from "./ui/sidebar";
import { Badge } from "./ui/badge";
import { Button, ButtonLabel } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import { Input } from "./ui/input";
import { Label } from "./ui/label";
import { Calendar } from "./ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover";
import { ScrollArea } from "./ui/scroll-area";
import { Switch } from "./ui/switch";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "./ui/dialog";
import type {
  AppleMailRuleCandidate,
  Condition,
  ContactGroup,
  Rule,
  RuleAction,
  RuleBlockReason,
  RuleDiagnostics,
  RuleHistorySummary,
  RuleRunPerRuleCount,
  Snapshot,
  FolderSettings,
} from "@/lib/types";
import { call, publicPreview } from "@/lib/api";
import { toast } from "sonner";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "./ui/select";
import { ALL_SOURCE_FOLDERS, RuleServerFolders } from "./rule-server-folders";
import {
  RuleExecutionList,
  RuleExecutions,
  ruleExecutionCategory,
  type RuleExecution,
} from "./rule-executions";
import { RuleRunsPanel } from "./rule-runs";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./ui/tooltip";

const fields: { [key: string]: string } = {
  get sender() {
    return t("common.from");
  },
  get recipients() {
    return t("mail.field.to");
  },
  get cc() {
    return t("mail.field.cc");
  },
  get recipientsOrCc() {
    return t("rules.editor.cc");
  },
  get subject() {
    return t("common.subject");
  },
  get body() {
    return t("common.body");
  },
  get attachment() {
    return t("common.attachments");
  },
  get read() {
    return t("rules.editor.readStatus");
  },
  get starred() {
    return t("rules.editor.starStatus");
  },
  get priority() {
    return t("rules.editor.priority");
  },
  get date() {
    return t("rules.editor.messageDate");
  },
  get ageDays() {
    return t("rules.editor.ageDays");
  },
  get sizeKb() {
    return t("rules.editor.messageSizeKb");
  },
};
const choiceConditions: Record<string, [string, TranslationKey][]> = {
  attachment: [
    ["true", "common.attachments"],
    ["false", "rules.editor.noAttachments"],
  ],
  read: [
    ["true", "rules.editor.read"],
    ["false", "reader.unread"],
  ],
  starred: [
    ["true", "rules.editor.starred"],
    ["false", "rules.editor.notStarred"],
  ],
  priority: [
    ["high", "rules.editor.high"],
    ["normal", "rules.editor.normal"],
    ["low", "rules.editor.low"],
  ],
};
const addressFields = new Set([
  "sender",
  "recipients",
  "cc",
  "recipientsOrCc",
]);
const groupOperators = new Set(["inGroup", "notInGroup"]);
const contactGroupLabel = (g: ContactGroup) =>
  g.sourcePresetName
    ? `${g.name} · ${g.sourcePresetName} (${g.members.length})`
    : `${g.name} (${g.members.length})`;
const conditionValueLabel = (c: Condition, contactGroups: ContactGroup[]) => {
  if (groupOperators.has(c.operator)) {
    const group = contactGroups.find((g) => g.id === c.value);
    return t("common.format.quoted", {
      value0: group
        ? group.name
        : c.value || t("rules.editor.groupNotFound"),
    });
  }
  const choice = choiceConditions[c.field]?.find(
    ([value]) => value === c.value,
  );
  return choice ? t(choice[1]) : t("common.format.quoted", { value0: c.value });
};
const reasonTitleKey: Record<string, TranslationKey> = {
  content_changed: "rules.diagnostics.code.contentChanged.title",
  duplicate_source: "rules.diagnostics.code.duplicateSource.title",
  target_conflict: "rules.diagnostics.code.targetConflict.title",
  network: "rules.diagnostics.code.network.title",
  folder_isolated: "rules.diagnostics.code.folderIsolated.title",
  config_changed: "rules.diagnostics.code.configChanged.title",
  decode_error: "rules.diagnostics.code.decodeError.title",
  other: "rules.diagnostics.code.other.title",
};
const reasonHintKey: Record<string, TranslationKey> = {
  content_changed: "rules.diagnostics.code.contentChanged.hint",
  duplicate_source: "rules.diagnostics.code.duplicateSource.hint",
  target_conflict: "rules.diagnostics.code.targetConflict.hint",
  network: "rules.diagnostics.code.network.hint",
  folder_isolated: "rules.diagnostics.code.folderIsolated.hint",
  config_changed: "rules.diagnostics.code.configChanged.hint",
  decode_error: "rules.diagnostics.code.decodeError.hint",
  other: "rules.diagnostics.code.other.hint",
};
const reasonSourceLabel = (source: RuleBlockReason["source"]) => {
  if (source === "rule_run") return t("rules.diagnostics.sourceRuleRun");
  if (source === "directory_operation") return t("rules.diagnostics.sourceDirOp");
  return t("rules.diagnostics.sourceExecution");
};

const waitingPreviewSuffix = "（等待完整邮件核对）";
const conditionOperators: Record<string, string> = {
  get contains() {
    return t("rules.editor.contains");
  },
  get notContains() {
    return t("rules.editor.notContain");
  },
  get equals() {
    return t("rules.editor.equals");
  },
  get startsWith() {
    return t("rules.editor.starts");
  },
  get endsWith() {
    return t("rules.editor.ends");
  },
  get inGroup() {
    return t("rules.editor.inGroup");
  },
  get notInGroup() {
    return t("rules.editor.notInGroup");
  },
  get before() {
    return t("rules.editor.before");
  },
  get after() {
    return t("rules.editor.after");
  },
  get greaterThan() {
    return t("rules.editor.greater");
  },
  get lessThan() {
    return t("rules.editor.less");
  },
};
const actions: { [key: string]: string } = {
  get folder() {
    return t("rules.editor.moveLocalFolder");
  },
  get localCopy() {
    return t("rules.editor.copyLocalFolder");
  },
  get tag() {
    return t("rules.editor.addTag");
  },
  get save() {
    return t("archive.saveCompleteMessageLocally");
  },
  get saveFolder() {
    return t("rules.editor.saveCompleteMessageFile");
  },
  get read() {
    return t("common.markRead");
  },
  get unread() {
    return t("reader.markUnread");
  },
  get star() {
    return t("rules.editor.addStar");
  },
  get trash() {
    return t("mail.folder.moveLocalTrash");
  },
  get serverCopy() {
    return t("rules.editor.copyServerFolder");
  },
  get serverMove() {
    return t("rules.editor.moveServerFolder");
  },
};
const ruleActions = (rule: Rule): RuleAction[] =>
  rule.actions?.length
    ? rule.actions
    : [
        {
          action: rule.action,
          destination: rule.destination,
          sourceFolder: rule.sourceFolder || "",
        },
      ];
const remoteAction = (step: RuleAction) =>
  step.action === "serverCopy" || step.action === "serverMove";

function canSaveRule(
  rule: Rule,
  accounts: Snapshot["accounts"],
  tags: string[],
  contactGroups: ContactGroup[],
) {
  if (
    rule.conditions.some(
      ({ field, operator, value }) =>
        (field === "date" && !value.trim()) ||
        (groupOperators.has(operator) &&
          !contactGroups.some((g) => g.id === value)),
    )
  )
    return false;
  const allSteps = ruleActions(rule);
  if (
    allSteps.some(
      (step) => step.action === "tag" && !findMailTag(tags, step.destination),
    )
  )
    return false;
  const steps = allSteps.filter(remoteAction);
  return (
    !steps.length ||
    (steps.every(
      ({ sourceFolder, destination }) =>
        sourceFolder &&
        destination &&
        destination !== ALL_SOURCE_FOLDERS &&
        sourceFolder.toLowerCase() !== destination.toLowerCase(),
    ) &&
      accounts.some(
        (a) =>
          a.id === rule.accountId &&
          a.enabled &&
          a.protocol === "imap" &&
          a.provider !== "gmail",
      ))
  );
}

function withActions(rule: Rule, next: RuleAction[]): Rule {
  const first = next[0];
  return {
    ...rule,
    actions: next,
    action: first.action,
    destination: first.destination,
    sourceFolder: first.sourceFolder,
  };
}
function ConditionDatePicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (value: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const selected = value ? new Date(`${value}T00:00:00`) : undefined;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="condition-value justify-start"
          aria-label={t("rules.editor.conditionDate")}
        >
          <CalendarDays data-icon="inline-start" />
          <span className="truncate">
            {selected
              ? format(
                  selected,
                  calendarLocale().code === "en-US"
                    ? "MMM d, yyyy"
                    : "yyyy/MM/dd",
                  { locale: calendarLocale() },
                )
              : t("rules.editor.chooseDate")}
          </span>
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-auto max-h-[var(--radix-popover-content-available-height)] overflow-y-auto p-0"
        aria-label={t("rules.editor.selectConditionDate")}
      >
        <Calendar
          mode="single"
          selected={selected}
          onSelect={(date) => {
            if (!date) return;
            onChange(format(date, "yyyy-MM-dd"));
            setOpen(false);
          }}
          locale={calendarLocale()}
          captionLayout="dropdown"
          startMonth={new Date(1900, 0)}
          endMonth={new Date(2100, 11)}
          defaultMonth={selected}
          autoFocus
        />
      </PopoverContent>
    </Popover>
  );
}
export function RulesPanel({
  data,
  onChange,
  onRulesSaved,
  onShowTasks,
  onOpenMail,
}: {
  data: Snapshot;
  onChange: () => void;
  onRulesSaved?: (rules: Rule[]) => void;
  onShowTasks: () => void;
  onOpenMail?: (mailId: string) => void;
}) {
  const [rulesList, setRulesList] = useState<Rule[]>(data.rules);
  const rulesRef = useRef<Rule[]>(data.rules);
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());
  useEffect(() => {
    rulesRef.current = data.rules;
    setRulesList(data.rules);
  }, [data.rules]);
  const [editing, setEditing] = useState<Rule | null>(null),
    [busy, setBusy] = useState(false),
    [runningRuleId, setRunningRuleId] = useState<string | null>(null),
    [saving, setSaving] = useState(false),
    [previewing, setPreviewing] = useState(false),
    [preview, setPreview] = useState<string[] | null>(null);
  const [historyRefreshKey, setHistoryRefreshKey] = useState(0);
  const [historySummaries, setHistorySummaries] = useState<
    Record<string, RuleHistorySummary>
  >({});
  const [diagnostics, setDiagnostics] = useState<RuleDiagnostics | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);
  const [expandedRuleHistoryId, setExpandedRuleHistoryId] = useState<
    string | null
  >(null);
  const [ruleHistoryCache, setRuleHistoryCache] = useState<
    Record<string, RuleExecution[]>
  >({});
  const [ruleHistoryLoading, setRuleHistoryLoading] = useState<string | null>(
    null,
  );
  const [draggedRuleId, setDraggedRuleId] = useState<string | null>(null);
  const [dropTargetRuleId, setDropTargetRuleId] = useState<string | null>(null);
  const [contactGroups, setContactGroups] = useState<ContactGroup[]>([]);
  const { askConfirmation, confirmationDialog } = useConfirmation();
  const hasEnabledRule = rulesList.some((rule) => rule.enabled);
  const remote = (r: Rule) => ruleActions(r).some(remoteAction);
  const tags = data.tags ?? [];
  const valid =
    editing !== null &&
    canSaveRule(editing, data.accounts, tags, contactGroups);
  useEffect(() => {
    let live = true;
    void call<ContactGroup[]>("list_contact_groups")
      .then((list) => {
        if (live && Array.isArray(list)) setContactGroups(list);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [editing !== null]);
  const [folderNames, setFolderNames] = useState<
    Record<string, Record<string, string>>
  >({});
  const remoteAccounts = [
    ...new Set(rulesList.filter(remote).map((r) => r.accountId)),
  ]
    .sort()
    .join(",");
  const waitingPreview =
    preview?.filter((s) => s.endsWith(waitingPreviewSuffix)).length ?? 0;
  const matchedPreview = (preview?.length ?? 0) - waitingPreview;
  useEffect(() => {
    let live = true;
    for (const id of remoteAccounts.split(",").filter(Boolean))
      void call<FolderSettings>("folder_settings", { id })
        .then((s) => {
          if (live)
            setFolderNames((names) => ({
              ...names,
              [id]: Object.fromEntries(
                s.folders.map((f) => [f.name, f.displayName]),
              ),
            }));
        })
        .catch(() => {});
    return () => {
      live = false;
    };
  }, [remoteAccounts]);
  useEffect(() => {
    let live = true;
    async function loadSummaries() {
      let summaryRows: RuleHistorySummary[] | undefined;
      try {
        summaryRows = await call<RuleHistorySummary[]>("rule_history_summary");
      } catch {
        summaryRows = undefined;
      }
      try {
        const diag = await call<RuleDiagnostics>("rule_diagnostics");
        if (live && diag && Array.isArray(diag.blockedReasons)) {
          setDiagnostics(diag);
        }
      } catch {
        // ignore if unsupported in mock
      }
      if (!Array.isArray(summaryRows)) {
        try {
          const fallback = await call<RuleExecution[]>("rule_executions");
          if (Array.isArray(fallback)) {
            const derived: Record<string, RuleHistorySummary> = {};
            for (const item of fallback) {
              const rid = item.ruleId || "";
              if (!rid) continue;
              const entry = (derived[rid] ??= {
                ruleId: rid,
                total: 0,
                completed: 0,
                pending: 0,
                attention: 0,
                lastAt: "",
              });
              entry.total += 1;
              const cat = ruleExecutionCategory(item.status);
              if (cat === "completed") entry.completed += 1;
              else if (cat === "attention") entry.attention += 1;
              else if (item.status !== "cancelled") entry.pending += 1;
              if (item.updatedAt > entry.lastAt) entry.lastAt = item.updatedAt;
            }
            if (live) setHistorySummaries(derived);
          }
        } catch {
          // ignore
        }
        return;
      }
      if (!live) return;
      const map: Record<string, RuleHistorySummary> = {};
      for (const row of summaryRows) {
        map[row.ruleId] = row;
      }
      setHistorySummaries(map);
    }
    void loadSummaries();
    return () => {
      live = false;
    };
  }, [historyRefreshKey, rulesList.length]);
  const hasActiveQueue =
    (diagnostics?.runsQueued ?? 0) +
      (diagnostics?.runsRunning ?? 0) +
      (diagnostics?.dirOpsQueued ?? 0) >
    0;
  useEffect(() => {
    if (!hasActiveQueue) return;
    const timer = setInterval(() => {
      setHistoryRefreshKey((k) => k + 1);
    }, 8000);
    return () => clearInterval(timer);
  }, [hasActiveQueue]);
  async function retryBlockedRunsFromBanner() {
    if (diagBusy) return;
    setDiagBusy(true);
    try {
      const count = await call<number>("rule_run_bulk_action", {
        action: "retry_blocked",
      });
      toast.success(t("rules.run.retriedAllToast", { value0: count }));
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setDiagBusy(false);
    }
  }
  async function retryBlockedServerTasksFromBanner() {
    if (diagBusy) return;
    setDiagBusy(true);
    try {
      const count = await call<number>("retry_blocked_directory_operations");
      toast.success(
        t("rules.diagnostics.retriedServerTasksToast", { value0: count }),
      );
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setDiagBusy(false);
    }
  }
  async function dismissAllBlockedExecsFromBanner() {
    if (diagBusy || !diagnostics?.execBlocked) return;
    const ok = await askConfirmation({
      title: t("rules.execution.dismissAllConfirmTitle"),
      description: t("rules.execution.dismissAllConfirmDesc", {
        value0: diagnostics.execBlocked,
      }),
      action: t("rules.execution.dismiss"),
    });
    if (!ok) return;
    setDiagBusy(true);
    try {
      const n = await call<number>("dismiss_blocked_rule_executions", {
        ruleId: null,
      });
      toast.success(t("rules.execution.dismissedToast", { value0: n }));
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setDiagBusy(false);
    }
  }
  const perRuleRunMap: Record<string, RuleRunPerRuleCount> = {};
  if (diagnostics) {
    for (const row of diagnostics.perRuleRuns) {
      perRuleRunMap[row.ruleId] = row;
    }
  }
  const totalBlockedCount = diagnostics
    ? diagnostics.runsBlocked +
      diagnostics.dirOpsBlocked +
      diagnostics.execBlocked
    : 0;
  const totalPendingRuns = diagnostics
    ? diagnostics.runsQueued + diagnostics.runsRunning + diagnostics.runsPaused
    : 0;
  const completed24hTotal = diagnostics
    ? diagnostics.runsCompleted24h + diagnostics.dirOpsCompleted24h
    : 0;
  async function loadRuleHistory(ruleId: string) {
    setRuleHistoryLoading(ruleId);
    try {
      let rows: RuleExecution[] | undefined;
      try {
        rows = await call<RuleExecution[]>("rule_history", {
          ruleId,
          limit: 80,
        });
      } catch {
        rows = undefined;
      }
      if (!Array.isArray(rows)) {
        const fallback = await call<RuleExecution[]>("rule_executions");
        rows = Array.isArray(fallback)
          ? fallback.filter((item) => item.ruleId === ruleId)
          : [];
      }
      setRuleHistoryCache((prev) => ({ ...prev, [ruleId]: rows ?? [] }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setRuleHistoryLoading((cur) => (cur === ruleId ? null : cur));
    }
  }
  function toggleRuleHistory(ruleId: string) {
    if (expandedRuleHistoryId === ruleId) {
      setExpandedRuleHistoryId(null);
      return;
    }
    setExpandedRuleHistoryId(ruleId);
    void loadRuleHistory(ruleId);
  }
  async function retryRuleHistoryItem(ruleId: string, executionId: string) {
    try {
      await call("retry_rule_execution", { id: executionId });
      await loadRuleHistory(ruleId);
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function dismissRuleHistoryItem(ruleId: string, executionId: string) {
    try {
      await call("dismiss_rule_execution", { id: executionId });
      await loadRuleHistory(ruleId);
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function dismissAllBlockedForRule(ruleId: string) {
    const items = ruleHistoryCache[ruleId] ?? [];
    const count = items.filter(
      (item) => !item.operationId && item.status === "blocked",
    ).length;
    if (count === 0) return;
    const ok = await askConfirmation({
      title: t("rules.execution.dismissAllConfirmTitle"),
      description: t("rules.execution.dismissAllConfirmDesc", { value0: count }),
      action: t("rules.execution.dismiss"),
    });
    if (!ok) return;
    try {
      const n = await call<number>("dismiss_blocked_rule_executions", {
        ruleId,
      });
      toast.success(t("rules.execution.dismissedToast", { value0: n }));
      await loadRuleHistory(ruleId);
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function cancelRuleHistoryTask(ruleId: string, operationId: string) {
    try {
      await call("directory_operation_action", {
        id: operationId,
        action: "cancel",
      });
      toast.success(t("rules.execution.taskCancelledToast"));
      await loadRuleHistory(ruleId);
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    }
  }
  async function retryRuleHistoryTask(
    ruleId: string,
    operationId: string,
    status: string,
  ) {
    try {
      if (status === "blocked") {
        await call("directory_operation_action", {
          id: operationId,
          action: "retry",
        });
      } else {
        try {
          await call("directory_operation_action", {
            id: operationId,
            action: "continue_move",
          });
        } catch {
          await call("directory_operation_action", {
            id: operationId,
            action: "verify",
          });
        }
      }
      toast.success(t("rules.execution.taskRetriedToast"));
      await loadRuleHistory(ruleId);
      setHistoryRefreshKey((k) => k + 1);
    } catch (e) {
      toast.error(String(e));
    }
  }
  const folderLabel = (r: Rule, path: string, fallback: string) =>
    path === ALL_SOURCE_FOLDERS
      ? t("rules.folder.allFolders")
      : folderNames[r.accountId]?.[path] ||
        (path === "INBOX" ? t("mail.folder.inbox") : fallback);
  async function save(rs: Rule[]) {
    const previous = rulesRef.current;
    rulesRef.current = rs;
    setRulesList(rs);
    const task = saveChainRef.current.then(async () => {
      await call("save_rules", { rules: rs });
    });
    saveChainRef.current = task.catch(() => {});
    try {
      await task;
      if (onRulesSaved) {
        onRulesSaved(rs);
      } else {
        onChange();
      }
      return true;
    } catch (e) {
      rulesRef.current = previous;
      setRulesList(previous);
      toast.error(String(e));
      return false;
    }
  }
  async function run() {
    setBusy(true);
    try {
      const n = await call<number>("run_rules");
      toast.success(t("rules.editor.executedQueuedRuleActions", { value0: n }));
      setHistoryRefreshKey((k) => k + 1);
      if (expandedRuleHistoryId) void loadRuleHistory(expandedRuleHistoryId);
      onChange();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function runSingle(rule: Rule) {
    if (busy || runningRuleId) return;
    setRunningRuleId(rule.id);
    try {
      const n = await call<number>("run_single_rule", { ruleId: rule.id });
      toast.success(
        t("rules.card.singleRunDone", { value0: rule.name, value1: n }),
      );
      setHistoryRefreshKey((k) => k + 1);
      setExpandedRuleHistoryId(rule.id);
      void loadRuleHistory(rule.id);
      onChange();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setRunningRuleId(null);
    }
  }
  function move(i: number, d: number) {
    const rs = [...rulesRef.current];
    if (i < 0 || i + d < 0 || i + d >= rs.length) return;
    [rs[i], rs[i + d]] = [rs[i + d], rs[i]];
    void save(rs);
  }
  function moveToTop(i: number) {
    if (i <= 0) return;
    const rs = [...rulesRef.current];
    const [target] = rs.splice(i, 1);
    rs.unshift(target);
    void save(rs);
  }
  function duplicateRule(rule: Rule) {
    setPreview(null);
    const cloned = structuredClone(rule);
    cloned.id = crypto.randomUUID();
    cloned.name = `${rule.name} (${t("bulk.copySuffix")})`;
    setEditing(withActions(cloned, ruleActions(cloned)));
  }
  function reorderByDrag(sourceId: string, targetId: string) {
    if (sourceId === targetId) return;
    const rs = [...rulesRef.current];
    const fromIdx = rs.findIndex((x) => x.id === sourceId);
    const toIdx = rs.findIndex((x) => x.id === targetId);
    if (fromIdx < 0 || toIdx < 0) return;
    const [moved] = rs.splice(fromIdx, 1);
    rs.splice(toIdx, 0, moved);
    void save(rs);
  }
  const eligibleRemoteAccounts = data.accounts.filter(
    (a) => a.enabled && a.protocol === "imap" && a.provider !== "gmail",
  );
  const [appleImportOpen, setAppleImportOpen] = useState(false);
  const [appleImportLoading, setAppleImportLoading] = useState(false);
  const [appleImportSaving, setAppleImportSaving] = useState(false);
  const [appleImportItems, setAppleImportItems] = useState<
    AppleMailRuleCandidate[]
  >([]);
  const [appleSelected, setAppleSelected] = useState<Record<string, boolean>>(
    {},
  );
  async function openAppleRuleImport() {
    if (publicPreview) return;
    setAppleImportOpen(true);
    setAppleImportLoading(true);
    try {
      const items = await call<AppleMailRuleCandidate[]>(
        "preview_apple_mail_rules",
      );
      const list = items ?? [];
      setAppleImportItems(list);
      setAppleSelected(
        Object.fromEntries(
          list.map((item) => [
            item.sourceId,
            item.importable && !item.alreadyExists,
          ]),
        ),
      );
    } catch (e) {
      toast.error(String(e));
      setAppleImportItems([]);
    } finally {
      setAppleImportLoading(false);
    }
  }
  async function confirmAppleRuleImport() {
    const chosen = appleImportItems
      .filter((item) => item.importable && appleSelected[item.sourceId])
      .map((item) => item.rule);
    if (!chosen.length) return;
    setAppleImportSaving(true);
    try {
      const count = await call<number>("import_apple_mail_rules", {
        rules: chosen,
      });
      toast.success(t("rules.appleMailImported", { value0: count }));
      setAppleImportOpen(false);
      onChange();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setAppleImportSaving(false);
    }
  }
  const selectedAppleCount = appleImportItems.filter(
    (item) => item.importable && appleSelected[item.sourceId],
  ).length;
  function createRule() {
    setPreview(null);
    setEditing({
      id: crypto.randomUUID(),
      name: "",
      accountId: "",
      enabled: true,
      mode: "all",
      conditions: [{ field: "subject", operator: "contains", value: "" }],
      action: "folder",
      destination: "",
      actions: [{ action: "folder", destination: "", sourceFolder: "" }],
      stop: true,
    });
  }
  return (
    <section className="workspace-panel">
      <div className="panel-heading">
        <div className="page-title-row">
          <SidebarTrigger
            title={t("app.toggleSidebar")}
            aria-label={t("app.toggleSidebar")}
          />
          <h1>{t("rules.editor.mailRules")}</h1>
        </div>
        <div className="flex items-center gap-2">
          {!publicPreview && (
            <Button
              variant="outline"
              onClick={() => void openAppleRuleImport()}
            >
              <Download size={16} />
              {t("rules.importAppleMail")}
            </Button>
          )}
          {rulesList.length > 0 && (
            <Button onClick={createRule}>
              <Plus size={16} />
              {t("rules.editor.newRule")}
            </Button>
          )}
        </div>
      </div>
      <div className="info-strip">
        <SlidersHorizontal size={16} />
        <p className="min-w-0 flex-1">{t("rules.editor.rulesRunOrderLocal")}</p>
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <span
                className="shrink-0"
                tabIndex={hasEnabledRule ? undefined : 0}
                aria-label={
                  hasEnabledRule
                    ? undefined
                    : t("rules.editor.enableRuleRunExisting")
                }
              >
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={run}
                  disabled={busy || !hasEnabledRule}
                >
                  <RoundedPlayIcon size={14} />
                  {busy
                    ? t("rules.editor.running")
                    : t("rules.editor.runExistingMail")}
                </Button>
              </span>
            </TooltipTrigger>
            {!hasEnabledRule && (
              <TooltipContent>
                {t("rules.editor.enableRuleRunExisting")}
              </TooltipContent>
            )}
          </Tooltip>
        </TooltipProvider>
      </div>
      {diagnostics && rulesList.length > 0 && (
        <div
          className={`rule-diagnostics-card${totalBlockedCount > 0 ? " is-blocked" : totalPendingRuns === 0 && diagnostics.dirOpsQueued === 0 ? " is-healthy" : ""}`}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              {totalBlockedCount > 0 ? (
                <AlertTriangle
                  size={15}
                  className="shrink-0 text-destructive"
                  aria-hidden="true"
                />
              ) : totalPendingRuns > 0 || diagnostics.dirOpsQueued > 0 ? (
                <Clock3
                  size={15}
                  className="shrink-0 text-muted-foreground"
                  aria-hidden="true"
                />
              ) : (
                <CheckCircle2
                  size={15}
                  className="shrink-0 text-emerald-600 dark:text-emerald-400"
                  aria-hidden="true"
                />
              )}
              <span className="text-[13px] font-medium">
                {totalBlockedCount > 0
                  ? t("rules.diagnostics.blockedTitle", {
                      value0: totalBlockedCount,
                    })
                  : totalPendingRuns > 0 || diagnostics.dirOpsQueued > 0
                    ? t("rules.diagnostics.queueTitle")
                    : t("rules.diagnostics.healthyTitle")}
              </span>
              {totalBlockedCount === 0 &&
                totalPendingRuns === 0 &&
                diagnostics.dirOpsQueued === 0 && (
                  <span className="text-xs text-muted-foreground">
                    {t("rules.diagnostics.healthyDetail", {
                      value0: completed24hTotal,
                    })}
                  </span>
                )}
              {(totalPendingRuns > 0 || diagnostics.dirOpsQueued > 0) && (
                <span className="text-xs text-muted-foreground">
                  {totalPendingRuns > 0
                    ? t("rules.diagnostics.queueDetail", {
                        value0: totalPendingRuns,
                        value1: diagnostics.runsRunning,
                      })
                    : ""}
                  {diagnostics.activeRunStep
                    ? ` · ${t("rules.diagnostics.queueCurrent", {
                        value0: diagnostics.activeRunFolder
                          ? `${diagnostics.activeRunStep} / ${diagnostics.activeRunFolder}`
                          : diagnostics.activeRunStep,
                      })}`
                    : ""}
                  {diagnostics.dirOpsQueued > 0
                    ? ` · ${t("rules.diagnostics.queueDirOps", {
                        value0: diagnostics.dirOpsQueued,
                      })}`
                    : ""}
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {diagnostics.runsBlocked > 0 && (
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  disabled={diagBusy}
                  onClick={() => void retryBlockedRunsFromBanner()}
                >
                  {t("rules.diagnostics.retryBlockedRuns", {
                    value0: diagnostics.runsBlocked,
                  })}
                </Button>
              )}
              {diagnostics.dirOpsBlocked > 0 && (
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  disabled={diagBusy}
                  onClick={() => void retryBlockedServerTasksFromBanner()}
                >
                  {t("rules.diagnostics.retryServerTasks", {
                    value0: diagnostics.dirOpsBlocked,
                  })}
                </Button>
              )}
              {diagnostics.execBlocked > 0 && (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  disabled={diagBusy}
                  onClick={() => void dismissAllBlockedExecsFromBanner()}
                >
                  {t("rules.diagnostics.dismissBlockedExecs", {
                    value0: diagnostics.execBlocked,
                  })}
                </Button>
              )}
              {diagnostics.dirOpsBlocked > 0 && (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  onClick={onShowTasks}
                >
                  {t("rules.diagnostics.viewTasks")}
                </Button>
              )}
              <Button
                type="button"
                size="xs"
                variant="ghost"
                disabled={diagBusy}
                onClick={() => setHistoryRefreshKey((k) => k + 1)}
              >
                <RefreshCw size={12} aria-hidden="true" />
                <span>{t("rules.diagnostics.refresh")}</span>
              </Button>
            </div>
          </div>
          {diagnostics.blockedReasons.length > 0 && (
            <>
              <p className="m-0 text-xs text-muted-foreground">
                {t("rules.diagnostics.blockedSubtitle")}
              </p>
              <div className="flex flex-col gap-2">
                {diagnostics.blockedReasons.map((reason) => (
                  <div
                    key={`${reason.source}:${reason.rawError}`}
                    className="rule-diagnostics-reason"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                        <Badge variant="destructive">
                          {t("rules.diagnostics.reasonCount", {
                            value0: reason.count,
                          })}
                        </Badge>
                        <Badge variant="outline">
                          {reasonSourceLabel(reason.source)}
                        </Badge>
                        <span className="text-[12.5px] font-medium">
                          {t(reasonTitleKey[reason.code] ?? reasonTitleKey.other)}
                        </span>
                      </div>
                      {reason.latestAt && (
                        <span className="text-[11px] text-muted-foreground tabular-nums">
                          {formatMailListTime(reason.latestAt)}
                        </span>
                      )}
                    </div>
                    <p className="rule-diagnostics-raw-error">
                      {reason.rawError}
                    </p>
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11.5px] text-muted-foreground">
                      <span>
                        {t(reasonHintKey[reason.code] ?? reasonHintKey.other)}
                      </span>
                      {reason.affectedRules.length > 0 && (
                        <span>
                          {t("rules.diagnostics.affectedRules", {
                            value0: reason.affectedRules.join("、"),
                          })}
                        </span>
                      )}
                      {reason.sampleFolders.length > 0 && (
                        <span>
                          {t("rules.diagnostics.sampleFolders", {
                            value0: reason.sampleFolders.join("、"),
                          })}
                        </span>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
      )}
      <div
        className={`rule-list ${rulesList.length ? "" : "rule-list-empty"}`}
      >
        {rulesList.map((r, i) => {
          const accountLabel = r.accountId
            ? data.accounts.find((account) => account.id === r.accountId)?.name
            : "";
          const steps = ruleActions(r);
          const hasInvalidRemoteFolders = steps.some(
            (step) =>
              remoteAction(step) &&
              (!step.sourceFolder ||
                !step.destination ||
                step.destination === ALL_SOURCE_FOLDERS ||
                step.sourceFolder.toLowerCase() ===
                  step.destination.toLowerCase()),
          );
          const summary = historySummaries[r.id];
          const runCount = perRuleRunMap[r.id];
          const hasBodyAllFoldersRisk =
            r.enabled &&
            r.conditions.some((c) => c.field === "body") &&
            steps.some(
              (s) => remoteAction(s) && s.sourceFolder === ALL_SOURCE_FOLDERS,
            ) &&
            rulesList.slice(i + 1).some((later) => later.enabled);
          const isHistoryOpen = expandedRuleHistoryId === r.id;
          const isDragging = draggedRuleId === r.id;
          const isDropTarget =
            dropTargetRuleId === r.id && draggedRuleId !== r.id;
          return (
            <div
              key={r.id}
              data-rule-card-id={r.id}
              className={`rule-card-wrapper${isDragging ? " is-dragging" : ""}${isDropTarget ? " is-drop-target" : ""}`}
            >
            <article
              className={`rule-card ${r.enabled ? "" : "disabled-rule"}`}
            >
              <div className="flex flex-col items-center gap-1">
                <div className="rule-number">
                  {String(i + 1).padStart(2, "0")}
                </div>
                {rulesList.length > 1 && (
                  <span
                    className="rule-drag-handle"
                    title={t("rules.card.dragPriority")}
                    onPointerDown={(event) => {
                      if (event.button !== 0) return;
                      event.preventDefault();
                      setDraggedRuleId(r.id);
                      const handleMove = (e: PointerEvent) => {
                        const hit = document
                          .elementFromPoint(e.clientX, e.clientY)
                          ?.closest<HTMLElement>("[data-rule-card-id]");
                        setDropTargetRuleId(
                          hit?.getAttribute("data-rule-card-id") || null,
                        );
                      };
                      const handleUp = (e: PointerEvent) => {
                        window.removeEventListener("pointermove", handleMove);
                        window.removeEventListener("pointerup", handleUp);
                        const hit = document
                          .elementFromPoint(e.clientX, e.clientY)
                          ?.closest<HTMLElement>("[data-rule-card-id]");
                        const targetId = hit?.getAttribute("data-rule-card-id");
                        if (targetId && targetId !== r.id) {
                          reorderByDrag(r.id, targetId);
                        }
                        setDraggedRuleId(null);
                        setDropTargetRuleId(null);
                      };
                      window.addEventListener("pointermove", handleMove);
                      window.addEventListener("pointerup", handleUp);
                    }}
                  >
                    <GripVertical size={13} aria-hidden="true" />
                  </span>
                )}
              </div>
              <div className="rule-body">
                <div className="rule-title">
                  <h3 title={r.name}>{r.name}</h3>
                  {accountLabel && (
                    <Badge variant="outline" className="rule-badge">
                      {accountLabel}
                    </Badge>
                  )}
                  {r.stop && (
                    <Badge variant="secondary" className="rule-badge">
                      {t("rules.editor.stopMatch")}
                    </Badge>
                  )}
                  {hasInvalidRemoteFolders && (
                    <Badge variant="destructive" className="rule-badge">
                      {t("rules.editor.invalidServerFolders")}
                    </Badge>
                  )}
                </div>
                <div className="rule-flow">
                  <div className="rule-clauses">
                    {r.conditions.map((c, index) => (
                      <span className="rule-clause-group" key={index}>
                        {index > 0 && (
                          <span className="rule-connector">
                            {(r.mode === "all"
                              ? t("rules.editor.and")
                              : t("rules.editor.or")
                            ).trim()}
                          </span>
                        )}
                        <span className="rule-clause">
                          {t("rules.editor.value", {
                            value0: fields[c.field],
                            value1:
                              conditionOperators[c.operator] || c.operator,
                            value2: conditionValueLabel(c, contactGroups),
                          })}
                        </span>
                      </span>
                    ))}
                  </div>
                  <ArrowRight
                    size={13}
                    className="rule-flow-arrow"
                    aria-hidden="true"
                  />
                  <div className="rule-action">
                    {steps.map((step, index) => (
                      <span className="rule-outcome-group" key={index}>
                        {index > 0 && (
                          <ArrowRight
                            size={12}
                            className="rule-flow-arrow"
                            aria-hidden="true"
                          />
                        )}
                        <span className="rule-outcome">
                          {step.action === "folder" ||
                          step.action === "saveFolder" ||
                          step.action === "serverCopy" ||
                          step.action === "serverMove" ? (
                            <Folder size={13} aria-hidden="true" />
                          ) : step.action === "tag" ? (
                            <Tag size={13} aria-hidden="true" />
                          ) : step.action === "star" ? (
                            <Star size={13} aria-hidden="true" />
                          ) : (
                            <MailCheck size={13} aria-hidden="true" />
                          )}
                          <span>
                            {step.destination
                              ? t("rules.editor.quotedCondition", {
                                  value0: actions[step.action],
                                  value1:
                                    remoteAction(step)
                                      ? folderLabel(
                                          r,
                                          step.destination,
                                          step.destination,
                                        )
                                      : step.destination,
                                })
                              : actions[step.action]}
                          </span>
                        </span>
                      </span>
                    ))}
                  </div>
                </div>
                <div className="rule-card-meta-row">
                  <Button
                    type="button"
                    variant={isHistoryOpen ? "secondary" : "ghost"}
                    size="xs"
                    className="h-6 gap-1.5 px-2 text-[11.5px] font-normal"
                    onClick={() => toggleRuleHistory(r.id)}
                  >
                    <History size={12} aria-hidden="true" />
                    <span>
                      {summary && summary.total > 0
                        ? t("rules.history.summaryLine", {
                            value0: summary.total,
                            value1: summary.completed,
                          })
                        : t("rules.history.toggleRuleHistory")}
                    </span>
                  </Button>
                  {summary && summary.pending > 0 && (
                    <Badge variant="outline" className="text-[11px]">
                      {t("rules.history.summaryPending", {
                        value0: summary.pending,
                      })}
                    </Badge>
                  )}
                  {summary && summary.attention > 0 && (
                    <Badge variant="destructive" className="text-[11px]">
                      {t("rules.history.summaryAttention", {
                        value0: summary.attention,
                      })}
                    </Badge>
                  )}
                  {runCount && runCount.blocked > 0 && (
                    <Badge variant="destructive" className="text-[11px]">
                      {t("rules.history.blockedRuns", {
                        value0: runCount.blocked,
                      })}
                    </Badge>
                  )}
                  {runCount && runCount.queued > 0 && (
                    <Badge variant="outline" className="text-[11px]">
                      {t("rules.history.queuedRuns", {
                        value0: runCount.queued,
                      })}
                    </Badge>
                  )}
                  {summary && (summary.completed24h ?? 0) > 0 && (
                    <Badge
                      variant="outline"
                      className="rule-health-pill-24h text-[11px]"
                    >
                      {t("rules.history.completed24h", {
                        value0: summary.completed24h ?? 0,
                      })}
                    </Badge>
                  )}
                  {summary && summary.completed > 0 && summary.lastAt && (
                    <span className="text-[11px] text-muted-foreground tabular-nums">
                      {t("rules.history.lastHit", {
                        value0: formatMailListTime(summary.lastAt),
                      })}
                    </span>
                  )}
                  {hasBodyAllFoldersRisk && (
                    <Badge
                      variant="outline"
                      className="rule-scope-hint-pill text-[11px]"
                    >
                      {t("rules.history.bodyScopeHint")}
                    </Badge>
                  )}
                </div>
                {summary?.topError && (
                  <p className="rule-card-error-hint">
                    <AlertTriangle
                      size={12}
                      className="mt-0.5 shrink-0"
                      aria-hidden="true"
                    />
                    <span>{summary.topError}</span>
                  </p>
                )}
              </div>
              <div className="rule-controls">
                <Switch
                  checked={r.enabled}
                  aria-label={t("rules.editor.enable", { value0: r.name })}
                  onCheckedChange={(v) =>
                    void save(
                      rulesRef.current.map((x) =>
                        x.id === r.id ? { ...x, enabled: v } : x,
                      ),
                    )
                  }
                />
                <span className="rule-controls-divider" aria-hidden="true" />
                <div className="rule-control-buttons">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("rules.card.runSingle")}
                    disabled={busy || !!runningRuleId}
                    onClick={() => void runSingle(r)}
                  >
                    {runningRuleId === r.id ? (
                      <LoaderCircle size={14} className="animate-spin" />
                    ) : (
                      <RoundedPlayIcon size={13} />
                    )}
                  </Button>
                  {i > 1 && (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      title={t("rules.card.moveTop")}
                      onClick={() => moveToTop(i)}
                    >
                      <ArrowUpToLine size={14} />
                    </Button>
                  )}
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("mail.list.move")}
                    disabled={i === 0}
                    onClick={() => move(i, -1)}
                  >
                    <ArrowUp size={15} />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("mail.list.moveDown")}
                    disabled={i === rulesList.length - 1}
                    onClick={() => move(i, 1)}
                  >
                    <ArrowDown size={15} />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("rules.card.duplicate")}
                    onClick={() => duplicateRule(r)}
                  >
                    <Copy size={13} />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("rules.editor.editRule")}
                    onClick={() => {
                      setPreview(null);
                      setEditing(
                        withActions(structuredClone(r), ruleActions(r)),
                      );
                    }}
                  >
                    <Pencil size={14} />
                  </Button>
                </div>
              </div>
            </article>
            {isHistoryOpen && (
              <div className="rule-history-drawer">
                {ruleHistoryLoading === r.id && !ruleHistoryCache[r.id] ? (
                  <p className="text-xs text-muted-foreground">
                    {t("rules.execution.loadingRuleHistory")}
                  </p>
                ) : (
                  <RuleExecutionList
                    items={ruleHistoryCache[r.id] ?? []}
                    showRuleName={false}
                    emptyText={t("rules.history.emptyForRule")}
                    onRetry={(execId) => void retryRuleHistoryItem(r.id, execId)}
                    onDismiss={(execId) =>
                      void dismissRuleHistoryItem(r.id, execId)
                    }
                    onDismissAllBlocked={() =>
                      void dismissAllBlockedForRule(r.id)
                    }
                    onCancelTask={(opId) =>
                      void cancelRuleHistoryTask(r.id, opId)
                    }
                    onRetryTask={(opId, st) =>
                      void retryRuleHistoryTask(r.id, opId, st)
                    }
                    onShowTasks={onShowTasks}
                    onOpenMail={onOpenMail}
                  />
                )}
              </div>
            )}
            </div>
          );
        })}
        {!rulesList.length && (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <SlidersHorizontal />
              </EmptyMedia>
              <EmptyTitle>{t("rules.editor.noMailRulesYet")}</EmptyTitle>
              <EmptyDescription>
                {t("rules.editor.filingProjectMailBills")}
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button onClick={createRule}>
                <Plus data-icon="inline-start" />
                {t("rules.editor.newRule")}
              </Button>
            </EmptyContent>
          </Empty>
        )}
      </div>
      <RuleExecutions
        rules={rulesList}
        refreshKey={historyRefreshKey}
        onMutated={() => setHistoryRefreshKey((k) => k + 1)}
        onShowTasks={onShowTasks}
        onOpenMail={onOpenMail}
        defaultCollapsed={true}
      />
      <RuleRunsPanel
        refreshKey={historyRefreshKey}
        diagnostics={diagnostics}
        onMutated={() => setHistoryRefreshKey((k) => k + 1)}
      />
      <Dialog
        open={!!editing}
        onOpenChange={(v) => {
          if (!v && !saving) setEditing(null);
        }}
      >
        <DialogContent className="flex max-h-[90vh] w-[900px] max-w-[calc(100%-2rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-[900px]">
          <DialogHeader className="shrink-0 border-b px-6 py-4 pr-12">
            <DialogTitle>
              {editing && rulesList.some((rule) => rule.id === editing.id)
                ? t("rules.editor.editMailRule")
                : t("rules.editor.createMailRule")}
            </DialogTitle>
            <DialogDescription className="sr-only">
              {t("rules.editor.setAccountsConditionsActions")}
            </DialogDescription>
          </DialogHeader>
          {editing && (
            <form
              className="rule-form flex min-h-0 flex-1 flex-col gap-0 overflow-hidden"
              onSubmit={async (e) => {
                e.preventDefault();
                if (!valid || saving) return;
                setSaving(true);
                try {
                  const current = rulesRef.current;
                  const rs = current.some((r) => r.id === editing.id)
                    ? current.map((r) => (r.id === editing.id ? editing : r))
                    : [...current, editing];
                  if (await save(rs)) {
                    setEditing(null);
                    toast.success(t("rules.editor.ruleSaved"));
                  }
                } finally {
                  setSaving(false);
                }
              }}
            >
              <ScrollArea
                fade="vertical"
                className="rule-form-scroll min-h-0 flex-1"
              >
                <div className="flex flex-col gap-3 px-6 py-4 pb-4">
                  <div className="rule-editor-summary">
                    <strong>{t("rules.editor.summaryPrefix")}</strong>{" "}
                    {editing.conditions.every((c) => !c.value.trim()) ? (
                      <span className="text-muted-foreground">
                        {t("rules.editor.summaryEmpty")}
                      </span>
                    ) : (
                      <>
                        {editing.mode === "all"
                          ? t("rules.editor.summaryAll")
                          : t("rules.editor.summaryAny")}{" "}
                        (
                        {editing.conditions
                          .map((c) =>
                            t("rules.editor.value", {
                              value0: fields[c.field],
                              value1:
                                conditionOperators[c.operator] || c.operator,
                              value2: conditionValueLabel(c, contactGroups),
                            }),
                          )
                          .join(
                            editing.mode === "all"
                              ? ` ${t("rules.editor.and").trim()} `
                              : ` ${t("rules.editor.or").trim()} `,
                          )}
                        ) →{" "}
                        {ruleActions(editing)
                          .map((s) =>
                            s.destination
                              ? `${actions[s.action]}「${s.destination}」`
                              : actions[s.action],
                          )
                          .join(" → ")}
                      </>
                    )}
                  </div>
                  {!rulesList.some((r) => r.id === editing.id) && (
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-xs text-muted-foreground">
                        {t("rules.editor.quickTemplates")}：
                      </span>
                      <Button
                        type="button"
                        variant="outline"
                        size="xs"
                        onClick={() =>
                          setEditing(
                            withActions(
                              {
                                ...editing,
                                name:
                                  editing.name ||
                                  t("rules.editor.tplSenderMoveName"),
                                conditions: [
                                  {
                                    field: "sender",
                                    operator: "contains",
                                    value: "",
                                  },
                                ],
                                accountId:
                                  editing.accountId ||
                                  (eligibleRemoteAccounts.length === 1
                                    ? eligibleRemoteAccounts[0].id
                                    : ""),
                              },
                              [
                                {
                                  action:
                                    eligibleRemoteAccounts.length > 0
                                      ? "serverMove"
                                      : "folder",
                                  destination: "",
                                  sourceFolder:
                                    eligibleRemoteAccounts.length > 0
                                      ? "INBOX"
                                      : "",
                                },
                              ],
                            ),
                          )
                        }
                      >
                        {t("rules.editor.tplSenderMove")}
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="xs"
                        onClick={() =>
                          setEditing(
                            withActions(
                              {
                                ...editing,
                                name:
                                  editing.name ||
                                  t("rules.editor.tplSubjectTagName"),
                                conditions: [
                                  {
                                    field: "subject",
                                    operator: "contains",
                                    value: "",
                                  },
                                ],
                              },
                              [
                                {
                                  action: tags.length > 0 ? "tag" : "folder",
                                  destination: tags[0] ?? "",
                                  sourceFolder: "",
                                },
                              ],
                            ),
                          )
                        }
                      >
                        {t("rules.editor.tplSubjectTag")}
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="xs"
                        onClick={() =>
                          setEditing(
                            withActions(
                              {
                                ...editing,
                                name:
                                  editing.name ||
                                  t("rules.editor.tplAutoReadStarName"),
                              },
                              [
                                {
                                  action: "read",
                                  destination: "",
                                  sourceFolder: "",
                                },
                                {
                                  action: "star",
                                  destination: "",
                                  sourceFolder: "",
                                },
                              ],
                            ),
                          )
                        }
                      >
                        {t("rules.editor.tplAutoReadStar")}
                      </Button>
                    </div>
                  )}
                  <div className="rule-editor-section">
                  <div className="rule-editor-section-title">
                    {t("rules.editor.sectionBasic")}
                  </div>
                  <div className="field">
                    <Label>{t("rules.editor.ruleName")}</Label>
                    <Input
                      required
                      value={editing.name}
                      onChange={(e) =>
                        setEditing({ ...editing, name: e.target.value })
                      }
                      placeholder={t("rules.editor.exampleFileProjectMail")}
                    />
                  </div>
                  <div className="field-row">
                    <div className="field">
                      <Label>{t("rules.editor.accounts")}</Label>
                      <SelectField
                        value={editing.accountId}
                        aria-label={t("rules.editor.ruleAccounts")}
                        onValueChange={(value) =>
                          setEditing(
                            withActions(
                              { ...editing, accountId: value },
                              ruleActions(editing).map((step) =>
                                remoteAction(step)
                                  ? {
                                      ...step,
                                      sourceFolder: "",
                                      destination: "",
                                    }
                                  : step,
                              ),
                            ),
                          )
                        }
                      >
                        <SelectGroup>
                          <SelectOption value="" disabled={remote(editing)}>
                            {t("common.accounts")}
                          </SelectOption>
                          {data.accounts.map((a) => (
                            <SelectOption
                              key={a.id}
                              value={a.id}
                              disabled={
                                remote(editing) &&
                                (!a.enabled ||
                                  a.protocol !== "imap" ||
                                  a.provider === "gmail")
                              }
                            >
                              {a.email}
                            </SelectOption>
                          ))}
                        </SelectGroup>
                      </SelectField>
                    </div>
                    <div className="field">
                      <Label>{t("rules.editor.matchMode")}</Label>
                      <SelectField
                        value={editing.mode}
                        onValueChange={(value) =>
                          setEditing({
                            ...editing,
                            mode: value as "all" | "any",
                          })
                        }
                      >
                        <SelectGroup>
                          <SelectOption value="all">
                            {t("rules.editor.matchConditions")}
                          </SelectOption>
                          <SelectOption value="any">
                            {t("rules.editor.matchCondition")}
                          </SelectOption>
                        </SelectGroup>
                      </SelectField>
                    </div>
                  </div>
                  </div>
                  <div className="rule-editor-section">
                  <div className="rule-editor-section-title">
                    {t("rules.editor.sectionConditions")}
                  </div>
                  <div className="conditions">
                    {editing.conditions.map((c, i) => (
                      <div className="condition" key={i}>
                        <SelectField
                          aria-label={t("rules.editor.conditionField")}
                          value={c.field}
                          onValueChange={(value) =>
                            setEditing({
                              ...editing,
                              conditions: editing.conditions.map((x, j) =>
                                j === i
                                  ? {
                                      field: value,
                                      operator:
                                        value === "date"
                                          ? "after"
                                          : ["sizeKb", "ageDays"].includes(
                                                value,
                                              )
                                            ? "greaterThan"
                                            : choiceConditions[value]
                                              ? "equals"
                                              : "contains",
                                      value:
                                        value === "priority"
                                          ? "normal"
                                          : choiceConditions[value]
                                            ? "true"
                                            : "",
                                    }
                                  : x,
                              ),
                            })
                          }
                        >
                          <SelectGroup>
                            {Object.entries(fields).map(([k, v]) => (
                              <SelectOption key={k} value={k}>
                                {v}
                              </SelectOption>
                            ))}
                          </SelectGroup>
                        </SelectField>
                        <SelectField
                          aria-label={t("rules.editor.conditionOperator")}
                          key={`${i}-${c.field}`}
                          value={c.operator}
                          onValueChange={(value) =>
                            setEditing({
                              ...editing,
                              conditions: editing.conditions.map((x, j) => {
                                if (j !== i) return x;
                                const wasGroup = groupOperators.has(x.operator);
                                const isGroup = groupOperators.has(value);
                                const nextValue =
                                  !wasGroup && isGroup
                                    ? (contactGroups[0]?.id ?? "")
                                    : wasGroup && !isGroup
                                      ? ""
                                      : x.value;
                                return { ...x, operator: value, value: nextValue };
                              }),
                            })
                          }
                        >
                          <SelectGroup>
                            {(c.field === "date"
                              ? [
                                  ["before", t("rules.editor.before")],
                                  ["after", t("rules.editor.after")],
                                ]
                              : choiceConditions[c.field]
                                ? [["equals", t("rules.editor.equals")]]
                                : c.field === "ageDays"
                                  ? [
                                      [
                                        "greaterThan",
                                        t("rules.editor.greater"),
                                      ],
                                      ["lessThan", t("rules.editor.less")],
                                      ["equals", t("rules.editor.equals")],
                                    ]
                                  : c.field === "sizeKb"
                                    ? [
                                        [
                                          "greaterThan",
                                          t("rules.editor.greater"),
                                        ],
                                        ["lessThan", t("rules.editor.less")],
                                        ["equals", t("rules.editor.equals")],
                                      ]
                                    : [
                                        [
                                          "contains",
                                          t("rules.editor.contains"),
                                        ],
                                        ["equals", t("rules.editor.equals")],
                                        [
                                          "notContains",
                                          t("rules.editor.notContain"),
                                        ],
                                        [
                                          "startsWith",
                                          t("rules.editor.starts"),
                                        ],
                                        ["endsWith", t("rules.editor.ends")],
                                        ...(addressFields.has(c.field)
                                          ? ([
                                              [
                                                "inGroup",
                                                t("rules.editor.inGroup"),
                                              ],
                                              [
                                                "notInGroup",
                                                t("rules.editor.notInGroup"),
                                              ],
                                            ] as const)
                                          : []),
                                      ]
                            ).map(([k, v]) => (
                              <SelectOption key={k} value={k}>
                                {v}
                              </SelectOption>
                            ))}
                          </SelectGroup>
                        </SelectField>
                        {groupOperators.has(c.operator) ? (
                          <SelectField
                            className="condition-value"
                            aria-label={t("rules.editor.conditionValue")}
                            value={c.value}
                            onValueChange={(value) =>
                              setEditing({
                                ...editing,
                                conditions: editing.conditions.map((x, j) =>
                                  j === i ? { ...x, value } : x,
                                ),
                              })
                            }
                          >
                            <SelectGroup>
                              {contactGroups.length === 0 ? (
                                <SelectOption value="" disabled>
                                  {t("rules.editor.noContactGroups")}
                                </SelectOption>
                              ) : (
                                <>
                                  {c.value &&
                                    !contactGroups.some(
                                      (g) => g.id === c.value,
                                    ) && (
                                      <SelectOption value={c.value} disabled>
                                        {t("rules.editor.groupNotFound")}
                                      </SelectOption>
                                    )}
                                  {contactGroups.map((g) => (
                                    <SelectOption key={g.id} value={g.id}>
                                      {contactGroupLabel(g)}
                                    </SelectOption>
                                  ))}
                                </>
                              )}
                            </SelectGroup>
                          </SelectField>
                        ) : choiceConditions[c.field] ? (
                          <SelectField
                            className="condition-value"
                            aria-label={t("rules.editor.conditionValue")}
                            value={c.value}
                            onValueChange={(value) =>
                              setEditing({
                                ...editing,
                                conditions: editing.conditions.map((x, j) =>
                                  j === i ? { ...x, value } : x,
                                ),
                              })
                            }
                          >
                            <SelectGroup>
                              {choiceConditions[c.field].map(([k, v]) => (
                                <SelectOption key={k} value={k}>
                                  {t(v)}
                                </SelectOption>
                              ))}
                            </SelectGroup>
                          </SelectField>
                        ) : c.field === "date" ? (
                          <ConditionDatePicker
                            value={c.value}
                            onChange={(value) =>
                              setEditing({
                                ...editing,
                                conditions: editing.conditions.map((x, j) =>
                                  j === i ? { ...x, value } : x,
                                ),
                              })
                            }
                          />
                        ) : (
                          <Input
                            aria-label={t("rules.editor.conditionValue")}
                            required
                            type={
                              ["sizeKb", "ageDays"].includes(c.field)
                                ? "number"
                                : "text"
                            }
                            min={
                              ["sizeKb", "ageDays"].includes(c.field)
                                ? 0
                                : undefined
                            }
                            step={
                              ["sizeKb", "ageDays"].includes(c.field)
                                ? 1
                                : undefined
                            }
                            placeholder={
                              c.field === "sizeKb"
                                ? t("rules.editor.integerKb")
                                : c.field === "ageDays"
                                  ? t("rules.editor.days")
                                  : c.field === "cc"
                                    ? t("rules.editor.exampleCcAddressKeyword")
                                    : c.field === "recipientsOrCc"
                                      ? t("rules.editor.ccAddress")
                                      : t("rules.editor.keyword")
                            }
                            value={c.value}
                            onChange={(e) =>
                              setEditing({
                                ...editing,
                                conditions: editing.conditions.map((x, j) =>
                                  j === i ? { ...x, value: e.target.value } : x,
                                ),
                              })
                            }
                          />
                        )}
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon-sm"
                          className="hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive"
                          disabled={editing.conditions.length === 1}
                          title={t("rules.editor.removeCondition")}
                          onClick={() =>
                            setEditing({
                              ...editing,
                              conditions: editing.conditions.filter(
                                (_, j) => j !== i,
                              ),
                            })
                          }
                        >
                          <Trash2 size={14} />
                        </Button>
                      </div>
                    ))}
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() =>
                      setEditing({
                        ...editing,
                        conditions: [
                          ...editing.conditions,
                          { field: "sender", operator: "contains", value: "" },
                        ],
                      })
                    }
                  >
                    <Plus size={14} />
                    {t("rules.editor.addCondition")}
                  </Button>
                  </div>
                  <div className="rule-editor-section">
                  <div className="rule-editor-section-title">
                    {t("rules.editor.sectionActions")}
                  </div>
                  <div className="field">
                    <Label>{t("rules.editor.runActionsOrder")}</Label>
                    {ruleActions(editing).map((step, index) => (
                      <div
                        className="flex flex-col gap-3 rounded-lg bg-secondary/45 p-3"
                        key={index}
                      >
                        <div className="flex flex-wrap items-center gap-3">
                          <span className="shrink-0 text-sm text-muted-foreground tabular-nums">
                            {index + 1}.
                          </span>
                          <SelectField
                            className="min-w-[200px] max-w-full flex-1 sm:w-[260px] sm:flex-none"
                            aria-label={
                              index === 0
                                ? t("rules.editor.ruleAction")
                                : t("rules.editor.actionNumber", {
                                    value0: index + 1,
                                  })
                            }
                            value={step.action}
                            onValueChange={(value) => {
                              const isRemote =
                                value === "serverCopy" || value === "serverMove";
                              const nextAccountId =
                                isRemote &&
                                !editing.accountId &&
                                eligibleRemoteAccounts.length === 1
                                  ? eligibleRemoteAccounts[0].id
                                  : editing.accountId;
                              setEditing(
                                withActions(
                                  { ...editing, accountId: nextAccountId },
                                  ruleActions(editing).map((item, position) =>
                                    position === index
                                      ? {
                                          action: value,
                                          destination: "",
                                          sourceFolder: isRemote ? "INBOX" : "",
                                        }
                                      : item,
                                  ),
                                ),
                              );
                            }}
                          >
                            <SelectGroup>
                              {Object.entries(actions).map(([key, label]) => (
                                <SelectOption key={key} value={key}>
                                  {label}
                                </SelectOption>
                              ))}
                            </SelectGroup>
                          </SelectField>
                          {["localCopy", "folder", "saveFolder"].includes(
                            step.action,
                          ) && (
                            <div className="flex min-w-0 flex-1 items-center gap-2">
                              <Label
                                className="shrink-0"
                                htmlFor={`rule-local-folder-${index}`}
                              >
                                {t("rules.editor.localFolder")}
                              </Label>
                              <Input
                                id={`rule-local-folder-${index}`}
                                className="min-w-0 flex-1"
                                required
                                placeholder={t(
                                  "rules.editor.exampleProjectsDesign",
                                )}
                                value={step.destination}
                                onChange={(event) =>
                                  setEditing(
                                    withActions(
                                      editing,
                                      ruleActions(editing).map(
                                        (item, position) =>
                                          position === index
                                            ? {
                                                ...item,
                                                destination: event.target.value,
                                              }
                                            : item,
                                      ),
                                    ),
                                  )
                                }
                              />
                            </div>
                          )}
                          {step.action === "tag" && (
                            <div className="flex min-w-0 flex-1 items-center gap-2">
                              <Label
                                className="shrink-0"
                                htmlFor={`rule-tag-${index}`}
                              >
                                {t("rules.editor.tag")}
                              </Label>
                              <Select
                                value={
                                  findMailTag(tags, step.destination) ?? ""
                                }
                                disabled={!tags.length}
                                onValueChange={(destination) =>
                                  setEditing(
                                    withActions(
                                      editing,
                                      ruleActions(editing).map(
                                        (item, position) =>
                                          position === index
                                            ? { ...item, destination }
                                            : item,
                                      ),
                                    ),
                                  )
                                }
                              >
                                <SelectTrigger
                                  id={`rule-tag-${index}`}
                                  aria-label={t("rules.editor.tag")}
                                  className="select-field min-w-0 flex-1"
                                >
                                  <SelectValue
                                    placeholder={
                                      step.destination
                                        ? t("rules.editor.tagNotFound")
                                        : tags.length
                                          ? t("rules.editor.chooseTag")
                                          : t("rules.editor.createTagFirst")
                                    }
                                  />
                                </SelectTrigger>
                                <SelectContent position="popper" align="start">
                                  <SelectGroup>
                                    {tags.map((tag) => (
                                      <SelectItem key={tag} value={tag}>
                                        {tag}
                                      </SelectItem>
                                    ))}
                                  </SelectGroup>
                                </SelectContent>
                              </Select>
                            </div>
                          )}
                          <div className="ml-auto flex shrink-0 items-center gap-1">
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              title={t("rules.editor.moveAction")}
                              disabled={index === 0}
                              onClick={() => {
                                const next = [...ruleActions(editing)];
                                [next[index - 1], next[index]] = [
                                  next[index],
                                  next[index - 1],
                                ];
                                setEditing(withActions(editing, next));
                              }}
                            >
                              <ArrowUp size={14} />
                            </Button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              title={t("rules.editor.moveActionDown")}
                              disabled={
                                index === ruleActions(editing).length - 1
                              }
                              onClick={() => {
                                const next = [...ruleActions(editing)];
                                [next[index + 1], next[index]] = [
                                  next[index],
                                  next[index + 1],
                                ];
                                setEditing(withActions(editing, next));
                              }}
                            >
                              <ArrowDown size={14} />
                            </Button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              className="hover:bg-destructive/10 hover:text-destructive focus-visible:text-destructive"
                              title={t("rules.editor.removeAction")}
                              disabled={ruleActions(editing).length === 1}
                              onClick={() =>
                                setEditing(
                                  withActions(
                                    editing,
                                    ruleActions(editing).filter(
                                      (_, position) => position !== index,
                                    ),
                                  ),
                                )
                              }
                            >
                              <Trash2 size={14} />
                            </Button>
                          </div>
                        </div>
                        {remoteAction(step) && (
                          <RuleServerFolders
                            rule={{
                              ...editing,
                              action: step.action,
                              destination: step.destination,
                              sourceFolder: step.sourceFolder,
                            }}
                            account={data.accounts.find(
                              (a) => a.id === editing.accountId,
                            )}
                            onChange={(changed) =>
                              setEditing(
                                withActions(
                                  editing,
                                  ruleActions(editing).map((item, position) =>
                                    position === index
                                      ? {
                                          ...item,
                                          destination: changed.destination,
                                          sourceFolder:
                                            changed.sourceFolder || "",
                                        }
                                      : item,
                                  ),
                                ),
                              )
                            }
                          />
                        )}
                      </div>
                    ))}
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={ruleActions(editing).length >= 8}
                      onClick={() =>
                        setEditing(
                          withActions(editing, [
                            ...ruleActions(editing),
                            {
                              action: "read",
                              destination: "",
                              sourceFolder: "",
                            },
                          ]),
                        )
                      }
                    >
                      <Plus size={14} />
                      {t("rules.editor.addAction")}
                    </Button>
                  </div>
                  <Label className="switch-label">
                    <Checkbox
                      checked={editing.stop}
                      onCheckedChange={(v) =>
                        setEditing({ ...editing, stop: v === true })
                      }
                    />
                    {t("rules.editor.stopProcessingLaterRules")}
                  </Label>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    aria-busy={previewing || undefined}
                    disabled={previewing || saving}
                    onClick={async () => {
                      if (previewing) return;
                      setPreviewing(true);
                      try {
                        setPreview(
                          await call<string[]>("preview_rule", {
                            rule: editing,
                          }),
                        );
                      } catch (e) {
                        toast.error(String(e));
                      } finally {
                        setPreviewing(false);
                      }
                    }}
                  >
                    <ButtonLabel
                      reserve={[
                        t("rules.editor.previewingMatches"),
                        t("rules.editor.previewMatchesWithoutRunning"),
                      ]}
                      reserveIcon
                      icon={
                        previewing ? (
                          <LoaderCircle size={14} className="animate-spin" />
                        ) : undefined
                      }
                    >
                      {previewing
                        ? t("rules.editor.previewingMatches")
                        : t("rules.editor.previewMatchesWithoutRunning")}
                    </ButtonLabel>
                  </Button>
                  {preview && (
                    <div className="rule-preview tabular-nums">
                      <p>
                        {matchedPreview === 1
                          ? t("rules.editor.previewMatch")
                          : t("rules.editor.previewMatches", {
                              value0: matchedPreview,
                            })}
                      </p>
                      {waitingPreview > 0 && (
                        <p>
                          {waitingPreview === 1
                            ? t("rules.editor.moreMessageAwaitsComplete")
                            : t("rules.editor.moreMessagesAwaitComplete", {
                                value0: waitingPreview,
                              })}
                        </p>
                      )}
                      {preview.slice(0, 20).map((subject, i) => (
                        <p key={i}>
                          {subject.endsWith(waitingPreviewSuffix)
                            ? t("rules.preview.waitingForOriginal", {
                                value0: subject.slice(
                                  0,
                                  -waitingPreviewSuffix.length,
                                ),
                              })
                            : subject}
                        </p>
                      ))}
                      {preview.length > 20 && (
                        <p className="text-xs text-muted-foreground">
                          {t("rules.editor.previewMore", {
                            value0: 20,
                            value1: preview.length,
                          })}
                        </p>
                      )}
                    </div>
                  )}
                </div>
              </ScrollArea>
              <DialogFooter className="relative z-10 shrink-0 border-t bg-card px-6 py-3.5">
                {rulesList.some((r) => r.id === editing.id) && (
                  <Button
                    type="button"
                    variant="outline"
                    className="mr-auto border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive"
                    disabled={saving}
                    onClick={async () => {
                      if (
                        saving ||
                        !(await askConfirmation({
                          title: t("rules.editor.deleteRule"),
                          description: t(
                            "rules.editor.deleteExistingFiledMessages",
                            {
                              value0:
                                editing.name || t("rules.editor.mailRules"),
                            },
                          ),
                          action: t("rules.editor.deleteRule"),
                          destructive: true,
                        }))
                      )
                        return;
                      setSaving(true);
                      try {
                        if (
                          await save(
                            rulesRef.current.filter((r) => r.id !== editing.id),
                          )
                        )
                          setEditing(null);
                      } finally {
                        setSaving(false);
                      }
                    }}
                  >
                    {t("rules.editor.deleteRule")}
                  </Button>
                )}
                <Button
                  type="button"
                  variant="outline"
                  disabled={saving}
                  onClick={() => setEditing(null)}
                >
                  {t("common.cancel")}
                </Button>
                <Button
                  type="submit"
                  aria-busy={saving || undefined}
                  disabled={!valid || saving}
                >
                  <ButtonLabel
                    reserve={[t("common.saving"), t("rules.editor.saveRule")]}
                    reserveIcon
                    icon={
                      saving ? (
                        <LoaderCircle size={14} className="animate-spin" />
                      ) : undefined
                    }
                  >
                    {saving ? t("common.saving") : t("rules.editor.saveRule")}
                  </ButtonLabel>
                </Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>
      <Dialog open={appleImportOpen} onOpenChange={setAppleImportOpen}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>{t("rules.appleMailTitle")}</DialogTitle>
            <DialogDescription>{t("rules.appleMailDesc")}</DialogDescription>
          </DialogHeader>
          {appleImportLoading ? (
            <div className="flex items-center gap-2 py-6 text-sm text-muted-foreground">
              <LoaderCircle className="size-4 animate-spin" />
              <span>{t("common.loading")}</span>
            </div>
          ) : appleImportItems.length === 0 ? (
            <p className="py-4 text-sm text-muted-foreground">
              {t("rules.appleMailEmpty")}
            </p>
          ) : (
            <ScrollArea className="max-h-96 pr-3">
              <div className="flex flex-col gap-2">
                {appleImportItems.map((item) => (
                  <div
                    key={item.sourceId}
                    className="rounded-md border border-border/70 p-3 flex items-start gap-3"
                  >
                    <Checkbox
                      id={`apple-rule-${item.sourceId}`}
                      checked={Boolean(appleSelected[item.sourceId])}
                      disabled={!item.importable || item.alreadyExists}
                      onCheckedChange={(checked) =>
                        setAppleSelected((prev) => ({
                          ...prev,
                          [item.sourceId]: checked === true,
                        }))
                      }
                    />
                    <div className="min-w-0 flex-1 flex flex-col gap-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-xs font-mono text-muted-foreground">
                          #{String(item.order).padStart(2, "0")}
                        </span>
                        <Label
                          htmlFor={`apple-rule-${item.sourceId}`}
                          className="text-sm font-medium"
                        >
                          {item.rule.name}
                        </Label>
                        {item.rule.stop && (
                          <Badge variant="secondary">
                            {t("rules.editor.stopMatch")}
                          </Badge>
                        )}
                        {item.alreadyExists && (
                          <Badge variant="outline">
                            {t("rules.appleMailExists")}
                          </Badge>
                        )}
                        {!item.importable && (
                          <Badge variant="destructive">
                            {t("rules.appleMailUnsupported")}
                          </Badge>
                        )}
                      </div>
                      {item.warnings.length > 0 && (
                        <p className="text-xs text-muted-foreground">
                          {item.warnings.join("；")}
                        </p>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </ScrollArea>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={appleImportSaving}
              onClick={() => setAppleImportOpen(false)}
            >
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={selectedAppleCount === 0 || appleImportSaving}
              onClick={() => void confirmAppleRuleImport()}
            >
              {t("rules.appleMailConfirm", { value0: selectedAppleCount })}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      {confirmationDialog}
    </section>
  );
}
