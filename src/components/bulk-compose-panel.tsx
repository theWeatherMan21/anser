import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  Check,
  Code2,
  FileCode2,
  Languages,
  LoaderCircle,
  Paperclip,
  Pencil,
  Pilcrow,
  Plus,
  RotateCcw,
  Save,
  Search,
  Send,
  Square,
  Star,
  Text,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { call, isDemo, native, publicPreview } from "@/lib/api";
import { t } from "@/lib/i18n";
import { useTheme } from "@/lib/theme";
import { useAiEnabled } from "@/hooks/use-ai-preference";
import { useConfirmation } from "@/hooks/use-confirmation";
import { formatAddress, parseAddresses } from "@/lib/addresses";
import { mergeAttachmentPaths } from "@/lib/compose-attachments";
import {
  composeHasIncludedAttachment,
  detectAttachmentReminder,
} from "@/lib/attachment-reminder";
import {
  compileSource,
  htmlToMarkdown,
  htmlToText,
  prepareCompose,
  textToHtml,
  type ComposeFormat,
} from "@/lib/compose-format";
import type { ComposeStyleDefaults } from "@/lib/compose-presentation";
import { signatureContent } from "@/lib/signatures";
import { translationLanguages } from "@/lib/mail-translation";
import {
  applyBulkGroupPlaceholders,
  bulkGroupsSignature,
  countBulkAddresses,
  mergeBulkGroupRecipients,
  parseBulkClipboard,
} from "@/lib/bulk-recipients";
import type {
  Account,
  Address,
  BulkRecipientGroup,
  BulkSendPreset,
  Compose,
  ComposeSignature,
  ContactGroup,
  MailSignature,
} from "@/lib/types";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Card } from "./ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { Label } from "./ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover";
import { Select, SelectContent, SelectGroup, SelectTrigger } from "./ui/select";
import { SelectField, SelectOption } from "./ui/select-field";
import { SidebarTrigger } from "./ui/sidebar";
import { Switch } from "./ui/switch";
import { Textarea } from "./ui/textarea";
import { Toggle } from "./ui/toggle";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./ui/tooltip";
import { MiddleTruncateFilename } from "./middle-truncate-filename";
import { RecipientInput } from "./recipient-input";
import type { RichEditorHandle } from "./rich-editor";
import { RichEditorBoundary } from "./rich-editor-boundary";

const RichEditor = lazy(() =>
  import("./rich-editor").then((m) => ({ default: m.RichEditor })),
);

type GroupSendState =
  | { status: "idle" }
  | { status: "pending" }
  | { status: "sending" }
  | { status: "sent" }
  | { status: "failed"; error: string };

const PACING_OPTIONS = [500, 1500, 3000] as const;

