import { formatMailListTime, formatMailTime, t } from "@/lib/i18n";
import { useEffect, useRef, useState } from "react";
import { call } from "@/lib/api";
import { useConfirmation } from "@/hooks/use-confirmation";
import { coalesceRefresh } from "@/lib/refresh-queue";
import { toast } from "sonner";
import { Collapsible, CollapsibleContent } from "./ui/collapsible";
import { Button } from "./ui/button";
import { Badge } from "./ui/badge";
import { Alert, AlertDescription } from "./ui/alert";
import { Skeleton } from "./ui/skeleton";
import { TaskCellText, TaskDataTable } from "./task-data-table";
import { TaskPanelHeader } from "./task-panel-header";
import { Card, CardContent } from "./ui/card";
import type { RuleDiagnostics } from "@/lib/types";
export type RuleRun = {
  id: string;
  accountEmail: string;
  subject: string;
  sourceFolder?: string;
  step: string;
  cursor: number;
  total: number;
  applied: number;
  status: string;
  error: string;
  updatedAt: string;
};
const states: Record<string, string> = {
  get queued() {
    return t("common.pending");
  },
  get running() {
    return t("rules.run.checkingProcessing");
  },
  get paused() {
    return t("rules.run.paused");
  },
  get blocked() {
    return t("common.needsAttention");
  },
  get completed() {
    return t("rules.run.stepProcessed");
  },
  get cancelled() {
    return t("common.canceled");
  },
};
export function RuleRunsPanel({
  refreshKey = 0,
  diagnostics,
  onMutated,
}: {
  refreshKey?: number;
  diagnostics?: RuleDiagnostics | null;
  onMutated?: () => void;
}) {
  const { askConfirmation, confirmationDialog } = useConfirmation();
  const [open, setOpen] = useState(false);
  const [items, setItems] = useState<RuleRun[] | null>(null),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  const active = useRef(false),
    reload = useRef<() => Promise<void>>(async () => {});
  const pendingCount =
    items?.filter((item) => !["completed", "cancelled"].includes(item.status))
      .length ?? 0;
  const blockedCount =
    items?.filter((item) => item.status === "blocked").length ?? 0;
  const truePending = diagnostics
    ? diagnostics.runsQueued +
      diagnostics.runsRunning +
      diagnostics.runsPaused +
      diagnostics.runsBlocked
    : pendingCount;
  const trueBlocked = diagnostics ? diagnostics.runsBlocked : blockedCount;
  useEffect(() => {
    let live = true;
    const update = coalesceRefresh(async () => {
      try {
        const rows = await call<RuleRun[]>("rule_runs");
        if (live) {
          setItems(rows);
          setError("");
        }
      } catch (e) {
        if (live) setError(String(e));
      }
    });
    reload.current = update;
    void update();
    if (!open && pendingCount === 0) {
      return () => {
        live = false;
      };
    }
    const timer = setInterval(() => void update(), 8000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [open, pendingCount, refreshKey]);
  async function action(id: string, kind: string) {
    if (active.current) return;
    active.current = true;
    setBusy(true);
    try {
      await call("rule_run_action", { id, action: kind });
      await reload.current();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      active.current = false;
      setBusy(false);
    }
  }
  async function bulkAction(kind: "retry_blocked" | "cancel_all") {
    if (active.current) return;
    if (kind === "cancel_all") {
      const ok = await askConfirmation({
        title: t("rules.run.cancelAllConfirmTitle"),
        description: t("rules.run.cancelAllConfirmDesc"),
        action: t("rules.run.cancelAllPending"),
        destructive: true,
      });
      if (!ok) return;
    }
    active.current = true;
    setBusy(true);
    try {
      const count = await call<number>("rule_run_bulk_action", {
        action: kind,
      });
      toast.success(
        kind === "retry_blocked"
          ? t("rules.run.retriedAllToast", { value0: count })
          : t("rules.run.cancelledAllToast", { value0: count }),
      );
      await reload.current();
      onMutated?.();
    } catch (e) {
      setError(String(e));
    } finally {
      active.current = false;
      setBusy(false);
    }
  }
  return (
    <>
      <Collapsible open={open} onOpenChange={setOpen} asChild>
        <Card className="mt-6">
          <TaskPanelHeader
            title={t("rules.run.ruleProcessingTasks")}
            badge={
              <div className="flex items-center gap-1.5">
                <Badge variant={trueBlocked > 0 ? "destructive" : "secondary"}>
                  {diagnostics && truePending > (items?.length ?? 0)
                    ? t("rules.diagnostics.pendingCountTrue", {
                        value0: truePending,
                        value1: pendingCount,
                      })
                    : `${truePending} ${t("rules.run.itemsPending")}`}
                </Badge>
                {diagnostics && trueBlocked > 0 && (
                  <Badge variant="destructive">
                    {t("rules.diagnostics.blockedBadge", {
                      value0: trueBlocked,
                    })}
                  </Badge>
                )}
              </div>
            }
            description={t("rules.run.latestTasksFailuresStop")}
            onRefresh={async () => {
              await reload.current();
              onMutated?.();
            }}
          />
          {error && !open && (
            <div className="px-4">
              <Alert variant="destructive">
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            </div>
          )}
          <CollapsibleContent>
            <CardContent className="flex flex-col gap-4">
              {(trueBlocked > 0 || truePending > 0) && (
                <div className="flex flex-wrap items-center justify-end gap-2">
                  {trueBlocked > 0 && (
                    <Button
                      size="xs"
                      variant="outline"
                      disabled={busy}
                      onClick={() => void bulkAction("retry_blocked")}
                    >
                      {t("rules.run.retryAllBlocked")}
                    </Button>
                  )}
                  {truePending > 0 && (
                    <Button
                      size="xs"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => void bulkAction("cancel_all")}
                    >
                      {t("rules.run.cancelAllPending")}
                    </Button>
                  )}
                </div>
              )}
              {error && (
              <Alert variant="destructive">
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}
            {!items && !error && (
              <Skeleton
                className="h-24"
                aria-label={t("rules.run.loadingRuleTasks")}
              />
            )}
            {items && (
              <TaskDataTable
                actionsWidth={14}
                label={t("rules.run.ruleProcessingTasks")}
                empty={t("rules.run.noAsynchronousRulesProcess")}
                fields={[
                  "task",
                  "account",
                  "step",
                  "progress",
                  "matched",
                  "status",
                  "reason",
                  "time",
                  "actions",
                ]}
                rows={items.map((item) => {
                  const step = item.step || t("rules.run.ruleReview");
                  const actionable = !["completed", "cancelled"].includes(
                    item.status,
                  );
                  return {
                    id: item.id,
                    task: (
                      <TaskCellText
                        text={item.subject || t("outbox.noSubject")}
                      />
                    ),
                    account: item.accountEmail && (
                      <TaskCellText text={item.accountEmail} />
                    ),
                    step: (
                      <TaskCellText
                        text={`${item.status === "completed" ? t("rules.run.last") : t("rules.run.currentStep")}：${step}${item.sourceFolder ? ` · ${item.sourceFolder}` : ""}`}
                        detail={
                          item.sourceFolder
                            ? `${step} · ${item.sourceFolder}`
                            : step
                        }
                      />
                    ),
                    progress: (
                      <TaskCellText text={`${item.cursor}/${item.total}`} />
                    ),
                    matched: <TaskCellText text={String(item.applied)} />,
                    status: (
                      <Badge
                        variant={
                          item.status === "blocked" ? "destructive" : "outline"
                        }
                      >
                        {states[item.status] || item.status}
                      </Badge>
                    ),
                    reason: item.error && (
                      <TaskCellText text={item.error} detail={item.error} />
                    ),
                    time: item.updatedAt ? (
                      <TaskCellText
                        text={formatMailListTime(item.updatedAt)}
                        detail={formatMailTime(item.updatedAt)}
                      />
                    ) : undefined,
                    actions: actionable ? (
                      <div className="flex items-center justify-end gap-1">
                        {["queued", "running"].includes(item.status) && (
                          <Button
                            size="xs"
                            variant="outline"
                            disabled={busy}
                            onClick={() => void action(item.id, "pause")}
                          >
                            {t("rules.run.pause")}
                          </Button>
                        )}
                        {item.status === "paused" && (
                          <Button
                            size="xs"
                            variant="outline"
                            disabled={busy}
                            onClick={() => void action(item.id, "resume")}
                          >
                            {t("common.continue")}
                          </Button>
                        )}
                        {item.status === "blocked" && (
                          <Button
                            size="xs"
                            variant="outline"
                            disabled={busy}
                            onClick={() => void action(item.id, "retry")}
                          >
                            {t("rules.run.recheckRunRemainingRules")}
                          </Button>
                        )}
                        <Button
                          size="xs"
                          variant="ghost"
                          disabled={busy}
                          onClick={() => void action(item.id, "cancel")}
                        >
                          {t("rules.run.cancelRemainingRules")}
                        </Button>
                      </div>
                    ) : undefined,
                  };
                })}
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
