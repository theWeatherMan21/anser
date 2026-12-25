import { queueSendWithUndo } from "@/lib/send-undo-toast";
import { formatSize } from "@/lib/providers";
import { Card } from "./ui/card";
import { Select, SelectContent, SelectGroup, SelectTrigger } from "./ui/select";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./ui/tooltip";
import { t } from "@/lib/i18n";
import { Alert, AlertDescription } from "./ui/alert";
import { signatureContent } from "@/lib/signatures";
import type { MailSignature } from "@/lib/types";
import { useConfirmation } from "@/hooks/use-confirmation";
import { MiddleTruncateFilename } from "./middle-truncate-filename";
import { MailContent } from "./mail-content";
import { Switch } from "./ui/switch";
import { Label } from "./ui/label";
import { Checkbox } from "./ui/checkbox";
import {
  FieldSet,
  FieldLegend,
  FieldGroup,
  Field,
  FieldContent,
  FieldError,
  FieldLabel,
} from "./ui/field";
import {
  mergeAttachmentPaths,
  insideComposeDrop,
} from "@/lib/compose-attachments";
import {
  composeHasIncludedAttachment,
  detectAttachmentReminder,
} from "@/lib/attachment-reminder";
import { SelectField, SelectOption } from "@/components/ui/select-field";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import {
  Paperclip,
  Send,
  Check,
  X,
  LoaderCircle,
  Maximize2,
  Minimize2,
  Clock3,
  Eye,
  FileCode2,
  Pilcrow,
  Text,
  Code2,
  FileUp,
  Languages,
  ArrowRight,
  Type,
} from "lucide-react";
import { composeShortcut, mailShortcutKeys } from "@/lib/mail-shortcuts";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "./ui/dialog";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "./ui/alert-dialog";
import {
  clampComposeRect,
  composeDirtyFingerprint,
  initialComposeRect,
  persistComposeRect,
  resizeComposeRect,
  resizeCursor,
  type ComposeWindowRect,
  type ResizeEdge,
} from "@/lib/compose-window";
import { Button, ButtonLabel } from "./ui/button";
import { Input } from "./ui/input";
import { Textarea } from "./ui/textarea";
import { Toggle } from "./ui/toggle";
import { call, native, isDemo, publicPreview } from "@/lib/api";
import type { Account, Address, Compose, ForwardFile } from "@/lib/types";
import { useAiEnabled } from "@/hooks/use-ai-preference";
import { translationLanguages } from "@/lib/mail-translation";
import {
  textToHtml,
  htmlToText,
  composeFormat,
  hasDraftContent,
  compileSource,
  htmlToMarkdown,
  prepareCompose,
  prepareEditorCompose,
  type ComposeFormat,
} from "@/lib/compose-format";
import { localDateTime, scheduledIso } from "@/lib/schedule-time";
import { SchedulePicker } from "./schedule-picker";
import { ComposePgpControl } from "./compose-pgp-control";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover";
const RichEditor = lazy(() =>
  import("./rich-editor").then((m) => ({ default: m.RichEditor })),
);
import { RecipientInput, type RecipientFieldName } from "./recipient-input";
import { addressTokens, formatAddress, parseAddresses } from "@/lib/addresses";
import { toast } from "sonner";
import { isImagePath, type BodyImage } from "@/lib/rich-body";
import type { RichEditorHandle } from "./rich-editor";
import { RichEditorBoundary } from "./rich-editor-boundary";
import {
  composePaper,
  type ComposeStyleDefaults,
} from "@/lib/compose-presentation";
type ComposeSession = {
  id: string;
  promise: Promise<string>;
  closing?: Promise<void>;
};

function closeComposeSession(session: ComposeSession) {
  session.closing ??= session.promise
    .then(
      (token) => call<void>("close_compose_session", { id: session.id, token }),
      () => {},
    )
    .catch((error) => {
      session.closing = undefined;
      throw error;
    });
  return session.closing;
}