function makeId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `bulk-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

function abortableSleep(
  ms: number,
  isStopped: () => boolean,
): Promise<void> {
  if (ms <= 0 || isStopped()) return Promise.resolve();
  return new Promise((resolve) => {
    const start = Date.now();
    const timer = window.setInterval(() => {
      if (isStopped() || Date.now() - start >= ms) {
        window.clearInterval(timer);
        resolve();
      }
    }, 80);
  });
}

function shortLangLabel(code: string): string {
  if (code === "auto") return "Auto";
  if (code === "zh-CN") return "简";
  if (code === "zh-TW") return "繁";
  if (code === "ja") return "日";
  return "EN";
}

export function BulkComposePanel({
  accounts,
  defaultAccountId,
  composeDefaults,
  englishQuoteHeader,
  onSent,
  onOpenAccountDialog,
}: {
  accounts: Account[];
  defaultAccountId: string;
  composeDefaults: ComposeStyleDefaults;
  englishQuoteHeader: boolean;
  onSent: () => void;
  onOpenAccountDialog: () => void;
}) {
  const { dark } = useTheme();
  const aiEnabled = useAiEnabled();
  const { askConfirmation, confirmationDialog } = useConfirmation();

  const enabledAccounts = useMemo(
    () => accounts.filter((a) => a.enabled),
    [accounts],
  );
  const initialAccountId =
    enabledAccounts.find((a) => a.id === defaultAccountId)?.id ||
    enabledAccounts[0]?.id ||
    "";

  const [presets, setPresets] = useState<BulkSendPreset[]>([]);
  const [presetsLoaded, setPresetsLoaded] = useState(false);
  const [activePresetId, setActivePresetId] = useState("");
  const [savingPreset, setSavingPreset] = useState(false);
  const [syncingToContacts, setSyncingToContacts] = useState(false);
  const [presetDialogOpen, setPresetDialogOpen] = useState(false);
  const [presetNameInput, setPresetNameInput] = useState("");
  const [presetDefaultInput, setPresetDefaultInput] = useState(false);

  const [accountId, setAccountId] = useState(initialAccountId);
  const [globalCc, setGlobalCc] = useState("");
  const [showGlobalCc, setShowGlobalCc] = useState(false);
  const [groups, setGroups] = useState<BulkRecipientGroup[]>([]);
  const [groupFilter, setGroupFilter] = useState("");
  const [editingGroupId, setEditingGroupId] = useState<string | null>(null);
  const [pasteText, setPasteText] = useState("");
  const [importMode, setImportMode] = useState<"append" | "replace">("append");
  const [suggestions, setSuggestions] = useState<Address[]>([]);

  const [subject, setSubject] = useState("");
  const [body, setBody] = useState("");
  const [html, setHtml] = useState("");
  const [format, setFormat] = useState<ComposeFormat>("rich");
  const [source, setSource] = useState("");
  const [markdownSource, setMarkdownSource] = useState(false);
  const [editorRevision, setEditorRevision] = useState(0);
  const [attachments, setAttachments] = useState<string[]>([]);
  const [signature, setSignature] = useState<ComposeSignature | null>(null);
  const [signatureError, setSignatureError] = useState("");
  const [signatureReload, setSignatureReload] = useState(0);
  const [intervalMs, setIntervalMs] = useState<number>(1500);

  const [translateSource, setTranslateSource] = useState("zh-CN");
  const [translateTarget, setTranslateTarget] = useState("en");
  const [translating, setTranslating] = useState(false);

  const [sending, setSending] = useState(false);
  const [sendStates, setSendStates] = useState<Record<string, GroupSendState>>(
    {},
  );
  const [sendRun, setSendRun] = useState<{
    total: number;
    done: number;
    succeeded: number;
    failed: number;
    currentLabel: string;
    stopped: boolean;
  } | null>(null);

  const stopRequestedRef = useRef(false);
  const richEditor = useRef<RichEditorHandle>(null);

  useEffect(() => {
    if (!accountId && initialAccountId) {
      setAccountId(initialAccountId);
    } else if (
      accountId &&
      enabledAccounts.length > 0 &&
      !enabledAccounts.some((a) => a.id === accountId)
    ) {
      setAccountId(enabledAccounts[0].id);
    }
  }, [accountId, enabledAccounts, initialAccountId]);

  useEffect(() => {
    let live = true;
    void call<Address[]>("contact_suggestions")
      .then((list) => {
        if (live) setSuggestions(list);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    let live = true;
    void call<BulkSendPreset[]>("get_bulk_send_presets")
      .then((list) => {
        if (!live) return;
        const safeList = Array.isArray(list) ? list : [];
        setPresets(safeList);
        const defaultPreset = safeList.find((p) => p.isDefault);
        if (defaultPreset) {
          applyPresetToState(defaultPreset);
        }
        setPresetsLoaded(true);
      })
      .catch(() => {
        if (live) setPresetsLoaded(true);
      });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    if (!accountId) {
      setSignature(null);
      setSignatureError("");
      return;
    }
    let live = true;
    setSignatureError("");
    void call<MailSignature>("mail_signature", { accountId })
      .then((config) => {
        if (!live) return;
        setSignature((prev) => {
          const next = signatureContent(accountId, config);
          if (prev && prev.accountId === accountId) {
            return { ...next, included: prev.included };
          }
          return next;
        });
      })
      .catch((error) => {
        if (live) setSignatureError(String(error));
      });
    return () => {
      live = false;
    };
  }, [accountId, signatureReload]);

  function applyPresetToState(preset: BulkSendPreset) {
    setActivePresetId(preset.id);
    setGroups(preset.groups.map((g) => ({ ...g })));
    setGlobalCc(preset.globalCc || "");
    setShowGlobalCc(!!preset.globalCc?.trim());
    if (
      preset.accountId &&
      enabledAccounts.some((a) => a.id === preset.accountId)
    ) {
      setAccountId(preset.accountId);
    }
    setEditingGroupId(null);
    setSendStates({});
    setSendRun(null);
  }

  const activePreset = useMemo(
    () => presets.find((p) => p.id === activePresetId) ?? null,
    [presets, activePresetId],
  );

  const isPresetDirty = useMemo(() => {
    if (!activePreset) return false;
    return (
      bulkGroupsSignature(activePreset.groups, activePreset.accountId, activePreset.globalCc) !==
      bulkGroupsSignature(groups, accountId, globalCc)
    );
  }, [activePreset, groups, accountId, globalCc]);

  const totalAddresses = useMemo(() => countBulkAddresses(groups), [groups]);

  const filteredGroups = useMemo(() => {
    const q = groupFilter.trim().toLowerCase();
    return groups
      .map((group, index) => ({ group, index }))
      .filter(({ group, index }) => {
        if (!q) return true;
        const label = (
          group.name || t("bulk.groupDefaultName", { value0: index + 1 })
        ).toLowerCase();
        return (
          label.includes(q) ||
          group.to.toLowerCase().includes(q) ||
          group.cc.toLowerCase().includes(q)
        );
      });
  }, [groups, groupFilter]);

  const failedGroupIds = useMemo(
    () =>
      groups
        .filter((g) => sendStates[g.id]?.status === "failed")
        .map((g) => g.id),
    [groups, sendStates],
  );

  function resetSendProgress() {
    setSendStates({});
    setSendRun(null);
  }

  function applyParsedResult(
    parsed: ReturnType<typeof parseBulkClipboard>,
    mode: "append" | "replace",
  ) {
    if (parsed.groups.length === 0) {
      toast.warning(t("bulk.pasteNoEmails"));
      return;
    }
    const effectiveMode = groups.length === 0 ? "replace" : mode;
    setGroups((prev) =>
      effectiveMode === "replace"
        ? parsed.groups
        : [...prev, ...parsed.groups],
    );
    setEditingGroupId(null);
    resetSendProgress();
    setPasteText("");

    if (parsed.detectedLabelColumn) {
      toast.success(
        t("bulk.pasteSuccessWithLabels", {
          value0: parsed.groups.length,
          value1: parsed.totalAddresses,
        }),
      );
    } else if (parsed.skippedCells > 0) {
      toast.success(
        t("bulk.pasteSuccessSkipped", {
          value0: parsed.groups.length,
          value1: parsed.totalAddresses,
          value2: parsed.skippedCells,
        }),
      );
    } else {
      toast.success(
        t("bulk.pasteSuccess", {
          value0: parsed.groups.length,
          value1: parsed.totalAddresses,
        }),
      );
    }
  }

  function handlePasteCells(event: React.ClipboardEvent<HTMLTextAreaElement>) {
    const htmlData = event.clipboardData.getData("text/html");
    const textData = event.clipboardData.getData("text/plain");
    if (!htmlData && !textData) return;
    const parsed = parseBulkClipboard({ html: htmlData, text: textData });
    if (parsed.groups.length > 0) {
      event.preventDefault();
      applyParsedResult(parsed, importMode);
    }
  }

  function handleManualParse() {
    if (!pasteText.trim()) return;
    applyParsedResult(parseBulkClipboard({ text: pasteText }), importMode);
  }

  function addEmptyGroup() {
    const created: BulkRecipientGroup = {
      id: makeId(),
      name: "",
      to: "",
      cc: "",
    };
    setGroups((prev) => [...prev, created]);
    setEditingGroupId(created.id);
    resetSendProgress();
  }

  function updateGroup(id: string, patch: Partial<BulkRecipientGroup>) {
    setGroups((prev) =>
      prev.map((g) => (g.id === id ? { ...g, ...patch } : g)),
    );
    if (sendRun) {
      setSendStates((prev) => ({ ...prev, [id]: { status: "idle" } }));
    }
  }

  function removeGroup(id: string) {
    setGroups((prev) => prev.filter((g) => g.id !== id));
    if (editingGroupId === id) setEditingGroupId(null);
    setSendStates((prev) => {
      const next = { ...prev };
      delete next[id];
      return next;
    });
  }

  async function clearGroups() {
    if (groups.length === 0) return;
    const ok = await askConfirmation({
      title: t("bulk.clearGroupsTitle"),
      description: t("bulk.clearGroupsDesc", { value0: groups.length }),
      action: t("bulk.clear"),
      destructive: true,
    });
    if (!ok) return;
    setGroups([]);
    setEditingGroupId(null);
    resetSendProgress();
  }

  async function persistPresets(
    nextPresets: BulkSendPreset[],
    successMessage?: string,
  ): Promise<boolean> {
    setSavingPreset(true);
    try {
      await call("save_bulk_send_presets", { presets: nextPresets });
      setPresets(nextPresets);
      if (successMessage) toast.success(successMessage);
      return true;
    } catch (error) {
      toast.error(String(error));
      return false;
    } finally {
      setSavingPreset(false);
    }
  }

  function openSaveAsDialog() {
    setPresetNameInput(
      activePreset ? `${activePreset.name} ${t("bulk.copySuffix")}` : "",
    );
    setPresetDefaultInput(presets.length === 0 || !presets.some((p) => p.isDefault));
    setPresetDialogOpen(true);
  }

  async function handleSavePresetQuick() {
    if (!activePreset) {
      openSaveAsDialog();
      return;
    }
    const now = new Date().toISOString();
    const next = presets.map((p) =>
      p.id === activePreset.id
        ? {
            ...p,
            accountId,
            globalCc: globalCc.trim(),
            groups: groups.map((g) => ({ ...g })),
            updatedAt: now,
          }
        : p,
    );
    await persistPresets(next, t("bulk.presetUpdated", { value0: activePreset.name }));
  }

  async function handleConfirmSaveAs() {
    const trimmed = presetNameInput.trim();
    if (!trimmed) {
      toast.error(t("bulk.presetNameRequired"));
      return;
    }
    const created: BulkSendPreset = {
      id: makeId(),
      name: trimmed,
      accountId,
      globalCc: globalCc.trim(),
      groups: groups.map((g) => ({ ...g })),
      isDefault: presetDefaultInput,
      updatedAt: new Date().toISOString(),
    };
    const next = [
      ...presets.map((p) =>
        presetDefaultInput ? { ...p, isDefault: false } : p,
      ),
      created,
    ];
    const ok = await persistPresets(
      next,
      t("bulk.presetSaved", { value0: trimmed }),
    );
    if (ok) {
      setActivePresetId(created.id);
      setPresetDialogOpen(false);
    }
  }

  async function handleToggleDefaultPreset() {
    if (!activePreset) return;
    const makeDefault = !activePreset.isDefault;
    const next = presets.map((p) => ({
      ...p,
      isDefault: makeDefault ? p.id === activePreset.id : false,
    }));
    await persistPresets(
      next,
      makeDefault
        ? t("bulk.presetSetDefault", { value0: activePreset.name })
        : t("bulk.presetUnsetDefault", { value0: activePreset.name }),
    );
  }

  async function handleDeletePreset() {
    if (!activePreset) return;
    const ok = await askConfirmation({
      title: t("bulk.deletePresetTitle"),
      description: t("bulk.deletePresetDesc", { value0: activePreset.name }),
      action: t("common.delete"),
      destructive: true,
    });
    if (!ok) return;
    const next = presets.filter((p) => p.id !== activePreset.id);
    const saved = await persistPresets(
      next,
      t("bulk.presetDeleted", { value0: activePreset.name }),
    );
    if (saved) setActivePresetId("");
  }

  function handleSelectPreset(nextId: string) {
    if (nextId === "__none__") {
      setActivePresetId("");
      return;
    }
    const preset = presets.find((p) => p.id === nextId);
    if (preset) applyPresetToState(preset);
  }

  function changeFormat(nextFormat: ComposeFormat) {
    if (sending) return;
    const preparedHtml = html || (body ? textToHtml(body) : "");
    const preparedBody = body || (html ? htmlToText(html) : "");
    setMarkdownSource(false);
    if (nextFormat === "plain") {
      setFormat("plain");
      setBody(preparedBody);
      setHtml("");
      setSource("");
    } else if (nextFormat === "rich") {
      setFormat("rich");
      setBody(preparedBody);
      setHtml(preparedHtml || textToHtml(preparedBody));
      setSource("");
    } else {
      const nextSource =
        nextFormat === "html"
          ? preparedHtml || textToHtml(preparedBody)
          : preparedHtml
            ? htmlToMarkdown(preparedHtml)
            : preparedBody;
      const compiled = compileSource(nextSource, nextFormat);
      setFormat(nextFormat);
      setSource(nextSource);
      setBody(compiled.body);
      setHtml(compiled.html);
    }
    setEditorRevision((rev) => rev + 1);
  }

  async function translateBody() {
    if (translating) return;
    if (!aiEnabled) {
      toast.error(t("compose.translateNotConfigured"));
      return;
    }
    const richModeLocal =
      format === "rich" || (format === "markdown" && !markdownSource);
    const plain = richModeLocal
      ? htmlToText(html || "") || body
      : format === "html"
        ? htmlToText(source || html || "") || body
        : format === "markdown"
          ? source || body
          : body;
    const text = plain.trim();
    if (!text) {
      toast.error(t("compose.translateEmptyBody"));
      return;
    }
    setTranslating(true);
    try {
      const config = await call<{ revision: string } | null>(
        "get_translation_settings",
      );
      if (!config)
        throw new Error(t("reader.translation.saveModelConfigurationSettings"));
      const paragraphs = text.split(/\n\s*\n/);
      const parts = paragraphs.map((paragraph, index) => ({
        id: `p${index}_t0`,
        text: paragraph,
      }));
      const translated = await call<{ id: string; text: string }[]>(
        "translate_compose_parts",
        {
          requestId: makeId(),
          revision: config.revision,
          parts,
          sourceLanguage:
            translateSource === "auto"
              ? "the source language (auto-detect)"
              : (translationLanguages[translateSource] ?? translateSource),
          targetLanguage:
            translationLanguages[translateTarget] ?? translateTarget,
        },
      );
      const merged = parts
        .map(
          (part) =>
            translated.find((item) => item.id === part.id)?.text ?? part.text,
        )
        .join("\n\n");
      if (format === "markdown") {
        const compiled = compileSource(merged, "markdown");
        setSource(merged);
        setBody(compiled.body);
        setHtml(compiled.html);
      } else if (format === "html") {
        const nextHtml = textToHtml(merged);
        setSource(nextHtml);
        setBody(merged);
        setHtml(nextHtml);
      } else if (format === "plain") {
        setBody(merged);
        setHtml("");
      } else {
        setBody(merged);
        setHtml(textToHtml(merged));
      }
      setEditorRevision((rev) => rev + 1);
    } catch (error) {
      toast.error(String(error));
    } finally {
      setTranslating(false);
    }
  }

  async function pickAttachments() {
    if (publicPreview || isDemo()) {
      toast.info(t("compose.addRealAttachmentsDesktop"));
      return;
    }
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const paths = await open({ multiple: true, directory: false });
      if (!paths) return;
      const incoming = Array.isArray(paths) ? paths : [paths];
      setAttachments((prev) => mergeAttachmentPaths(prev, incoming));
    } catch (error) {
      toast.error(String(error));
    }
  }

  async function startBulkSend(targetGroupIds?: string[]) {
    if (sending) return;
    if (!accountId || !enabledAccounts.some((a) => a.id === accountId)) {
      toast.error(t("compose.selectSendingAccount"));
      return;
    }
    if (signatureError && signature?.accountId !== accountId) {
      toast.error(t("compose.loadSignatureRetryOmit"));
      return;
    }
    if (signature?.accountId !== accountId) {
      toast.error(t("compose.loadingSenderSignatureWait"));
      return;
    }

    const targets = targetGroupIds
      ? groups.filter((g) => targetGroupIds.includes(g.id))
      : groups;

    if (targets.length === 0) {
      toast.error(t("bulk.noGroupsToSend"));
      return;
    }

    let totalTargetRecipients = 0;
    const preparedTargets: {
      group: BulkRecipientGroup;
      label: string;
      toText: string;
      ccText: string;
    }[] = [];

    for (const group of targets) {
      const idx = groups.findIndex((item) => item.id === group.id);
      const label =
        group.name.trim() || t("bulk.groupDefaultName", { value0: idx + 1 });
      const merged = mergeBulkGroupRecipients(group, globalCc);
      if (merged.invalidTo || merged.to.length === 0) {
        setEditingGroupId(group.id);
        toast.error(t("bulk.invalidGroupTo", { value0: label }));
        return;
      }
      if (merged.invalidCc) {
        setEditingGroupId(group.id);
        toast.error(t("bulk.invalidGroupCc", { value0: label }));
        return;
      }
      totalTargetRecipients += merged.to.length;
      preparedTargets.push({
        group,
        label,
        toText: merged.toText,
        ccText: merged.ccText,
      });
    }

    if (!subject.trim()) {
      const ok = await askConfirmation({
        title: t("compose.emptySubject"),
        description: t("compose.messageNoSubjectSend"),
        action: t("common.continue"),
      });
      if (!ok) return;
    }

    const reminderCheckDraft: Compose = {
      id: "bulk-reminder-check",
      accountId,
      to: preparedTargets[0].toText,
      cc: preparedTargets[0].ccText,
      bcc: "",
      subject,
      body,
      html,
      format,
      source,
      attachments,
      signature,
    };
    const reminder = detectAttachmentReminder(reminderCheckDraft);
    if (reminder && !composeHasIncludedAttachment(reminderCheckDraft)) {
      const ok = await askConfirmation({
        title: t("compose.attachmentReminder"),
        description: t("compose.messageMentionsButNo", {
          value0: reminder.keywords.join(" / "),
        }),
        action: t("common.continue"),
      });
      if (!ok) return;
    }

    const senderAccount = enabledAccounts.find((a) => a.id === accountId)!;
    const confirmed = await askConfirmation({
      title: t("bulk.confirmSendTitle", { value0: preparedTargets.length }),
      description: t("bulk.confirmSendDesc", {
        value0: `${senderAccount.name} <${senderAccount.email}>`,
        value1: preparedTargets.length,
        value2: totalTargetRecipients,
        value3: subject.trim() || t("bulk.untitledSubject"),
        value4: attachments.length,
        value5: (intervalMs / 1000).toFixed(1),
      }),
      action: t("bulk.confirmSendAction"),
    });
    if (!confirmed) return;

    stopRequestedRef.current = false;
    setSending(true);
    setEditingGroupId(null);

    setSendStates((prev) => {
      const next = targetGroupIds ? { ...prev } : {};
      for (const item of preparedTargets) {
        next[item.group.id] = { status: "pending" };
      }
      return next;
    });

    let done = 0;
    let succeeded = 0;
    let failed = 0;
    let stopped = false;

    setSendRun({
      total: preparedTargets.length,
      done: 0,
      succeeded: 0,
      failed: 0,
      currentLabel: preparedTargets[0].label,
      stopped: false,
    });

    for (let i = 0; i < preparedTargets.length; i++) {
      if (stopRequestedRef.current) {
        stopped = true;
        break;
      }
      const item = preparedTargets[i];
      setSendStates((prev) => ({
        ...prev,
        [item.group.id]: { status: "sending" },
      }));
      setSendRun({
        total: preparedTargets.length,
        done,
        succeeded,
        failed,
        currentLabel: item.label,
        stopped: false,
      });

      const resolvedSubject = applyBulkGroupPlaceholders(subject, item.label);
      const resolvedBody = applyBulkGroupPlaceholders(body, item.label);
      const resolvedHtml = html
        ? applyBulkGroupPlaceholders(html, item.label)
        : "";
      const resolvedSource = source
        ? applyBulkGroupPlaceholders(source, item.label)
        : "";

      const itemDraft: Compose = {
        id: makeId(),
        accountId,
        to: item.toText,
        cc: item.ccText,
        bcc: "",
        subject: resolvedSubject,
        body: resolvedBody,
        html: resolvedHtml,
        format,
        source: resolvedSource,
        attachments: [...attachments],
        signature,
      };
      const prepared = prepareCompose(itemDraft, dark, {
        englishQuoteHeader,
        composeDefaults,
      });

      try {
        await call<string>("send_mail", {
          draft: prepared,
          suppressNotification: true,
        });
        succeeded++;
        setSendStates((prev) => ({
          ...prev,
          [item.group.id]: { status: "sent" },
        }));
      } catch (error) {
        failed++;
        setSendStates((prev) => ({
          ...prev,
          [item.group.id]: { status: "failed", error: String(error) },
        }));
      }
      done++;
      setSendRun({
        total: preparedTargets.length,
        done,
        succeeded,
        failed,
        currentLabel: item.label,
        stopped: false,
      });

      if (i < preparedTargets.length - 1 && !stopRequestedRef.current) {
        await abortableSleep(intervalMs, () => stopRequestedRef.current);
      }
    }

    if (stopRequestedRef.current) stopped = true;
    setSendRun({
      total: preparedTargets.length,
      done,
      succeeded,
      failed,
      currentLabel: "",
      stopped,
    });
    setSending(false);
    onSent();

    if (stopped) {
      toast.info(
        t("bulk.sendStoppedToast", {
          value0: succeeded,
          value1: failed,
          value2: preparedTargets.length - done,
        }),
      );
    } else if (failed > 0) {
      toast.warning(
        t("bulk.sendPartialToast", {
          value0: succeeded,
          value1: failed,
        }),
      );
    } else {
      toast.success(t("bulk.sendDoneToast", { value0: succeeded }));
    }
  }

  const formatChoices = {
    plain: { icon: Text, label: t("compose.plainText") },
    rich: { icon: Pilcrow, label: t("compose.richText") },
    markdown: { icon: Code2, label: t("compose.markdown") },
    html: { icon: FileCode2, label: t("compose.htmlSource") },
  };
  const FormatIcon = formatChoices[format].icon;
  const richMode =
    format === "rich" || (format === "markdown" && !markdownSource);
  const sourceMode =
    format === "html" || (format === "markdown" && markdownSource);

  const bodyActions = (
    <div
      className="compose-body-actions"
      role="group"
      aria-label={t("compose.bodyActions")}
    >
      <Select
        value={format}
        onValueChange={(next) => changeFormat(next as ComposeFormat)}
        disabled={sending}
      >
        <Tooltip>
          <TooltipTrigger asChild>
            <SelectTrigger
              aria-label={t("compose.bodyFormat")}
              size="sm"
              className="compose-format-trigger size-8 justify-center border-0 p-0 shadow-none hover:bg-accent"
            >
              <FormatIcon aria-hidden />
            </SelectTrigger>
          </TooltipTrigger>
          <TooltipContent>
            {t("compose.bodyFormat")} · {formatChoices[format].label}
          </TooltipContent>
        </Tooltip>
        <SelectContent position="popper" align="end">
          <SelectGroup>
            {Object.entries(formatChoices).map(([key, choice]) => (
              <SelectOption key={key} value={key}>
                <choice.icon />
                {choice.label}
              </SelectOption>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
      {format === "markdown" && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Toggle
              type="button"
              size="sm"
              aria-label={t("compose.markdownSource")}
              pressed={markdownSource}
              disabled={sending}
              onPressedChange={(pressed) => setMarkdownSource(pressed)}
            >
              <FileCode2 />
            </Toggle>
          </TooltipTrigger>
          <TooltipContent>
            {markdownSource
              ? t("compose.visualEditor")
              : t("compose.markdownSource")}
          </TooltipContent>
        </Tooltip>
      )}
      {aiEnabled && (
        <div className="compose-translate-group">
          <Popover>
            <Tooltip>
              <TooltipTrigger asChild>
                <PopoverTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="compose-translate-lang-trigger"
                    aria-label={t("compose.translateLanguages")}
                    disabled={sending || translating}
                  >
                    <span>{shortLangLabel(translateSource)}</span>
                    <ArrowRight size={10} aria-hidden="true" />
                    <span>{shortLangLabel(translateTarget)}</span>
                  </Button>
                </PopoverTrigger>
              </TooltipTrigger>
              <TooltipContent>{t("compose.translateLanguages")}</TooltipContent>
            </Tooltip>
            <PopoverContent
              align="end"
              sideOffset={6}
              className="compose-translate-popover w-auto p-2"
            >
              <div className="flex items-center gap-1.5">
                <Select
                  value={translateSource}
                  onValueChange={setTranslateSource}
                  disabled={sending || translating}
                >
                  <SelectTrigger
                    size="sm"
                    className="compose-translate-trigger"
                    aria-label={t("compose.translateSource")}
                  >
                    <span>
                      {translateSource === "auto"
                        ? t("compose.translateAutoDetect")
                        : translationLanguages[translateSource]}
                    </span>
                  </SelectTrigger>
                  <SelectContent position="popper" align="end">
                    <SelectGroup>
                      <SelectOption value="auto">
                        {t("compose.translateAutoDetect")}
                      </SelectOption>
                      {Object.entries(translationLanguages).map(
                        ([value, label]) => (
                          <SelectOption key={value} value={value}>
                            {label}
                          </SelectOption>
                        ),
                      )}
                    </SelectGroup>
                  </SelectContent>
                </Select>
                <ArrowRight size={12} aria-hidden="true" />
                <Select
                  value={translateTarget}
                  onValueChange={setTranslateTarget}
                  disabled={sending || translating}
                >
                  <SelectTrigger
                    size="sm"
                    className="compose-translate-trigger"
                    aria-label={t("compose.translateTarget")}
                  >
                    <span>{translationLanguages[translateTarget]}</span>
                  </SelectTrigger>
                  <SelectContent position="popper" align="end">
                    <SelectGroup>
                      {Object.entries(translationLanguages).map(
                        ([value, label]) => (
                          <SelectOption key={value} value={value}>
                            {label}
                          </SelectOption>
                        ),
                      )}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </div>
            </PopoverContent>
          </Popover>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={t("compose.translateBody")}
                disabled={sending || translating}
                onClick={() => void translateBody()}
              >
                {translating ? (
                  <LoaderCircle className="animate-spin" size={14} />
                ) : (
                  <Languages size={14} />
                )}
              </Button>
            </TooltipTrigger>
            <TooltipContent>{t("compose.translateBody")}</TooltipContent>
          </Tooltip>
        </div>
      )}
    </div>
  );

  return (
    <TooltipProvider delayDuration={300}>
      <section className="workspace-panel bulk-workspace">
        <div className="panel-heading">
          <div className="page-title-row">
            <SidebarTrigger
              title={t("app.toggleSidebar")}
              aria-label={t("app.toggleSidebar")}
            />
            <h1>{t("bulk.title")}</h1>
            <Badge variant={groups.length > 0 ? "secondary" : "outline"}>
              {groups.length > 0
                ? t("bulk.summaryBadge", {
                    value0: groups.length,
                    value1: totalAddresses,
                  })
                : t("bulk.emptyBadge")}
            </Badge>
          </div>
          {activePreset && (
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              {activePreset.isDefault && (
                <Badge variant="outline" className="gap-1">
                  <Star size={11} className="fill-current" />
                  {t("bulk.defaultBadge")}
                </Badge>
              )}
              <span>
                {activePreset.name}
                {isPresetDirty ? ` · ${t("bulk.unsavedChanges")}` : ""}
              </span>
            </div>
          )}
        </div>

        <div className="bulk-workspace-grid">
          {/* Left column: Presets, Excel paste importer, and recipient group list */}
          <div className="bulk-groups-pane">
            <div className="bulk-preset-bar">
              <div className="bulk-preset-select">
                <SelectField
                  value={activePresetId || "__none__"}
                  onValueChange={handleSelectPreset}
                  disabled={!presetsLoaded || savingPreset || sending}
                  aria-label={t("bulk.presetSelectLabel")}
                >
                  <SelectOption value="__none__">
                    {t("bulk.noPresetSelected")}
                  </SelectOption>
                  {presets.map((preset) => (
                    <SelectOption key={preset.id} value={preset.id}>
                      {preset.isDefault ? "★ " : ""}
                      {preset.name} ({preset.groups.length})
                    </SelectOption>
                  ))}
                </SelectField>
              </div>
              <div className="bulk-preset-actions">
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant={isPresetDirty ? "default" : "outline"}
                      size="icon-sm"
                      aria-label={t("bulk.savePreset")}
                      disabled={savingPreset || sending}
                      onClick={() => void handleSavePresetQuick()}
                    >
                      <Save size={14} />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>
                    {activePreset
                      ? t("bulk.updatePreset")
                      : t("bulk.savePreset")}
                  </TooltipContent>
                </Tooltip>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={savingPreset || sending}
                  onClick={openSaveAsDialog}
                >
                  {t("bulk.saveAsPreset")}
                </Button>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant={activePreset?.isDefault ? "secondary" : "ghost"}
                      size="icon-sm"
                      aria-label={
                        activePreset?.isDefault
                          ? t("bulk.unsetDefault")
                          : t("bulk.setDefault")
                      }
                      disabled={!activePreset || savingPreset || sending}
                      onClick={() => void handleToggleDefaultPreset()}
                    >
                      <Star
                        size={14}
                        className={
                          activePreset?.isDefault ? "fill-current" : undefined
                        }
                      />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>
                    {activePreset?.isDefault
                      ? t("bulk.unsetDefault")
                      : t("bulk.setDefault")}
                  </TooltipContent>
                </Tooltip>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      aria-label={t("bulk.deletePreset")}
                      disabled={!activePreset || savingPreset || sending}
                      onClick={() => void handleDeletePreset()}
                    >
                      <Trash2 size={14} />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>{t("bulk.deletePreset")}</TooltipContent>
                </Tooltip>
              </div>
            </div>

            <div className="bulk-paste-box">
              <Textarea
                rows={2}
                value={pasteText}
                disabled={sending}
                onChange={(e) => setPasteText(e.target.value)}
                onPaste={handlePasteCells}
                placeholder={t("bulk.pastePlaceholder")}
                aria-label={t("bulk.pastePlaceholder")}
              />
              <div className="bulk-paste-actions">
                <div className="flex items-center gap-1">
                  <Button
                    type="button"
                    size="sm"
                    variant={importMode === "append" ? "secondary" : "ghost"}
                    onClick={() => setImportMode("append")}
                    disabled={sending}
                  >
                    {t("bulk.importAppend")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant={importMode === "replace" ? "secondary" : "ghost"}
                    onClick={() => setImportMode("replace")}
                    disabled={sending}
                  >
                    {t("bulk.importReplace")}
                  </Button>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={sending || !pasteText.trim()}
                  onClick={handleManualParse}
                >
                  {t("bulk.parseButton")}
                </Button>
              </div>
            </div>

            <div className="bulk-group-toolbar">
              <span className="text-xs font-medium text-muted-foreground">
                {t("bulk.groupsHeading", {
                  value0: groups.length,
                  value1: totalAddresses,
                })}
              </span>
              <div className="flex flex-wrap items-center gap-1">
                {groups.length > 0 && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={sending || syncingToContacts}
                    onClick={async () => {
                      setSyncingToContacts(true);
                      try {
                        const activePreset = presets.find(
                          (p) => p.id === activePresetId,
                        );
                        const synced = await call<ContactGroup[]>(
                          "sync_bulk_groups_to_contacts",
                          {
                            extraGroups: groups,
                            extraLabel: activePreset?.name || "",
                          },
                        );
                        toast.success(
                          t("bulk.syncedToContactsToast", {
                            value0: Array.isArray(synced) ? synced.length : 0,
                          }),
                        );
                      } catch (e) {
                        toast.error(String(e));
                      } finally {
                        setSyncingToContacts(false);
                      }
                    }}
                  >
                    <Users size={13} />
                    {t("bulk.syncToContacts")}
                  </Button>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={sending}
                  onClick={addEmptyGroup}
                >
                  <Plus size={13} />
                  {t("bulk.addGroup")}
                </Button>
                {groups.length > 0 && (
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    disabled={sending}
                    onClick={() => void clearGroups()}
                  >
                    {t("bulk.clear")}
                  </Button>
                )}
              </div>
            </div>

            {groups.length > 6 && (
              <div className="bulk-group-search">
                <Search size={13} className="bulk-group-search-icon" />
                <Input
                  value={groupFilter}
                  onChange={(e) => setGroupFilter(e.target.value)}
                  placeholder={t("bulk.searchGroups")}
                  aria-label={t("bulk.searchGroups")}
                  className="pl-7 h-8 text-xs"
                />
              </div>
            )}

            <div className="bulk-group-list" role="list">
              {groups.length === 0 ? (
                <div className="bulk-group-empty">
                  <p>{t("bulk.emptyHintTitle")}</p>
                  <p className="text-xs text-muted-foreground">
                    {t("bulk.emptyHintBody")}
                  </p>
                </div>
              ) : filteredGroups.length === 0 ? (
                <div className="bulk-group-empty">
                  <p className="text-xs text-muted-foreground">
                    {t("bulk.noSearchMatches")}
                  </p>
                </div>
              ) : (
                filteredGroups.map(({ group, index }) => {
                  const isEditing = editingGroupId === group.id;
                  const state = sendStates[group.id] ?? { status: "idle" };
                  const parsedTo = parseAddresses(group.to);
                  const parsedCc = parseAddresses(group.cc);
                  const groupLabel =
                    group.name.trim() ||
                    t("bulk.groupDefaultName", { value0: index + 1 });

                  return (
                    <div
                      key={group.id}
                      role="listitem"
                      className={`bulk-group-card${isEditing ? " is-editing" : ""}${state.status === "failed" ? " is-failed" : state.status === "sent" ? " is-sent" : state.status === "sending" ? " is-sending" : ""}`}
                    >
                      {isEditing ? (
                        <div className="bulk-group-editor">
                          <div className="flex items-center justify-between gap-2">
                            <span className="bulk-group-index">
                              #{index + 1}
                            </span>
                            <Input
                              value={group.name}
                              onChange={(e) =>
                                updateGroup(group.id, { name: e.target.value })
                              }
                              placeholder={t("bulk.groupNamePlaceholder")}
                              className="h-7 text-xs"
                            />
                            <Button
                              type="button"
                              size="sm"
                              variant="secondary"
                              onClick={() => setEditingGroupId(null)}
                            >
                              {t("bulk.doneGroup")}
                            </Button>
                          </div>
                          <div className="bulk-group-editor-field">
                            <Label htmlFor={`bulk-to-${group.id}`}>
                              {t("mail.field.to")}
                            </Label>
                            <RecipientInput
                              id={`bulk-to-${group.id}`}
                              value={group.to}
                              onChange={(to) => updateGroup(group.id, { to })}
                              suggestions={suggestions}
                            />
                          </div>
                          <div className="bulk-group-editor-field">
                            <Label htmlFor={`bulk-cc-${group.id}`}>
                              {t("bulk.groupCc")}
                            </Label>
                            <RecipientInput
                              id={`bulk-cc-${group.id}`}
                              value={group.cc}
                              onChange={(cc) => updateGroup(group.id, { cc })}
                              suggestions={suggestions}
                            />
                          </div>
                        </div>
                      ) : (
                        <>
                          <div className="bulk-group-card-head">
                            <div className="flex min-w-0 items-center gap-1.5">
                              <span className="bulk-group-index">
                                #{index + 1}
                              </span>
                              <span className="bulk-group-title">
                                {groupLabel}
                              </span>
                              <span className="bulk-group-count">
                                {t("bulk.recipientCount", {
                                  value0: parsedTo.length,
                                })}
                              </span>
                            </div>
                            <div className="flex shrink-0 items-center gap-1">
                              {state.status === "pending" && (
                                <Badge variant="outline">
                                  {t("bulk.statusPending")}
                                </Badge>
                              )}
                              {state.status === "sending" && (
                                <Badge variant="secondary" className="gap-1">
                                  <LoaderCircle
                                    size={11}
                                    className="animate-spin"
                                  />
                                  {t("bulk.statusSending")}
                                </Badge>
                              )}
                              {state.status === "sent" && (
                                <Badge variant="secondary" className="gap-1">
                                  <Check size={11} />
                                  {t("bulk.statusSent")}
                                </Badge>
                              )}
                              {state.status === "failed" && (
                                <Tooltip>
                                  <TooltipTrigger asChild>
                                    <Badge variant="destructive">
                                      {t("bulk.statusFailed")}
                                    </Badge>
                                  </TooltipTrigger>
                                  <TooltipContent>{state.error}</TooltipContent>
                                </Tooltip>
                              )}
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon-xs"
                                aria-label={t("bulk.editGroup")}
                                disabled={sending}
                                onClick={() => setEditingGroupId(group.id)}
                              >
                                <Pencil size={12} />
                              </Button>
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon-xs"
                                aria-label={t("common.delete")}
                                disabled={sending}
                                onClick={() => removeGroup(group.id)}
                              >
                                <Trash2 size={12} />
                              </Button>
                            </div>
                          </div>
                          <div className="bulk-group-chips">
                            {parsedTo.length > 0 ? (
                              parsedTo.map((addr) => (
                                <span
                                  key={addr.email.toLowerCase()}
                                  className="bulk-email-chip"
                                  title={formatAddress(addr)}
                                >
                                  {addr.name || addr.email}
                                </span>
                              ))
                            ) : (
                              <span className="text-xs text-muted-foreground">
                                {t("bulk.emptyGroupTo")}
                              </span>
                            )}
                          </div>
                          {parsedCc.length > 0 && (
                            <div className="bulk-group-cc-line">
                              {t("mail.field.cc")}:{" "}
                              {parsedCc.map((a) => a.email).join(", ")}
                            </div>
                          )}
                          {state.status === "failed" && (
                            <div className="bulk-group-error">
                              {state.error}
                            </div>
                          )}
                        </>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </div>

          {/* Right column: Shared email composer */}
          <div className="bulk-editor-pane">
            <div className="bulk-compose-headers">
              <div className="compose-row compose-row-sender">
                <Label htmlFor="bulk-sender">{t("common.from")}</Label>
                {enabledAccounts.length > 0 ? (
                  <SelectField
                    id="bulk-sender"
                    className="compose-sender"
                    value={accountId}
                    disabled={sending}
                    onValueChange={setAccountId}
                  >
                    {enabledAccounts.map((a) => (
                      <SelectOption key={a.id} value={a.id}>
                        {a.name} &lt;{a.email}&gt;
                      </SelectOption>
                    ))}
                  </SelectField>
                ) : (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={onOpenAccountDialog}
                  >
                    {t("account.addAccount")}
                  </Button>
                )}
                {!showGlobalCc && (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="compose-cc-toggle"
                    disabled={sending}
                    onClick={() => setShowGlobalCc(true)}
                  >
                    {t("bulk.globalCc")}
                  </Button>
                )}
              </div>
              {showGlobalCc && (
                <div className="compose-row">
                  <Label htmlFor="bulk-global-cc">{t("bulk.globalCc")}</Label>
                  <RecipientInput
                    id="bulk-global-cc"
                    value={globalCc}
                    onChange={setGlobalCc}
                    suggestions={suggestions}
                  />
                </div>
              )}
              <div className="compose-row">
                <Label htmlFor="bulk-subject">{t("common.subject")}</Label>
                <Input
                  id="bulk-subject"
                  value={subject}
                  disabled={sending}
                  onChange={(e) => setSubject(e.target.value)}
                  placeholder={t("bulk.subjectPlaceholder")}
                />
              </div>
            </div>

            <Card className="compose-body-card bulk-body-card">
              {!richMode && (
                <div className="format-toolbar format-toolbar-plain">
                  {bodyActions}
                </div>
              )}
              <div className="compose-editor bulk-editor-surface">
                {richMode ? (
                  <RichEditorBoundary key={`bulk-${editorRevision}`}>
                    <Suspense
                      fallback={
                        <div className="rich-editor">
                          <div className="format-toolbar">{bodyActions}</div>
                          <div className="editor-loading">
                            <LoaderCircle className="animate-spin" size={18} />
                            {t("compose.loadingEditor")}
                          </div>
                        </div>
                      }
                    >
                      <RichEditor
                        ref={richEditor}
                        dark={dark}
                        showToolbar
                        defaultToolbarExpanded={false}
                        persistToolbarExpanded
                        composeDefaults={composeDefaults}
                        key={`bulk-${format}-${editorRevision}`}
                        body={body}
                        html={html || (body ? textToHtml(body) : "")}
                        disabled={sending}
                        repairDisabled
                        assistantHost={null}
                        bodyActions={bodyActions}
                        onChange={(nextBody, nextHtml) => {
                          setBody(nextBody);
                          setHtml(nextHtml);
                          if (format === "markdown") {
                            setSource(htmlToMarkdown(nextHtml));
                          }
                        }}
                        onBusy={() => {}}
                        readImages={async () => {
                          throw new Error(t("compose.bodyImagesReadCurrent"));
                        }}
                      />
                    </Suspense>
                  </RichEditorBoundary>
                ) : sourceMode ? (
                  <Textarea
                    className="compose-body compose-source"
                    aria-label={
                      format === "markdown"
                        ? t("compose.markdownSource")
                        : t("compose.htmlSource")
                    }
                    spellCheck={false}
                    value={source}
                    disabled={sending}
                    onChange={(e) => {
                      const nextSource = e.target.value;
                      setSource(nextSource);
                      const compiled = compileSource(
                        nextSource,
                        format === "markdown" ? "markdown" : "html",
                      );
                      setBody(compiled.body);
                      setHtml(compiled.html);
                    }}
                  />
                ) : (
                  <Textarea
                    className="compose-body"
                    aria-label={t("common.messageBody")}
                    placeholder={t("bulk.bodyPlaceholder")}
                    value={body}
                    disabled={sending}
                    onChange={(e) => setBody(e.target.value)}
                  />
                )}
              </div>
            </Card>

            {signatureError && (
              <div className="flex items-center gap-2 text-xs text-destructive">
                <span>
                  {t("compose.loadSignatureFailed")}
                  {signatureError}
                </span>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => setSignatureReload((v) => v + 1)}
                >
                  {t("compose.reloadSignature")}
                </Button>
              </div>
            )}

            {attachments.length > 0 && (
              <div className="bulk-attachments">
                {attachments.map((filePath) => (
                  <Badge
                    key={filePath}
                    variant="secondary"
                    className="gap-1.5 py-1 pl-2.5 pr-1"
                  >
                    <Paperclip size={11} />
                    <MiddleTruncateFilename name={filePath.split(/[/\\]/).pop() || filePath} />
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      aria-label={t("compose.removeAttachment")}
                      disabled={sending}
                      onClick={() =>
                        setAttachments((prev) =>
                          prev.filter((p) => p !== filePath),
                        )
                      }
                    >
                      <X size={11} />
                    </Button>
                  </Badge>
                ))}
              </div>
            )}

            {sendRun && (
              <div className="bulk-send-progress" role="status" aria-live="polite">
                <div className="bulk-progress-track">
                  <div
                    className="bulk-progress-fill"
                    style={{
                      width: `${Math.round(
                        (sendRun.done / Math.max(1, sendRun.total)) * 100,
                      )}%`,
                    }}
                  />
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span>
                    {sending
                      ? t("bulk.progressRunning", {
                          value0: sendRun.done + 1,
                          value1: sendRun.total,
                          value2: sendRun.currentLabel,
                        })
                      : sendRun.stopped
                        ? t("bulk.progressStopped", {
                            value0: sendRun.succeeded,
                            value1: sendRun.failed,
                            value2: sendRun.total - sendRun.done,
                          })
                        : t("bulk.progressDone", {
                            value0: sendRun.succeeded,
                            value1: sendRun.failed,
                          })}
                  </span>
                  <div className="flex items-center gap-1.5">
                    {sending ? (
                      <Button
                        type="button"
                        size="sm"
                        variant="destructive"
                        onClick={() => {
                          stopRequestedRef.current = true;
                        }}
                      >
                        <Square size={12} />
                        {t("bulk.stopSending")}
                      </Button>
                    ) : (
                      <>
                        {failedGroupIds.length > 0 && (
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            onClick={() => void startBulkSend(failedGroupIds)}
                          >
                            <RotateCcw size={12} />
                            {t("bulk.retryFailed", {
                              value0: failedGroupIds.length,
                            })}
                          </Button>
                        )}
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          onClick={resetSendProgress}
                        >
                          {t("bulk.resetStatus")}
                        </Button>
                      </>
                    )}
                  </div>
                </div>
              </div>
            )}

            <div className="bulk-footer">
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  disabled={
                    sending ||
                    groups.length === 0 ||
                    enabledAccounts.length === 0
                  }
                  onClick={() => void startBulkSend()}
                >
                  {sending ? (
                    <LoaderCircle size={14} className="animate-spin" />
                  ) : (
                    <Send size={14} />
                  )}
                  {t("bulk.sendButton", { value0: groups.length })}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  disabled={sending}
                  onClick={() => void pickAttachments()}
                >
                  <Paperclip size={14} />
                  {t("compose.addAttachment")}
                </Button>
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <Label
                  htmlFor="bulk-include-signature"
                  className="flex items-center gap-2 text-xs text-muted-foreground"
                >
                  <Switch
                    id="bulk-include-signature"
                    checked={!!signature?.included}
                    disabled={sending || !signature}
                    onCheckedChange={(included) =>
                      setSignature((prev) =>
                        prev ? { ...prev, included } : prev,
                      )
                    }
                  />
                  {t("compose.includeEmailSignature")}
                </Label>
                <SelectField
                  value={String(intervalMs)}
                  disabled={sending}
                  aria-label={t("bulk.pacingLabel")}
                  className="w-[126px]"
                  onValueChange={(next) => setIntervalMs(Number(next))}
                >
                  {PACING_OPTIONS.map((ms) => (
                    <SelectOption key={ms} value={String(ms)}>
                      {t("bulk.pacingOption", {
                        value0: (ms / 1000).toFixed(1),
                      })}
                    </SelectOption>
                  ))}
                </SelectField>
              </div>
            </div>
          </div>
        </div>

        <Dialog open={presetDialogOpen} onOpenChange={setPresetDialogOpen}>
          <DialogContent className="sm:max-w-[420px]">
            <DialogHeader>
              <DialogTitle>{t("bulk.savePresetDialogTitle")}</DialogTitle>
              <DialogDescription>
                {t("bulk.savePresetDialogDesc", { value0: groups.length })}
              </DialogDescription>
            </DialogHeader>
            <div className="flex flex-col gap-3 py-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="bulk-preset-name">
                  {t("bulk.presetNameLabel")}
                </Label>
                <Input
                  id="bulk-preset-name"
                  value={presetNameInput}
                  onChange={(e) => setPresetNameInput(e.target.value)}
                  placeholder={t("bulk.presetNamePlaceholder")}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void handleConfirmSaveAs();
                  }}
                />
              </div>
              <Label
                htmlFor="bulk-preset-default"
                className="flex items-center gap-2 text-sm font-normal"
              >
                <Switch
                  id="bulk-preset-default"
                  checked={presetDefaultInput}
                  onCheckedChange={setPresetDefaultInput}
                />
                {t("bulk.setDefaultOnSave")}
              </Label>
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setPresetDialogOpen(false)}
              >
                {t("common.cancel")}
              </Button>
              <Button
                type="button"
                disabled={savingPreset}
                onClick={() => void handleConfirmSaveAs()}
              >
                {t("bulk.savePreset")}
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>

        {confirmationDialog}
      </section>
    </TooltipProvider>
  );
}
