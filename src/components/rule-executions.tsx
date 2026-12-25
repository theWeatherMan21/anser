import { formatMailListTime, formatMailTime, t } from "@/lib/i18n";
import { useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  CheckCircle2,
  Clock3,
  Folder,
  AlertTriangle,
  MailCheck,
  Search,
  Star,
  Tag,
  Trash2,
} from "lucide-react";
import { call } from "@/lib/api";
import { coalesceRefresh } from "@/lib/refresh-queue";
import { useConfirmation } from "@/hooks/use-confirmation";
import { toast } from "sonner";
import { Button } from "./ui/button";
import { Badge } from "./ui/badge";
import { Input } from "./ui/input";
import { Alert, AlertDescription } from "./ui/alert";
import { Skeleton } from "./ui/skeleton";
import { Card, CardContent } from "./ui/card";
import { Collapsible, CollapsibleContent } from "./ui/collapsible";
import { SelectField, SelectOption } from "./ui/select-field";
import { SelectGroup } from "./ui/select";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./ui/tooltip";
import { TaskPanelHeader } from "./task-panel-header";
import type { Rule } from "@/lib/types";

export type RuleExecution = {
  id: string;
  ruleId?: string;
  ruleName: string;
  mailId?: string;
  accountEmail: string;
  sender?: string;
  subject: string;
  action: string;
  source: string;
  target: string;
  status: string;
  error: string;
  operationId: string | null;
  updatedAt: string;
};

export type RuleHistoryFilter = "all" | "attention" | "pending" | "completed";

const states: Record<string, string> = {
  get queued() {
    return t("common.pending");
  },
  get preparing() {
    return t("rules.execution.preparing");
  },
  get submitted() {
    return t("rules.execution.awaitingReceipt");
  },
  get confirmed() {
    return t("rules.execution.needsVerification");
  },
  get verifying() {
    return t("rules.execution.verifying");
  },
  get completed() {
    return t("common.completed");
  },
  get uncertain() {
    return t("common.resultUnconfirmed");
  },
  get blocked() {
    return t("common.needsAttention");
  },
  get cancelled() {
    return t("common.canceled");
  },
  get cleanup_pending() {
    return t("rules.execution.sourceRemovalPending");
  },
  get cleanup_running() {
    return t("rules.execution.checkingSource");
  },
  get cleanup_submitted() {
    return t("rules.execution.sourceRemovalAwaitingConfirmation");
  },
  get cleanup_uncertain() {
    return t("rules.execution.sourceRemovalUnconfirmed");
  },
  get cleanup_blocked() {
    return t("rules.execution.sourceRemovalNeedsAttention");
  },
};

export function ruleExecutionCategory(
  status: string,
): Exclude<RuleHistoryFilter, "all"> {
  if (status === "completed") return "completed";
  if (
    ["blocked", "uncertain", "cleanup_uncertain", "cleanup_blocked"].includes(
      status,
    )
  )
    return "attention";
  return "pending";
}

function actionLabel(action: string): string {
  switch (action) {
    case "serverMove":
      return t("rules.history.actionServerMove");
    case "serverCopy":
      return t("rules.history.actionServerCopy");
    case "folder":
    case "saveFolder":
      return t("rules.history.actionLocalMove");
    case "localCopy":
      return t("rules.history.actionLocalCopy");
    case "tag":
      return t("rules.editor.addTag");
    case "read":
      return t("common.markRead");
    case "unread":
      return t("reader.markUnread");
    case "star":
      return t("rules.editor.addStar");
    case "trash":
      return t("mail.folder.moveLocalTrash");
    case "save":
      return t("archive.saveCompleteMessageLocally");
    default:
      return action === "serverMove" ? t("common.move") : t("common.copy");
  }
}