export function ComposeDialog({
  draft,
  onClose,
  accounts,
  onSent,
  onQueued,
  dark = false,
  englishQuoteHeader = false,
  composeDefaults,
}: {
  draft: Compose | null;
  onClose: () => void;
  accounts: Account[];
  onSent: () => void;
  onQueued?: () => void;
  dark?: boolean;
  englishQuoteHeader?: boolean;
  composeDefaults?: ComposeStyleDefaults;
}) {
  const { askConfirmation, cancelConfirmation, confirmationDialog } =
    useConfirmation();
  const [value, setValue] = useState<Compose | null>(null),
    [saved, setSaved] = useState(false),
    [savingDraft, setSavingDraft] = useState(false),
    [sending, setSending] = useState(false),
    [closing, setClosing] = useState(false),
    [showCc, setShowCc] = useState(false),
    [showBcc, setShowBcc] = useState(false);
  const [signatureError, setSignatureError] = useState("");
  const [fieldErrors, setFieldErrors] = useState<{
    account?: string;
    to?: string;
    cc?: string;
    bcc?: string;
  }>({});
  const [forwardError, setForwardError] = useState("");
  const [forwardLoading, setForwardLoading] = useState(false);
  const [imageLoading, setImageLoading] = useState(false);
  const imageBusy = useRef(false);
  const richEditor = useRef<RichEditorHandle>(null);
  const [markdownSource, setMarkdownSource] = useState(false);
  const [editorRevision, setEditorRevision] = useState(0);
  const aiEnabled = useAiEnabled();
  // 写信翻译：写 A 语言，选好源/目标语言，一键把正文换成目标语言（商务、礼貌）。
  const [translateSource, setTranslateSource] = useState("zh-CN");
  const [translateTarget, setTranslateTarget] = useState("en");
  const [translating, setTranslating] = useState(false);
  const [translateError, setTranslateError] = useState("");
  const [forwardReload, setForwardReload] = useState(0);
  const [sessionReload, setSessionReload] = useState(0);
  const sessionChain = useRef<Promise<void>>(Promise.resolve());
  const session = useRef<ComposeSession | null>(null);
  const dialogElement = useRef<HTMLDivElement>(null);
  const [assistantHost, setAssistantHost] = useState<HTMLDivElement | null>(
    null,
  );
  const interactionLocked = useRef(false);
  interactionLocked.current = sending || closing;
  const [signatureReload, setSignatureReload] = useState(0);
  const [suggestions, setSuggestions] = useState<Address[]>([]);
  const [dismissedAttachmentReminder, setDismissedAttachmentReminder] =
    useState("");
  const [deliveryPreview, setDeliveryPreview] = useState(false);
  const deliveryPreviewTrigger = useRef<HTMLButtonElement>(null);
  const previewContent = useMemo(
    () =>
      deliveryPreview && value
        ? prepareCompose(value, dark, { englishQuoteHeader, composeDefaults })
        : null,
    [dark, deliveryPreview, englishQuoteHeader, composeDefaults, value],
  );
  const [expanded, setExpanded] = useState(false),
    [planning, setPlanning] = useState(false),
    [planTime, setPlanTime] = useState(localDateTime),
    [showFormatBar, setShowFormatBar] = useState(true),
    [closePromptOpen, setClosePromptOpen] = useState(false),
    [windowDragMode, setWindowDragMode] = useState<ResizeEdge | "move" | null>(
      null,
    ),
    [winRect, setWinRect] = useState<ComposeWindowRect>(initialComposeRect);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const requestCloseRef = useRef<(viaShortcut?: boolean) => void>(() => {});
  const persistence = useRef<Promise<void>>(Promise.resolve());
  const closingNow = useRef(false);
  const autosaveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const initialDraftRef = useRef<Compose | null>(null);
  const initialFingerprintRef = useRef<string>("");
  const userEditedRef = useRef(false);
  const existedOnOpenRef = useRef(false);
  const latest = useRef(value);
  latest.current = value;
  useEffect(() => {
    if (!draft?.id || !native || isDemo()) {
      session.current = null;
      return;
    }
    const id = draft.id;
    const promise = sessionChain.current.then(() =>
      call<string>("open_compose_session", { id }),
    );
    const lease = { id, promise };
    session.current = lease;
    sessionChain.current = promise.then(
      () => {},
      () => {},
    );
    return () => {
      sessionChain.current = closeComposeSession(lease).catch(() => {});
    };
  }, [draft?.id, sessionReload]);
  useEffect(() => {
    if (
      (!value?.forwardSource && !value?.externalForwardToken) ||
      value.id !== draft?.id ||
      !native ||
      isDemo()
    )
      return;
    const source = value.forwardSource,
      externalToken = value.externalForwardToken,
      id = value.id,
      lease = session.current;
    if (!lease || lease.id !== id) return;
    let live = true;
    setForwardLoading(true);
    setForwardError("");
    void lease.promise
      .then((token) => {
        if (externalToken)
          return call<ForwardFile[]>("prepare_external_forward_files", {
            id,
            token,
            documentToken: externalToken,
          });
        if (!source) throw new Error(t("compose.forwardSourceUnavailable"));
        return call<ForwardFile[]>("prepare_forward_files", {
          id,
          token,
          source,
        });
      })
      .then((files) => {
        if (!live || closingNow.current || latest.current?.id !== id) return;
        setForwardLoading(false);
        setValue((current) =>
          current?.id === id &&
          (externalToken
            ? current.externalForwardToken === externalToken
            : current.forwardSource?.hash === source?.hash &&
              current.forwardSource?.id === source?.id)
            ? {
                ...current,
                forwardSource: undefined,
                externalForwardToken: undefined,
                forwardFiles: [...(current.forwardFiles || []), ...files],
              }
            : current,
        );
      })
      .catch((error) => {
        if (live && latest.current?.id === id) {
          setForwardLoading(false);
          setForwardError(String(error));
        }
      });
    return () => {
      live = false;
    };
  }, [
    value?.id,
    value?.forwardSource?.id,
    value?.forwardSource?.hash,
    value?.externalForwardToken,
    forwardReload,
    sessionReload,
    draft?.id,
  ]);
  useEffect(() => {
    if (!draft?.id || !native || isDemo()) return;
    const id = draft.id;
    let live = true,
      unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent((event) => {
          if (
            !live ||
            event.payload.type !== "drop" ||
            latest.current?.id !== id ||
            closingNow.current ||
            interactionLocked.current ||
            isDemo()
          )
            return;
          const rect = dialogElement.current?.getBoundingClientRect();
          if (
            !rect ||
            !insideComposeDrop(
              event.payload.position,
              rect,
              window.devicePixelRatio,
            )
          )
            return;
          const paths = event.payload.paths;
          if (paths.some((path) => !path || path.includes("\0"))) {
            toast.error(t("compose.invalidAttachmentPathFile"));
            return;
          }
          const images = paths.filter(isImagePath);
          const embedded =
            images.length &&
            richEditor.current?.insertPaths(images, {
              x: event.payload.position.x / window.devicePixelRatio,
              y: event.payload.position.y / window.devicePixelRatio,
            });
          const attached = embedded
            ? paths.filter((path) => !isImagePath(path))
            : paths;
          if (!attached.length) return;
          setValue((current) =>
            current?.id === id
              ? {
                  ...current,
                  attachments: mergeAttachmentPaths(
                    current.attachments,
                    attached,
                  ),
                }
              : current,
          );
        }),
      )
      .then((stop) => {
        if (!live) stop();
        else unlisten = stop;
      })
      .catch((error) => {
        if (live)
          toast.error(
            t("compose.attachments.dropUnavailable", {
              value0: String(error),
            }),
          );
      });
    return () => {
      live = false;
      unlisten?.();
    };
  }, [draft?.id]);
  const sourceFile = useRef<HTMLInputElement>(null);
  useEffect(() => {
    cancelConfirmation();
    setClosePromptOpen(false);
    closingNow.current = false;
    setClosing(false);
    const prepared =
      draft && composeFormat(draft) === "markdown"
        ? prepareEditorCompose(draft)
        : draft;
    initialDraftRef.current = prepared;
    initialFingerprintRef.current = prepared
      ? composeDirtyFingerprint(prepared)
      : "";
    userEditedRef.current = false;
    existedOnOpenRef.current = false;
    if (prepared?.id) {
      const openId = prepared.id;
      void call<Compose[]>("list_drafts")
        .then((list) => {
          if (latest.current?.id === openId) {
            existedOnOpenRef.current = list.some((d) => d.id === openId);
          }
        })
        .catch(() => {});
    }
    setValue(prepared);
    setWinRect(initialComposeRect());
    setMarkdownSource(false);
    setSaved(false);
    setSavingDraft(false);
    setSignatureError("");
    setForwardError("");
    setForwardLoading(false);
    imageBusy.current = false;
    setImageLoading(false);
    setShowCc(!!draft?.cc);
    setShowBcc(!!draft?.bcc);
    setExpanded(false);
    setPlanning(false);
    setDeliveryPreview(false);
    setPlanTime(localDateTime());
    setDismissedAttachmentReminder("");
  }, [draft, cancelConfirmation]);
  useEffect(() => {
    if (!draft) return;
    const onResize = () => {
      setWinRect((prev) => clampComposeRect(prev));
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, [draft]);
  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
      dragCleanupRef.current = null;
    };
  }, []);
  useEffect(() => {
    if (!native || isDemo()) return;
    const open = !!draft;
    void call<void>("set_compose_open", { open }).catch(() => {});
    return () => {
      if (open) {
        void call<void>("set_compose_open", { open: false }).catch(() => {});
      }
    };
  }, [!!draft]);
  useEffect(() => {
    if (!draft || !native || isDemo()) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen("compose-close-requested", () => {
          if (live) requestCloseRef.current(true);
        }),
      )
      .then((stop) => {
        if (!live) stop();
        else unlisten = stop;
      })
      .catch(() => {});
    return () => {
      live = false;
      unlisten?.();
    };
  }, [!!draft]);
  useEffect(() => {
    if (!value?.accountId || value.signature?.accountId === value.accountId)
      return;
    setSignatureError("");
    const accountId = value.accountId,
      id = value.id;
    let live = true;
    void call<MailSignature>("mail_signature", { accountId })
      .then((config) => {
        if (live)
          setValue((current) => {
            if (current?.id !== id || current.accountId !== accountId) {
              return current;
            }
            const next = {
              ...current,
              signature: signatureContent(accountId, config),
            };
            if (!userEditedRef.current) {
              initialDraftRef.current = next;
              initialFingerprintRef.current = composeDirtyFingerprint(next);
            }
            return next;
          });
      })
      .catch((e) => {
        if (live) setSignatureError(String(e));
      });
    return () => {
      live = false;
    };
  }, [
    value?.id,
    value?.accountId,
    value?.signature?.accountId,
    signatureReload,
  ]);
  useEffect(() => {
    if (!draft) return;
    let live = true;
    void call<Address[]>("contact_suggestions")
      .then((list) => {
        if (live) setSuggestions(list);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [draft?.id]);
  function persist(action: () => Promise<void>) {
    const next = persistence.current.then(action);
    persistence.current = next.catch(() => {});
    return next;
  }
  useEffect(() => {
    if (!value || sending || closing) return;
    setSaved(false);
    if (!hasDraftContent(value) || !userEditedRef.current) {
      setSavingDraft(false);
      return;
    }
    setSavingDraft(true);
    const snapshot = value;
    const t = setTimeout(() => {
      void persist(async () => {
        if (closingNow.current || latest.current?.id !== snapshot.id) return;
        await call("save_draft", { draft: snapshot });
        if (latest.current === snapshot && !closingNow.current) {
          setSavingDraft(false);
          setSaved(true);
        }
      }).catch((e) => {
        if (latest.current?.id === snapshot.id) setSavingDraft(false);
        toast.error(String(e));
      });
    }, 600);
    autosaveTimer.current = t;
    return () => {
      clearTimeout(t);
      if (autosaveTimer.current === t) autosaveTimer.current = null;
    };
  }, [value, sending, closing]);
  function update(p: Partial<Compose>) {
    userEditedRef.current = true;
    setValue((v) => (v ? { ...v, ...p } : null));
  }
  function isDraftDirty(current: Compose | null): boolean {
    if (!current || !userEditedRef.current) return false;
    return composeDirtyFingerprint(current) !== initialFingerprintRef.current;
  }
  function moveRecipient(
    address: Address,
    target: RecipientFieldName,
  ) {
    if (target === "cc") setShowCc(true);
    if (target === "bcc") setShowBcc(true);
    setValue((current) => {
      if (!current) return current;
      const existing = parseAddresses(current[target]);
      if (
        existing.some(
          (a) => a.email.toLowerCase() === address.email.toLowerCase(),
        )
      ) {
        return current;
      }
      userEditedRef.current = true;
      const next = [...existing, address].map(formatAddress).join(", ");
      return { ...current, [target]: next };
    });
  }
  function beginWindowDrag(
    mode: ResizeEdge | "move",
    event: React.PointerEvent<HTMLDivElement>,
    onDragMove: (dx: number, dy: number) => void,
    onDragEnd?: () => void,
  ) {
    event.preventDefault();
    event.stopPropagation();
    dragCleanupRef.current?.();
    const startX = event.clientX;
    const startY = event.clientY;
    const handleEl = event.currentTarget;
    const pointerId = event.pointerId;
    try {
      handleEl.setPointerCapture(pointerId);
    } catch {
      // ignore if capture unavailable (e.g. jsdom / synthetic events)
    }
    document.body.classList.add("compose-window-dragging");
    setWindowDragMode(mode);
    let finished = false;
    const onMove = (ev: PointerEvent) => {
      if (finished) return;
      onDragMove(ev.clientX - startX, ev.clientY - startY);
    };
    const cleanup = (commit: boolean) => {
      if (finished) return;
      finished = true;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      try {
        if (handleEl.hasPointerCapture?.(pointerId)) {
          handleEl.releasePointerCapture(pointerId);
        }
      } catch {
        // ignore
      }
      document.body.classList.remove("compose-window-dragging");
      setWindowDragMode(null);
      if (dragCleanupRef.current === forceCancel) {
        dragCleanupRef.current = null;
      }
      if (commit) onDragEnd?.();
    };
    const onUp = () => cleanup(true);
    const onCancel = () => cleanup(false);
    const forceCancel = () => cleanup(false);
    dragCleanupRef.current = forceCancel;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onCancel);
  }
  function startWindowMove(event: React.PointerEvent<HTMLDivElement>) {
    if (!isFloating || event.button !== 0) return;
    if (
      (event.target as HTMLElement).closest(
        "button, input, select, textarea, [role='button']",
      )
    )
      return;
    const origin = winRect;
    let latestRect = origin;
    beginWindowDrag(
      "move",
      event,
      (dx, dy) => {
        latestRect = clampComposeRect({
          ...origin,
          x: origin.x + dx,
          y: origin.y + dy,
        });
        setWinRect(latestRect);
      },
      () => {
        persistComposeRect(latestRect);
      },
    );
  }
  function startWindowResize(
    edge: ResizeEdge,
    event: React.PointerEvent<HTMLDivElement>,
  ) {
    if (!isFloating || event.button !== 0) return;
    const origin = winRect;
    let latestRect = origin;
    beginWindowDrag(
      edge,
      event,
      (dx, dy) => {
        latestRect = resizeComposeRect(origin, edge, dx, dy);
        setWinRect(latestRect);
      },
      () => {
        persistComposeRect(latestRect);
      },
    );
  }
  const attachmentReminder = useMemo(
    () => (value ? detectAttachmentReminder(value) : null),
    [value],
  );
  const attachmentReminderNeedsConfirmation =
    !!value && !!attachmentReminder && !composeHasIncludedAttachment(value);
  const attachmentReminderVisible =
    attachmentReminderNeedsConfirmation &&
    dismissedAttachmentReminder !== attachmentReminder.key;
  async function close(mode: "save" | "discard" | "keep" = "save") {
    if (sending || closingNow.current) return;
    if (imageBusy.current) {
      toast.info(t("compose.bodyImagesLoadingWait"));
      return;
    }
    const current = latest.current;
    setClosePromptOpen(false);
    closingNow.current = true;
    setClosing(true);
    if (autosaveTimer.current) {
      clearTimeout(autosaveTimer.current);
      autosaveTimer.current = null;
    }
    try {
      if (current) {
        if (mode === "save") {
          await persist(async () => {
            if (hasDraftContent(current))
              await call("save_draft", { draft: current });
            else await call("delete_draft", { id: current.id });
          });
        } else if (mode === "discard") {
          const initial = initialDraftRef.current;
          const existed = existedOnOpenRef.current;
          await persist(async () => {
            if (existed && initial && hasDraftContent(initial)) {
              await call("save_draft", { draft: initial });
            } else {
              await call("delete_draft", { id: current.id });
            }
          });
        } else {
          // Unmodified close via Alt+W: remove empty drafts if existed, never create a stray draft
          if (!hasDraftContent(current) && existedOnOpenRef.current) {
            await persist(async () => {
              await call("delete_draft", { id: current.id });
            });
          } else {
            await persistence.current;
          }
        }
      }
      const lease = session.current;
      if (native && !isDemo() && lease && current && lease.id === current.id) {
        await closeComposeSession(lease);
      }
      onClose();
    } catch (e) {
      toast.error(
        t("compose.failed", {
          value0:
            current && !hasDraftContent(current)
              ? t("compose.discardingEmptyMessage")
              : t("compose.saveDraft"),
          value1: e,
        }),
      );
    } finally {
      closingNow.current = false;
      setClosing(false);
    }
  }
  function requestClose(viaShortcut = false) {
    if (sending || closingNow.current) return;
    if (imageBusy.current) {
      toast.info(t("compose.bodyImagesLoadingWait"));
      return;
    }
    const current = latest.current;
    if (current && isDraftDirty(current) && hasDraftContent(current)) {
      setClosePromptOpen(true);
      return;
    }
    void close(viaShortcut ? "keep" : "save");
  }
  requestCloseRef.current = requestClose;
  async function valid() {
    if (imageBusy.current) {
      toast.error(t("compose.bodyImagesLoadingWaitSending"));
      return false;
    }
    if (forwardLoading || value?.forwardSource || value?.externalForwardToken) {
      toast.error(t("compose.originalAttachmentsNotReady"));
      return false;
    }
    if (!value?.accountId || !value.to.trim()) {
      const message = t("compose.selectSendingAccountEnter");
      setFieldErrors(
        !value?.accountId ? { account: message } : { to: message },
      );
      document
        .getElementById(!value?.accountId ? "compose-sender" : "to")
        ?.focus();
      toast.error(message);
      return false;
    }
    if (value.signature?.accountId !== value.accountId) {
      toast.error(
        signatureError
          ? t("compose.loadSignatureRetryOmit")
          : t("compose.loadingSenderSignatureWait"),
      );
      return false;
    }
    for (const [key, id, name, addresses] of [
      ["to", "to", t("mail.field.to"), value.to],
      ["cc", "cc", t("mail.field.cc"), value.cc],
      ["bcc", "bcc", t("compose.bcc"), value.bcc],
    ] as const) {
      if (
        addressTokens(addresses).filter(Boolean).length !==
        parseAddresses(addresses).length
      ) {
        const message = t("compose.containsInvalidEmailAddress", {
          value0: name,
        });
        setFieldErrors({ [key]: message });
        if (key === "cc") setShowCc(true);
        if (key === "bcc") setShowBcc(true);
        requestAnimationFrame(() => document.getElementById(id)?.focus());
        toast.error(message);
        return false;
      }
    }
    setFieldErrors({});
    if (
      !value.subject.trim() &&
      !(await askConfirmation({
        title: t("compose.emptySubject"),
        description: t("compose.messageNoSubjectSend"),
        action: t("common.continue"),
      }))
    )
      return false;
    if (
      attachmentReminderNeedsConfirmation &&
      !(await askConfirmation({
        title: t("compose.attachmentReminder"),
        description: t("compose.messageMentionsButNo", {
          value0: attachmentReminder.keywords.join(" / "),
        }),
        action: t("common.continue"),
      }))
    )
      return false;
    return true;
  }
  async function queue() {
    const draftId = value?.id;
    if (!(await valid()) || !draftId || latest.current?.id !== draftId) return;
    setSending(true);
    try {
      await persistence.current;
      const queuedDraft = prepareCompose(latest.current, dark, {
        englishQuoteHeader,
        composeDefaults,
      });
      await queueSendWithUndo(queuedDraft, onSent);
      onSent();
      onQueued?.();
      onClose();
    } catch (e) {
      toast.error(String(e), { duration: 10000 });
    } finally {
      setSending(false);
    }
  }
  async function schedule(selectedTime = planTime) {
    const draftId = value?.id;
    if (!(await valid()) || !draftId || latest.current?.id !== draftId) return;
    let scheduledAt: string;
    try {
      scheduledAt = scheduledIso(selectedTime);
    } catch (e) {
      toast.error(String(e));
      return;
    }
    setSending(true);
    try {
      await persistence.current;
      await call("schedule_mail", {
        draft: prepareCompose(latest.current, dark, {
          englishQuoteHeader,
          composeDefaults,
        }),
        scheduledAt,
      });
      toast.success(
        isDemo()
          ? t("compose.demoScheduleSavedNo")
          : t("compose.scheduleSavedEditCancel"),
      );
      onSent();
      onClose();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSending(false);
    }
  }
  function changeFormat(format: ComposeFormat) {
    if (!value || imageBusy.current) return;
    const prepared = prepareEditorCompose(value);
    setMarkdownSource(false);
    if (format === "plain")
      update({ format, body: prepared.body, html: "", source: "" });
    else if (format === "rich")
      update({
        format,
        body: prepared.body,
        html: prepared.html || textToHtml(prepared.body),
        source: "",
      });
    else {
      const source =
        format === "html"
          ? prepared.html || textToHtml(prepared.body)
          : prepared.html
            ? htmlToMarkdown(prepared.html)
            : prepared.body;
      update({ format, source, ...compileSource(source, format) });
    }
  }
  async function importSource(file: File) {
    const id = latest.current?.id;
    if (publicPreview || !id || imageBusy.current || interactionLocked.current)
      return;
    try {
      if (file.size > 10 * 1024 * 1024)
        throw new Error(t("compose.bodyFileExceedsMb"));
      const source = await file.text();
      if (
        id !== latest.current?.id ||
        interactionLocked.current ||
        imageBusy.current
      )
        return;
      const format = /\.html?$/i.test(file.name) ? "html" : "markdown";
      setMarkdownSource(false);
      setEditorRevision((revision) => revision + 1);
      update({ format, source, ...compileSource(source, format) });
      toast.success(t("compose.imported", { value0: file.name }));
    } catch (e) {
      toast.error(String(e));
    }
  }
  function closeDeliveryPreview() {
    setDeliveryPreview(false);
    deliveryPreviewTrigger.current?.focus({ preventScroll: true });
  }
  const format = value ? composeFormat(value) : "plain";
  const hasContent = !!value && hasDraftContent(value);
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
  async function translateBody() {
    if (translating) return;
    // 这两个提前返回以前是静默的：爹地点了按钮，屏幕上什么都不会发生，
    // 报错只写进按钮的 tooltip（hover 才看得见）。现在全部给可见反馈。
    if (!aiEnabled) {
      const message = t("compose.translateNotConfigured");
      setTranslateError(message);
      toast.error(message);
      return;
    }
    if (!value) {
      const message = t("compose.translateEmptyBody");
      setTranslateError(message);
      toast.error(message);
      return;
    }
    const plain = richMode
      ? htmlToText(value.html || "") || value.body
      : format === "html"
        ? htmlToText(value.source || value.html || "") || value.body
        : format === "markdown"
          ? value.source || value.body
          : value.body;
    const text = plain.trim();
    if (!text) {
      const message = t("compose.translateEmptyBody");
      setTranslateError(message);
      toast.error(message);
      return;
    }
    const requestDraftId = value.id;
    const requestFormat = format;
    setTranslating(true);
    setTranslateError("");
    try {
      const config = await call<{ revision: string } | null>(
        "get_translation_settings",
      );
      if (latest.current?.id !== requestDraftId) return;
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
          requestId: crypto.randomUUID(),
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
      // 防止异步翻译返回时草稿已切换或关闭，误覆盖另一封邮件正文。
      if (latest.current?.id !== requestDraftId) return;
      const merged = parts
        .map(
          (part) =>
            translated.find((item) => item.id === part.id)?.text ?? part.text,
        )
        .join("\n\n");
      if (requestFormat === "markdown") {
        update({ source: merged, ...compileSource(merged, "markdown") });
      } else if (requestFormat === "html") {
        const translatedHtml = textToHtml(merged);
        update({ source: translatedHtml, body: merged, html: translatedHtml });
      } else if (requestFormat === "plain") {
        update({ body: merged, html: "" });
      } else {
        update({ body: merged, html: textToHtml(merged) });
      }
      setEditorRevision((revision) => revision + 1);
    } catch (error) {
      if (latest.current?.id !== requestDraftId) return;
      // A failed translation used to only set the tooltip text of the toolbar
      // button, which reads as "nothing happened" when the button is a glyph.
      setTranslateError(String(error));
      toast.error(String(error));
    } finally {
      setTranslating(false);
    }
  }
  const bodyActions = (
    <div
      className="compose-body-actions"
      role="group"
      aria-label={t("compose.bodyActions")}
    >
      <Select
        value={format}
        onValueChange={(next) => changeFormat(next as ComposeFormat)}
        disabled={sending || closing || imageLoading}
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
              id="compose-markdown-source"
              type="button"
              size="sm"
              aria-label={t("compose.markdownSource")}
              pressed={markdownSource}
              disabled={sending || closing || imageLoading}
              onPressedChange={(pressed) => {
                richEditor.current?.closeAssistant();
                setMarkdownSource(pressed);
                requestAnimationFrame(() => {
                  dialogElement.current
                    ?.querySelector<HTMLElement>("#compose-markdown-source")
                    ?.focus({ preventScroll: true });
                });
              }}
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
                    disabled={sending || closing || translating}
                  >
                    <span>
                      {translateSource === "auto"
                        ? "Auto"
                        : translateSource === "zh-CN"
                          ? "简"
                          : translateSource === "zh-TW"
                            ? "繁"
                            : translateSource === "ja"
                              ? "日"
                              : "EN"}
                    </span>
                    <ArrowRight size={10} aria-hidden="true" />
                    <span>
                      {translateTarget === "zh-CN"
                        ? "简"
                        : translateTarget === "zh-TW"
                          ? "繁"
                          : translateTarget === "ja"
                            ? "日"
                            : "EN"}
                    </span>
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
                  disabled={sending || closing || translating}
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
                  disabled={sending || closing || translating}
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
                disabled={sending || closing || translating || publicPreview}
                onClick={() => void translateBody()}
              >
                {translating ? (
                  <LoaderCircle className="animate-spin" aria-hidden="true" />
                ) : (
                  <Languages aria-hidden="true" />
                )}
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {translateError || t("compose.translateBody")}
            </TooltipContent>
            {translateError ? (
              <span className="compose-translate-error" role="alert">
                {translateError}
              </span>
            ) : null}
          </Tooltip>
        </div>
      )}
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            ref={deliveryPreviewTrigger}
            aria-label={t("compose.sendPreview")}
            aria-expanded={deliveryPreview}
            aria-controls={
              deliveryPreview ? "compose-delivery-preview" : undefined
            }
            onClick={() => {
              if (deliveryPreview) closeDeliveryPreview();
              else {
                richEditor.current?.closeAssistant();
                setDeliveryPreview(true);
              }
            }}
          >
            <Eye />
          </Button>
        </TooltipTrigger>
        <TooltipContent>{t("compose.sendPreview")}</TooltipContent>
      </Tooltip>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("compose.importBody")}
            disabled={publicPreview}
            onClick={() => sourceFile.current?.click()}
          >
            <FileUp />
          </Button>
        </TooltipTrigger>
        <TooltipContent>{t("compose.importBody")}</TooltipContent>
      </Tooltip>
    </div>
  );
  useEffect(() => {
    if (!draft || !value) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat) return;
      if (interactionLocked.current) return;
      const action = composeShortcut(event);
      if (!action) return;
      const overlayOpen = !!document.querySelector(
        '[role="alertdialog"], [role="menu"], [role="listbox"]',
      );
      if (action === "close") {
        event.preventDefault();
        event.stopPropagation();
        if (!overlayOpen) requestClose(true);
        return;
      }
      if (overlayOpen) return;
      if (action === "send") {
        const current = latest.current;
        if (
          !current ||
          !native ||
          isDemo() ||
          forwardLoading ||
          imageBusy.current ||
          current.forwardSource ||
          current.externalForwardToken
        )
          return;
        event.preventDefault();
        void queue();
      } else if (action === "saveDraft") {
        const current = latest.current;
        if (!current) return;
        event.preventDefault();
        if (autosaveTimer.current) {
          clearTimeout(autosaveTimer.current);
          autosaveTimer.current = null;
        }
        if (!hasDraftContent(current)) return;
        void persist(async () => {
          if (closingNow.current || latest.current?.id !== current.id) return;
          await call("save_draft", { draft: current });
          if (latest.current?.id === current.id && !closingNow.current) {
            setSaved(true);
            toast.success(t("compose.shortcut.savedDraft"));
          }
        }).catch((e) => toast.error(String(e)));
      } else if (action === "attach") {
        event.preventDefault();
        void attach();
      } else if (action === "toggleFormat") {
        const current = latest.current;
        if (!current || imageBusy.current) return;
        event.preventDefault();
        const nextFormat = composeFormat(current) === "plain" ? "rich" : "plain";
        changeFormat(nextFormat);
      } else if (action === "toggleBcc") {
        event.preventDefault();
        if (!showCc && !showBcc) {
          setShowCc(true);
          setShowBcc(true);
          requestAnimationFrame(() => document.getElementById("cc")?.focus());
        } else if (showCc && !showBcc) {
          setShowBcc(true);
          requestAnimationFrame(() => document.getElementById("bcc")?.focus());
        } else {
          setShowCc(!!latest.current?.cc);
          setShowBcc(!!latest.current?.bcc);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  });
  async function attach() {
    if (!native || isDemo()) {
      toast.info(t("compose.addRealAttachmentsDesktop"));
      return;
    }
    const id = latest.current?.id;
    if (!id || closingNow.current || interactionLocked.current) return;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const paths = await open({ multiple: true, directory: false });
      if (
        paths &&
        latest.current?.id === id &&
        !closingNow.current &&
        !interactionLocked.current
      ) {
        const incoming = Array.isArray(paths) ? paths : [paths];
        setValue((current) =>
          current?.id === id
            ? {
                ...current,
                attachments: mergeAttachmentPaths(
                  current.attachments,
                  incoming,
                ),
              }
            : current,
        );
      }
    } catch (error) {
      toast.error(t("compose.addAttachmentFailed", { value0: String(error) }));
    }
  }
  const hasSidePanel = deliveryPreview || (assistantHost?.childElementCount ?? 0) > 0;
  const isFloating = !expanded && !hasSidePanel;
  const floatingStyle = isFloating
    ? ({
        left: `${winRect.x}px`,
        top: `${winRect.y}px`,
        width: `${winRect.width}px`,
        height: `${winRect.height}px`,
      } as React.CSSProperties)
    : undefined;
  return (
    <Dialog
      open={!!draft}
      modal={false}
      onOpenChange={(v) => {
        if (!v) requestClose(true);
      }}
    >
      <DialogContent
        floating={isFloating}
        showOverlay={false}
        data-tauri-drag-region="false"
        style={floatingStyle}
        className={`compose-workspace compose-apple-window${isFloating ? " compose-floating" : ""}${expanded ? " compose-expanded" : ""}`}
        showCloseButton={false}
        onInteractOutside={(e) => e.preventDefault()}
        onPointerDownOutside={(e) => e.preventDefault()}
        onFocusOutside={(e) => e.preventDefault()}
        onEscapeKeyDown={(e) => {
          if (
            e.isComposing ||
            sending ||
            closing ||
            closePromptOpen ||
            (!deliveryPreview && richEditor.current?.closeAssistant())
          )
            e.preventDefault();
          else if (deliveryPreview) {
            e.preventDefault();
            closeDeliveryPreview();
          } else if (expanded) {
            e.preventDefault();
            setExpanded(false);
          } else if (latest.current && isDraftDirty(latest.current) && hasDraftContent(latest.current)) {
            e.preventDefault();
            setClosePromptOpen(true);
          }
        }}
      >
        {windowDragMode && (
          <div
            className="compose-drag-shield"
            style={{ cursor: resizeCursor(windowDragMode) }}
            aria-hidden="true"
          />
        )}
        {isFloating && (
          <>
            {(["n", "s", "e", "w", "ne", "nw", "se", "sw"] as const).map(
              (edge) => (
                <div
                  key={edge}
                  data-resize-edge={edge}
                  data-tauri-drag-region="false"
                  className={`compose-resize-handle compose-resize-handle-${edge}`}
                  onPointerDown={(e) => startWindowResize(edge, e)}
                />
              ),
            )}
          </>
        )}
        <div className="compose-dialog" ref={dialogElement}>
          <DialogHeader>
            <div
              className="compose-heading"
              onPointerDown={startWindowMove}
              onDoubleClick={(e) => {
                if ((e.target as HTMLElement).closest("button")) return;
                setExpanded((prev) => !prev);
              }}
            >
              <DialogTitle>
                {draft?.subject.startsWith("Re:")
                  ? t("compose.replyMessage")
                  : draft?.subject.startsWith("Fwd:")
                    ? t("compose.forwardMessage")
                    : t("compose.compose")}
              </DialogTitle>
              <div className="compose-heading-actions">
                {richMode && (
                  <Toggle
                    size="sm"
                    className="compose-format-toggle"
                    pressed={showFormatBar}
                    aria-label={t("compose.toolbar.toggleFormatBar")}
                    title={t("compose.toolbar.toggleFormatBar")}
                    onPressedChange={setShowFormatBar}
                  >
                    <Type className="size-3.5" />
                    <span>{t("compose.toolbar.formatBarAa")}</span>
                  </Toggle>
                )}
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label={
                    expanded
                      ? t("compose.restoreComposeWindow")
                      : t("compose.expandComposeWindow")
                  }
                  onClick={() => setExpanded(!expanded)}
                >
                  {expanded ? <Minimize2 size={17} /> : <Maximize2 size={17} />}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  title={`${t("compose.closeWindow")} · ${mailShortcutKeys.closeCompose}`}
                  aria-label={
                    hasContent
                      ? t("compose.saveDraftClose")
                      : t("compose.discardEmptyMessage")
                  }
                  disabled={sending || closing || imageLoading}
                  onClick={() => requestClose(false)}
                >
                  <X size={18} />
                </Button>
              </div>
            </div>
            <DialogDescription className="sr-only">
              {t("compose.messagesContentSavedDrafts")}
            </DialogDescription>
          </DialogHeader>
          {value && (
            <>
              <fieldset
                className="compose-fields"
                disabled={sending || closing}
              >
                <div className="compose-fields-layout">
                  <div className="compose-row">
                    <Label htmlFor="to">{t("mail.field.to")}</Label>
                    <RecipientInput
                      id="to"
                      fieldName="to"
                      autoFocus
                      value={value.to}
                      ariaInvalid={!!fieldErrors.to}
                      ariaDescribedBy={
                        fieldErrors.to ? "compose-to-error" : undefined
                      }
                      onChange={(to) => {
                        setFieldErrors((prev) => ({ ...prev, to: undefined }));
                        update({ to });
                      }}
                      onMoveAddress={moveRecipient}
                      suggestions={suggestions}
                    />
                    {(!showCc || !showBcc) && (
                      <Button
                        variant="ghost"
                        type="button"
                        className="text-link"
                        onClick={() => {
                          if (!showCc && !showBcc) {
                            setShowCc(true);
                            requestAnimationFrame(() =>
                              document.getElementById("cc")?.focus(),
                            );
                          } else if (!showBcc) {
                            setShowBcc(true);
                            requestAnimationFrame(() =>
                              document.getElementById("bcc")?.focus(),
                            );
                          }
                        }}
                      >
                        {showCc && !showBcc
                          ? t("compose.bcc")
                          : t("compose.ccBcc")}
                      </Button>
                    )}
                  </div>
                  {fieldErrors.to && (
                    <FieldError id="compose-to-error" className="px-4 text-xs">
                      {fieldErrors.to}
                    </FieldError>
                  )}
                  {(showCc || !!value.cc) && (
                    <>
                      <div className="compose-row">
                        <Label htmlFor="cc">{t("mail.field.cc")}</Label>
                        <RecipientInput
                          id="cc"
                          fieldName="cc"
                          value={value.cc}
                          ariaInvalid={!!fieldErrors.cc}
                          ariaDescribedBy={
                            fieldErrors.cc ? "compose-cc-error" : undefined
                          }
                          onChange={(cc) => {
                            setFieldErrors((prev) => ({
                              ...prev,
                              cc: undefined,
                            }));
                            update({ cc });
                          }}
                          onMoveAddress={moveRecipient}
                          suggestions={suggestions}
                        />
                      </div>
                      {fieldErrors.cc && (
                        <FieldError
                          id="compose-cc-error"
                          className="px-4 text-xs"
                        >
                          {fieldErrors.cc}
                        </FieldError>
                      )}
                    </>
                  )}
                  {(showBcc || !!value.bcc) && (
                    <>
                      <div className="compose-row">
                        <Label htmlFor="bcc">{t("compose.bcc")}</Label>
                        <RecipientInput
                          id="bcc"
                          fieldName="bcc"
                          value={value.bcc}
                          ariaInvalid={!!fieldErrors.bcc}
                          ariaDescribedBy={
                            fieldErrors.bcc ? "compose-bcc-error" : undefined
                          }
                          onChange={(bcc) => {
                            setFieldErrors((prev) => ({
                              ...prev,
                              bcc: undefined,
                            }));
                            update({ bcc });
                          }}
                          onMoveAddress={moveRecipient}
                          suggestions={suggestions}
                        />
                      </div>
                      {fieldErrors.bcc && (
                        <FieldError
                          id="compose-bcc-error"
                          className="px-4 text-xs"
                        >
                          {fieldErrors.bcc}
                        </FieldError>
                      )}
                    </>
                  )}
                  <div className="compose-row">
                    <Label htmlFor="subject">{t("common.subject")}</Label>
                    <Input
                      id="subject"
                      value={value.subject}
                      onChange={(e) => update({ subject: e.target.value })}
                      placeholder={t("compose.giveMessageSubject")}
                    />
                  </div>
                  <div className="compose-row compose-row-sender">
                    <Label htmlFor="compose-sender">{t("common.from")}</Label>
                    <SelectField
                      id="compose-sender"
                      className="compose-sender"
                      value={value.accountId}
                      aria-invalid={!!fieldErrors.account || undefined}
                      aria-describedby={
                        fieldErrors.account ? "compose-sender-error" : undefined
                      }
                      onValueChange={(accountId) => {
                        setFieldErrors((prev) => ({
                          ...prev,
                          account: undefined,
                        }));
                        update({ accountId });
                      }}
                    >
                      <SelectOption value="" disabled>
                        {t("compose.selectSendingAccount")}
                      </SelectOption>
                      {accounts
                        .filter((a) => a.enabled)
                        .map((a) => (
                          <SelectOption key={a.id} value={a.id}>
                            {a.name} &lt;{a.email}&gt;
                          </SelectOption>
                        ))}
                    </SelectField>
                  </div>
                  {fieldErrors.account && (
                    <FieldError
                      id="compose-sender-error"
                      className="px-4 text-xs"
                    >
                      {fieldErrors.account}
                    </FieldError>
                  )}
                  <TooltipProvider delayDuration={300}>
                    <Card className="compose-body-card">
                      {!richMode && (
                        <div className="format-toolbar format-toolbar-plain">
                          {format === "plain" && (
                            <Button
                              type="button"
                              variant="outline"
                              size="sm"
                              className="compose-enable-rich-btn"
                              disabled={sending || closing || imageLoading}
                              onClick={() => changeFormat("rich")}
                            >
                              <Type className="size-3.5" />
                              {t("compose.switchToRichText")}
                            </Button>
                          )}
                          {bodyActions}
                        </div>
                      )}
                      <div className="compose-editor">
                        {richMode ? (
                          <RichEditorBoundary
                            key={`${value.id}-${editorRevision}`}
                          >
                            <Suspense
                              fallback={
                                <div className="rich-editor">
                                  <div className="format-toolbar">
                                    {bodyActions}
                                  </div>
                                  <div className="editor-loading">
                                    <LoaderCircle
                                      className="animate-spin"
                                      size={18}
                                    />
                                    {t("compose.loadingEditor")}
                                  </div>
                                </div>
                              }
                            >
                              <RichEditor
                                ref={richEditor}
                                dark={dark}
                                showToolbar={showFormatBar}
                                defaultToolbarExpanded={false}
                                persistToolbarExpanded
                                composeDefaults={composeDefaults}
                                key={`${value.id}-${format}`}
                                body={value.body}
                                html={
                                  value.html ||
                                  (value.body ? textToHtml(value.body) : "")
                                }
                                disabled={sending || closing}
                                repairDisabled={
                                  planning ||
                                  imageLoading ||
                                  forwardLoading ||
                                  !!value.forwardSource ||
                                  !!value.externalForwardToken ||
                                  !!value.pgpEncrypt
                                }
                                assistantHost={
                                  value.pgpEncrypt ? null : assistantHost
                                }
                                onOpenAssistant={() =>
                                  setDeliveryPreview(false)
                                }
                                bodyActions={bodyActions}
                                onChange={(body, html) => {
                                  if (format === "markdown")
                                    update({
                                      body,
                                      html,
                                      source: htmlToMarkdown(html),
                                    });
                                  else update({ body, html });
                                }}
                                onBusy={(busy) => {
                                  imageBusy.current = busy;
                                  setImageLoading(busy);
                                }}
                                readImages={async (paths) => {
                                  const id = value.id;
                                  const lease = session.current;
                                  if (
                                    !native ||
                                    isDemo() ||
                                    !lease ||
                                    lease.id !== id ||
                                    interactionLocked.current
                                  )
                                    throw new Error(
                                      t("compose.bodyImagesReadCurrent"),
                                    );
                                  const token = await lease.promise;
                                  if (
                                    latest.current?.id !== id ||
                                    closingNow.current ||
                                    interactionLocked.current
                                  )
                                    throw new Error(
                                      t("compose.windowClosedSubmitted"),
                                    );
                                  return call<BodyImage[]>("read_body_images", {
                                    id,
                                    token,
                                    paths,
                                  });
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
                            placeholder={
                              format === "markdown"
                                ? t("compose.headingSupportsBoldLists")
                                : t("compose.pasteCompleteHtmlDocument")
                            }
                            value={value.source ?? ""}
                            onChange={(e) =>
                              update({
                                source: e.target.value,
                                ...compileSource(
                                  e.target.value,
                                  format === "markdown" ? "markdown" : "html",
                                ),
                              })
                            }
                          />
                        ) : (
                          <Textarea
                            className="compose-body"
                            aria-label={t("common.messageBody")}
                            placeholder={t("compose.startGreeting")}
                            value={value.body}
                            onChange={(e) => update({ body: e.target.value })}
                          />
                        )}
                      </div>
                      <Input
                        ref={sourceFile}
                        type="file"
                        accept=".html,.htm,.md,.markdown"
                        className="sr-only"
                        aria-label={t("compose.importBodyFile")}
                        disabled={publicPreview}
                        onChange={(e) => {
                          const file = e.target.files?.[0];
                          e.target.value = "";
                          if (file) void importSource(file);
                        }}
                      />
                    </Card>
                  </TooltipProvider>
                  <div className="compose-body-details">
                    {signatureError && (
                      <Alert variant="destructive" className="mx-6 w-auto">
                        <AlertDescription className="flex flex-wrap items-center gap-2">
                          <span className="text-sm text-destructive">
                            {t("compose.loadSignatureFailed")}
                            {signatureError}
                          </span>
                          <Button
                            variant="outline"
                            size="sm"
                            onClick={() => setSignatureReload((v) => v + 1)}
                          >
                            {t("compose.reloadSignature")}
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            onClick={() => {
                              setSignatureError("");
                              update({
                                signature: {
                                  accountId: value.accountId,
                                  included: false,
                                  body: "",
                                  html: "",
                                },
                              });
                            }}
                          >
                            {t("compose.omitSignatureMessage")}
                          </Button>
                        </AlertDescription>
                      </Alert>
                    )}
                    {value.quote && (
                      <Label
                        htmlFor={`include-original-${value.id}`}
                        className="compose-quote-toggle self-start px-6 py-2"
                      >
                        <Switch
                          id={`include-original-${value.id}`}
                          checked={value.quote.included}
                          disabled={sending || closing}
                          onCheckedChange={(included) =>
                            update({ quote: { ...value.quote!, included } })
                          }
                        />
                        {t("compose.includeOriginal")}
                      </Label>
                    )}
                    {value.quote?.included && (
                      <section
                        className="compose-quoted-original"
                        aria-label={t("compose.quotedOriginalMessage")}
                      >
                        <div className="compose-quote-heading">
                          {t("compose.original")}
                          {value.quote.subject}
                        </div>
                        <MailContent
                          collapseQuotedHistory={false}
                          html={
                            value.quote.html || textToHtml(value.quote.body)
                          }
                          title={t("compose.quotedOriginal")}
                          onOpenLink={() => {}}
                        />
                      </section>
                    )}
                    {(value.forwardSource || value.externalForwardToken) && (
                      <Alert className="mx-4 w-auto">
                        <FileUp />
                        <AlertDescription>
                          {forwardLoading
                            ? t("compose.attachments.preparingOriginals")
                            : forwardError ||
                              t("compose.waitingOriginalAttachments")}
                          <div className="flex flex-wrap gap-2">
                            {!forwardLoading && (
                              <Button
                                variant="outline"
                                size="sm"
                                onClick={() => {
                                  setSessionReload((n) => n + 1);
                                  setForwardReload((n) => n + 1);
                                }}
                              >
                                {t("compose.retryPreparation")}
                              </Button>
                            )}
                            <Button
                              variant="ghost"
                              size="sm"
                              disabled={sending || closing}
                              onClick={() => {
                                update({
                                  forwardSource: undefined,
                                  externalForwardToken: undefined,
                                });
                                setForwardError("");
                                setForwardLoading(false);
                              }}
                            >
                              {t("compose.notIncludeOriginalAttachments")}
                            </Button>
                          </div>
                        </AlertDescription>
                      </Alert>
                    )}
                    {!!value.forwardFiles?.length && (
                      <FieldSet className="min-w-0 shrink-0 px-7 py-3">
                        <FieldLegend>
                          {t("compose.originalAttachments")}
                        </FieldLegend>
                        <FieldGroup>
                          {value.forwardFiles.map((file) => (
                            <Field key={file.id} orientation="horizontal">
                              <Checkbox
                                id={`forward-file-${file.id}`}
                                checked={file.included}
                                disabled={sending || closing}
                                onCheckedChange={(included) =>
                                  update({
                                    forwardFiles: value.forwardFiles!.map(
                                      (item) =>
                                        item.id === file.id
                                          ? {
                                              ...item,
                                              included: included === true,
                                            }
                                          : item,
                                    ),
                                  })
                                }
                              />
                              <FieldContent className="min-w-0">
                                <FieldLabel
                                  className="min-w-0 max-w-full"
                                  htmlFor={`forward-file-${file.id}`}
                                >
                                  <MiddleTruncateFilename
                                    name={file.name}
                                    className="max-w-[260px]"
                                  />
                                  <span className="shrink-0 text-muted-foreground tabular-nums">
                                    {" "}
                                    · {formatSize(file.size)}
                                  </span>
                                </FieldLabel>
                              </FieldContent>
                            </Field>
                          ))}
                        </FieldGroup>
                      </FieldSet>
                    )}
                    {value.attachments.length > 0 && (
                      <div className="compose-attachments">
                        {value.attachments.map((p, i) => {
                          const name = p.split(/[\\/]/).pop() || p;
                          return (
                            <span key={p + i} className="max-w-[260px]">
                              <Paperclip size={13} className="shrink-0" />
                              <MiddleTruncateFilename name={name} />
                              <Button
                                variant="ghost"
                                title={t("compose.removeAttachment")}
                                aria-label={t("compose.removeAttachment")}
                                onClick={() =>
                                  update({
                                    attachments: value.attachments.filter(
                                      (_, j) => i !== j,
                                    ),
                                  })
                                }
                              >
                                <X size={13} />
                              </Button>
                            </span>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </div>
              </fieldset>
              <div className="compose-footer">
                <Button
                  aria-busy={sending}
                  title={`${t("compose.sendMessage")} · ${mailShortcutKeys.send}`}
                  disabled={
                    sending ||
                    closing ||
                    forwardLoading ||
                    imageLoading ||
                    !!value.forwardSource ||
                    !!value.externalForwardToken ||
                    isDemo() ||
                    !native
                  }
                  onClick={queue}
                >
                  {sending ? (
                    <LoaderCircle className="animate-spin" size={16} />
                  ) : (
                    <Send size={16} />
                  )}
                  <ButtonLabel
                    reserve={[
                      t("compose.sendMessage"),
                      t("compose.preparingSend"),
                    ]}
                  >
                    {sending
                      ? t("compose.preparingSend")
                      : t("compose.sendMessage")}
                  </ButtonLabel>
                </Button>
                <Popover
                  open={planning}
                  onOpenChange={setPlanning}
                  modal={false}
                >
                  <PopoverTrigger asChild>
                    <Button
                      variant="outline"
                      disabled={
                        sending ||
                        closing ||
                        forwardLoading ||
                        imageLoading ||
                        !!value.forwardSource ||
                        !!value.externalForwardToken ||
                        (!native && !isDemo())
                      }
                    >
                      <Clock3 size={16} />
                      {t("compose.scheduleSend")}
                    </Button>
                  </PopoverTrigger>
                  <PopoverContent
                    side="top"
                    align="start"
                    sideOffset={10}
                    collisionPadding={16}
                    className="compose-schedule-popover w-auto p-0"
                  >
                    <SchedulePicker
                      value={planTime}
                      onChange={setPlanTime}
                      onConfirm={(time) => void schedule(time)}
                      onCancel={() => setPlanning(false)}
                      busy={sending || closing}
                    />
                  </PopoverContent>
                </Popover>
                {value.signature &&
                  value.signature.accountId === value.accountId &&
                  (value.signature.body || value.signature.html) && (
                    <Label
                      htmlFor={`include-signature-${value.id}`}
                      className="flex shrink-0 items-center gap-2 whitespace-nowrap"
                    >
                      <Switch
                        id={`include-signature-${value.id}`}
                        checked={value.signature.included}
                        disabled={sending || closing}
                        onCheckedChange={(included) =>
                          update({
                            signature: { ...value.signature!, included },
                          })
                        }
                      />
                      {t("compose.includeEmailSignature")}
                    </Label>
                  )}
                <Button
                  variant="outline"
                  title={`${t("compose.addAttachment")} · ${mailShortcutKeys.attach}`}
                  onClick={() => void attach()}
                  disabled={sending || closing}
                >
                  <Paperclip data-icon="inline-start" />
                  {t("compose.addAttachment")}
                </Button>
                <ComposePgpControl
                  accountId={value.accountId}
                  recipients={[
                    ...parseAddresses(value.to),
                    ...parseAddresses(value.cc),
                    ...parseAddresses(value.bcc),
                  ].map((a) => a.email)}
                  sign={!!value.pgpSign}
                  encrypt={!!value.pgpEncrypt}
                  attachPublicKey={!!value.pgpAttachPublicKey}
                  disabled={sending || closing}
                  onChange={(next) => update(next)}
                />
                {attachmentReminderVisible && attachmentReminder && (
                  <Alert role="status" className="compose-attachment-reminder">
                    <AlertDescription className="compose-attachment-reminder-content">
                      <Paperclip aria-hidden="true" />
                      <span
                        title={t("compose.messageMentionsButNoFile", {
                          value0: attachmentReminder.keywords.join(" / "),
                        })}
                      >
                        {t("compose.messageMentionsButNoFile", {
                          value0: attachmentReminder.keywords.join(" / "),
                        })}
                      </span>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => void attach()}
                      >
                        {t("compose.addAttachment")}
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={t("compose.dismissReminder")}
                        title={t("compose.dismissReminder")}
                        onClick={() =>
                          setDismissedAttachmentReminder(attachmentReminder.key)
                        }
                      >
                        <X />
                      </Button>
                    </AlertDescription>
                  </Alert>
                )}
                <span>
                  {hasContent && saved && <Check size={13} />}{" "}
                  {closing
                    ? t("compose.closing")
                    : !hasContent
                      ? t("compose.emptyMessagesNotSaved")
                      : saved
                        ? t("compose.draftSaved")
                        : savingDraft
                          ? t("compose.savingDraft")
                          : ""}
                </span>
                {isDemo() && <small>{t("compose.demoModeNotSend")}</small>}
              </div>
            </>
          )}
        </div>
        <div className="compose-assistant-host" ref={setAssistantHost} />
        {previewContent && (
          <Card
            className="compose-preview-panel"
            id="compose-delivery-preview"
            role="region"
            aria-labelledby="compose-delivery-preview-title"
          >
            <header className="flex shrink-0 items-center justify-between gap-2 border-b px-4 py-2">
              <h3
                id="compose-delivery-preview-title"
                className="text-sm font-semibold"
              >
                {t("compose.finalMessagePreview")}
              </h3>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={t("compose.closeSendPreview")}
                onClick={closeDeliveryPreview}
              >
                <X />
              </Button>
            </header>
            <div
              className="delivery-preview-body"
              data-visual={
                format === "rich" || format === "markdown" || undefined
              }
              style={
                format === "rich" || format === "markdown"
                  ? { backgroundColor: composePaper(dark) }
                  : undefined
              }
            >
              <MailContent
                originalColors
                collapseQuotedHistory={false}
                title={t("compose.outgoingMessageBodyPreview")}
                html={
                  previewContent.deliveryHtml ||
                  textToHtml(previewContent.deliveryBody || "")
                }
                onOpenLink={() => {}}
              />
            </div>
          </Card>
        )}
      </DialogContent>
      {confirmationDialog}
      <AlertDialog
        open={closePromptOpen}
        onOpenChange={(open) => {
          if (!open) setClosePromptOpen(false);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("compose.closePrompt.title")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("compose.closePrompt.description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter className="sm:justify-between">
            <Button
              type="button"
              variant="outline"
              className="text-destructive hover:text-destructive"
              onClick={() => void close("discard")}
            >
              {t("compose.closePrompt.dontSave")}
            </Button>
            <div className="flex flex-col-reverse gap-2 sm:flex-row">
              <AlertDialogCancel onClick={() => setClosePromptOpen(false)}>
                {t("common.cancel")}
              </AlertDialogCancel>
              <AlertDialogAction onClick={() => void close("save")}>
                {t("compose.closePrompt.save")}
              </AlertDialogAction>
            </div>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Dialog>
  );
}