function ActionIcon({ action }: { action: string }) {
  if (
    action === "serverMove" ||
    action === "serverCopy" ||
    action === "folder" ||
    action === "localCopy" ||
    action === "saveFolder"
  ) {
    return <Folder size={12} aria-hidden="true" />;
  }
  if (action === "tag") return <Tag size={12} aria-hidden="true" />;
  if (action === "star") return <Star size={12} aria-hidden="true" />;
  if (action === "trash") return <Trash2 size={12} aria-hidden="true" />;
  return <MailCheck size={12} aria-hidden="true" />;
}

export function RuleExecutionList({
  items,
  showRuleName = true,
  busy = false,
  emptyText,
  onRetry,
  onDismiss,
  onDismissAllBlocked,
  onCancelTask,
  onRetryTask,
  onShowTasks,
  onOpenMail,
}: {
  items: RuleExecution[];
  showRuleName?: boolean;
  busy?: boolean;
  emptyText?: string;
  onRetry?: (id: string) => void;
  onDismiss?: (id: string) => void;
  onDismissAllBlocked?: () => void;
  onCancelTask?: (operationId: string) => void;
  onRetryTask?: (operationId: string, status: string) => void;
  onShowTasks: () => void;
  onOpenMail?: (mailId: string) => void;
}) {
  const [filter, setFilter] = useState<RuleHistoryFilter>("all");
  const [search, setSearch] = useState("");

  const counts = useMemo(() => {
    let attention = 0;
    let pending = 0;
    let completed = 0;
    let dismissible = 0;
    for (const item of items) {
      if (item.status === "cancelled") continue;
      if (!item.operationId && item.status === "blocked") dismissible++;
      const cat = ruleExecutionCategory(item.status);
      if (cat === "attention") attention++;
      else if (cat === "completed") completed++;
      else pending++;
    }
    return { total: items.length, attention, pending, completed, dismissible };
  }, [items]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return items.filter((item) => {
      if (filter !== "all" && ruleExecutionCategory(item.status) !== filter) {
        return false;
      }
      if (!q) return true;
      return (
        (item.subject || "").toLowerCase().includes(q) ||
        (item.sender || "").toLowerCase().includes(q) ||
        (item.ruleName || "").toLowerCase().includes(q) ||
        (item.source || "").toLowerCase().includes(q) ||
        (item.target || "").toLowerCase().includes(q)
      );
    });
  }, [items, filter, search]);

  if (items.length === 0) {
    return (
      <div className="rule-history-empty">
        {emptyText || t("rules.execution.noServerRuleMatches")}
      </div>
    );
  }

  return (
    <TooltipProvider delayDuration={300}>
    <div className="rule-history-container">
      <div className="rule-history-toolbar">
        <div className="rule-history-filters">
          {(
            [
              ["all", t("rules.history.filterAll"), counts.total],
              ["attention", t("rules.history.filterAttention"), counts.attention],
              ["pending", t("rules.history.filterPending"), counts.pending],
              ["completed", t("rules.history.filterCompleted"), counts.completed],
            ] as const
          ).map(([key, label, count]) => (
            <Button
              key={key}
              type="button"
              size="xs"
              variant={filter === key ? "secondary" : "ghost"}
              onClick={() => setFilter(key)}
            >
              <span>{label}</span>
              <span className="tabular-nums text-muted-foreground">{count}</span>
            </Button>
          ))}
          {counts.dismissible > 0 && onDismissAllBlocked && (
            <Button
              type="button"
              size="xs"
              variant="outline"
              disabled={busy}
              onClick={onDismissAllBlocked}
            >
              {t("rules.execution.dismissAllBlocked", {
                value0: counts.dismissible,
              })}
            </Button>
          )}
        </div>
        {items.length > 6 && (
          <div className="rule-history-search">
            <Search size={12} className="rule-history-search-icon" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("rules.history.searchPlaceholder")}
              aria-label={t("rules.history.searchPlaceholder")}
              className="h-7 pl-7 text-xs"
            />
          </div>
        )}
      </div>
      {filtered.length === 0 ? (
        <div className="rule-history-empty">{t("rules.history.noFilterMatches")}</div>
      ) : (
        <div className="rule-history-list" role="list">
          {filtered.map((item) => {
            const cat = ruleExecutionCategory(item.status);
            const isUnqueuedBlocked =
              !item.operationId && item.status === "blocked";
            const retryable = isUnqueuedBlocked && !!onRetry;
            const dismissible = isUnqueuedBlocked && !!onDismiss;
            const retryableTask =
              !!item.operationId &&
              [
                "blocked",
                "cleanup_blocked",
                "cleanup_uncertain",
                "confirmed",
              ].includes(item.status) &&
              !!onRetryTask;
            const cancellableTask =
              !!item.operationId &&
              ["queued", "blocked"].includes(item.status) &&
              !!onCancelTask;
            const viewTasks =
              isUnqueuedBlocked ||
              (!!item.operationId &&
                !["completed", "cancelled"].includes(item.status));
            const canOpenMail = !!item.mailId && !!onOpenMail;
            const hasRoute = Boolean(item.source && item.target);
            const hasTargetOnly = !hasRoute && Boolean(item.target);

            return (
              <div
                key={item.id}
                role="listitem"
                className={`rule-history-row is-${cat}`}
              >
                <div className="rule-history-row-head">
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    {cat === "attention" ? (
                      <AlertTriangle
                        size={13}
                        className="shrink-0 text-destructive"
                        aria-hidden="true"
                      />
                    ) : cat === "completed" ? (
                      <CheckCircle2
                        size={13}
                        className="shrink-0 text-emerald-600 dark:text-emerald-400"
                        aria-hidden="true"
                      />
                    ) : (
                      <Clock3
                        size={13}
                        className="shrink-0 text-muted-foreground"
                        aria-hidden="true"
                      />
                    )}
                    {item.mailId && onOpenMail ? (
                      <Button
                        type="button"
                        variant="link"
                        size="xs"
                        className="h-auto min-w-0 justify-start truncate p-0 text-left text-[13px] font-medium text-foreground"
                        title={item.subject || t("outbox.noSubject")}
                        onClick={() => onOpenMail(item.mailId!)}
                      >
                        <span className="truncate">
                          {item.subject || t("outbox.noSubject")}
                        </span>
                      </Button>
                    ) : (
                      <span
                        className="min-w-0 truncate text-[13px] font-medium"
                        title={item.subject || t("outbox.noSubject")}
                      >
                        {item.subject || t("outbox.noSubject")}
                      </span>
                    )}
                    {item.sender && (
                      <span
                        className="hidden min-w-0 max-w-[200px] truncate text-xs text-muted-foreground sm:inline"
                        title={item.sender}
                      >
                        {item.sender}
                      </span>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Badge
                      variant={cat === "attention" ? "destructive" : "outline"}
                    >
                      {states[item.status] || item.status}
                    </Badge>
                    {item.updatedAt && (
                      <span
                        className="text-xs text-muted-foreground tabular-nums"
                        title={formatMailTime(item.updatedAt)}
                      >
                        {formatMailListTime(item.updatedAt)}
                      </span>
                    )}
                  </div>
                </div>
                <div className="rule-history-row-flow">
                  <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                    {showRuleName && item.ruleName && (
                      <Badge variant="secondary" className="rule-badge">
                        {item.ruleName}
                      </Badge>
                    )}
                    <span className="rule-movement-pill">
                      <ActionIcon action={item.action} />
                      <span>{actionLabel(item.action)}</span>
                    </span>
                    {hasRoute && (
                      <span className="rule-movement-route">
                        <span className="rule-movement-folder">
                          {item.source}
                        </span>
                        <ArrowRight
                          size={11}
                          className="shrink-0 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <span className="rule-movement-folder is-target">
                          {item.target}
                        </span>
                      </span>
                    )}
                    {hasTargetOnly && (
                      <span className="rule-movement-route">
                        <ArrowRight
                          size={11}
                          className="shrink-0 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <span className="rule-movement-folder is-target">
                          {item.target}
                        </span>
                      </span>
                    )}
                    {item.accountEmail && showRuleName && (
                      <span className="text-[11px] text-muted-foreground">
                        · {item.accountEmail}
                      </span>
                    )}
                  </div>
                  {(retryable ||
                    dismissible ||
                    retryableTask ||
                    cancellableTask ||
                    viewTasks ||
                    canOpenMail) && (
                    <div className="flex shrink-0 flex-wrap items-center gap-1">
                      {retryableTask && (
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={busy}
                              onClick={() =>
                                onRetryTask?.(item.operationId!, item.status)
                              }
                            >
                              {t("rules.execution.retryTask")}
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {t("rules.execution.retryTaskTooltip")}
                          </TooltipContent>
                        </Tooltip>
                      )}
                      {retryable && (
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="outline"
                              size="xs"
                              disabled={busy}
                              onClick={() => onRetry?.(item.id)}
                            >
                              {t("rules.execution.recheckQueue")}
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {t("rules.execution.retryTooltip")}
                          </TooltipContent>
                        </Tooltip>
                      )}
                      {dismissible && (
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="ghost"
                              size="xs"
                              disabled={busy}
                              onClick={() => onDismiss?.(item.id)}
                            >
                              {t("rules.execution.dismiss")}
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {t("rules.execution.dismissTooltip")}
                          </TooltipContent>
                        </Tooltip>
                      )}
                      {cancellableTask && (
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="ghost"
                              size="xs"
                              disabled={busy}
                              onClick={() => onCancelTask?.(item.operationId!)}
                            >
                              {t("rules.execution.cancelTask")}
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {t("rules.execution.cancelTaskTooltip")}
                          </TooltipContent>
                        </Tooltip>
                      )}
                      {viewTasks && (
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="outline"
                              size="xs"
                              onClick={onShowTasks}
                            >
                              {t("rules.execution.viewTasksShort")}
                            </Button>
                          </TooltipTrigger>
                          <TooltipContent>
                            {t("rules.execution.viewTasksTooltip")}
                          </TooltipContent>
                        </Tooltip>
                      )}
                      {canOpenMail && (
                        <Button
                          variant="ghost"
                          size="xs"
                          onClick={() => onOpenMail!(item.mailId!)}
                        >
                          {t("rules.execution.openMail")}
                        </Button>
                      )}
                    </div>
                  )}
                </div>
                {item.error && (
                  <p className="rule-history-row-error">{item.error}</p>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
    </TooltipProvider>
  );
}

export function RuleExecutions({
  rules = [],
  refreshKey = 0,
  onMutated,
  onShowTasks,
  onOpenMail,
  defaultCollapsed,
}: {
  rules?: Rule[];
  refreshKey?: number;
  onMutated?: () => void;
  onShowTasks: () => void;
  onOpenMail?: (mailId: string) => void;
  defaultCollapsed?: boolean;
}) {
  const { askConfirmation, confirmationDialog } = useConfirmation();
  const [open, setOpen] = useState(!defaultCollapsed);
  const [selectedRuleId, setSelectedRuleId] = useState("__all__");
  const [items, setItems] = useState<RuleExecution[] | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState<() => Promise<void>>(
    () => async () => {},
  );

  useEffect(() => {
    let live = true;
    const update = coalesceRefresh(async () => {
      try {
        const ruleFilter =
          selectedRuleId && selectedRuleId !== "__all__"
            ? selectedRuleId
            : null;
        let data: RuleExecution[] | undefined;
        try {
          data = await call<RuleExecution[]>("rule_history", {
            ruleId: ruleFilter,
            limit: 80,
          });
        } catch {
          data = undefined;
        }
        if (!Array.isArray(data)) {
          const fallback = await call<RuleExecution[]>("rule_executions");
          data = Array.isArray(fallback)
            ? ruleFilter
              ? fallback.filter((item) => item.ruleId === ruleFilter)
              : fallback
            : [];
        }
        if (live) {
          setItems(data);
          setError("");
        }
      } catch (e) {
        if (live) setError(String(e));
      }
    });
    setReload(() => update);
    void update();
    if (!open) {
      return () => {
        live = false;
      };
    }
    const timer = setInterval(() => void update(), 8000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [selectedRuleId, open, refreshKey]);

  async function retry(id: string) {
    if (busy) return;
    setBusy(true);
    try {
      await call("retry_rule_execution", { id });
      await reload();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function dismiss(id: string) {
    if (busy) return;
    setBusy(true);
    try {
      await call("dismiss_rule_execution", { id });
      await reload();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function dismissAllBlocked() {
    if (busy || !items) return;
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
    setBusy(true);
    try {
      const ruleFilter =
        selectedRuleId && selectedRuleId !== "__all__" ? selectedRuleId : null;
      const n = await call<number>("dismiss_blocked_rule_executions", {
        ruleId: ruleFilter,
      });
      toast.success(t("rules.execution.dismissedToast", { value0: n }));
      await reload();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function cancelTask(operationId: string) {
    if (busy) return;
    setBusy(true);
    try {
      await call("directory_operation_action", {
        id: operationId,
        action: "cancel",
      });
      toast.success(t("rules.execution.taskCancelledToast"));
      await reload();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function retryTask(operationId: string, status: string) {
    if (busy) return;
    setBusy(true);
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
      await reload();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const attentionCount =
    items?.filter(
      (item) => ruleExecutionCategory(item.status) === "attention",
    ).length ?? 0;

  return (
    <>
      <Collapsible open={open} onOpenChange={setOpen} asChild>
        <Card className="mt-6">
          <TaskPanelHeader
            title={t("rules.history.globalTitle")}
            badge={
              items && (
                <Badge
                  variant={attentionCount > 0 ? "destructive" : "secondary"}
                >
                  {attentionCount > 0
                    ? t("rules.history.attentionCount", {
                        value0: attentionCount,
                      })
                    : t("rules.history.recentCount", { value0: items.length })}
                </Badge>
              )
            }
            description={t("rules.history.globalDesc")}
            onRefresh={reload}
          />
          <CollapsibleContent asChild>
            <CardContent className="flex flex-col gap-3">
              {rules.length > 0 && (
                <div className="flex items-center gap-2">
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {t("rules.history.filterByRule")}
                  </span>
                  <SelectField
                    value={selectedRuleId}
                    onValueChange={setSelectedRuleId}
                    className="h-8 w-[240px] max-w-full text-xs"
                    aria-label={t("rules.history.filterByRule")}
                  >
                    <SelectGroup>
                      <SelectOption value="__all__">
                        {t("rules.history.allRules")}
                      </SelectOption>
                      {rules.map((r) => (
                        <SelectOption key={r.id} value={r.id}>
                          {r.name}
                        </SelectOption>
                      ))}
                    </SelectGroup>
                  </SelectField>
                </div>
              )}
              {error && (
                <Alert variant="destructive">
                  <AlertDescription>{error}</AlertDescription>
                </Alert>
              )}
              {!items && !error && (
                <Skeleton
                  className="h-16"
                  aria-label={t("rules.execution.loadingRuleHistory")}
                />
              )}
              {items && (
                <RuleExecutionList
                  items={items}
                  showRuleName={selectedRuleId === "__all__"}
                  busy={busy}
                  onRetry={(id) => void retry(id)}
                  onDismiss={(id) => void dismiss(id)}
                  onDismissAllBlocked={() => void dismissAllBlocked()}
                  onCancelTask={(opId) => void cancelTask(opId)}
                  onRetryTask={(opId, st) => void retryTask(opId, st)}
                  onShowTasks={onShowTasks}
                  onOpenMail={onOpenMail}
                />
              )}
            </CardContent>
          </CollapsibleContent>
        </Card>
      </Collapsible>
      {confirmationDialog}
    </>
  );
}
