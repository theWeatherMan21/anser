import { queueSendWithUndo } from "@/lib/send-undo-toast";
import type { WorkItem } from "@/lib/workbench";
import { t } from "@/lib/i18n";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
  type RefObject,
} from "react";
import {
  ArrowDown,
  ArrowDownToLine,
  ChevronDown,
  ChevronUp,
  MoreHorizontal,
  Reply,
  ReplyAll,
  Send,
  SquarePen,
  Star,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { Button } from "./ui/button";
import { Card } from "./ui/card";
import { Badge } from "./ui/badge";
import { ScrollArea } from "./ui/scroll-area";
import { Textarea } from "./ui/textarea";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { MailBodySkeleton } from "./mail-skeleton";
import { Alert, AlertTitle, AlertDescription } from "./ui/alert";
import { TranslatableMailBody } from "./translatable-mail-body";
import { MailSummaryLayer } from "./mail-summary";
import { MailAttachmentNotice, MailAttachments } from "./mail-attachments";
import { OpenPgpBanner, OpenPgpIndicator } from "./openpgp-banner";
import { MailStorageStatus } from "./mail-storage-status";
import { SenderIdentity } from "./contact-address";
import { RecipientAddressSummary } from "./mail-recipients";
import { call, newDraft } from "../lib/api";
import { prepareCompose, textToHtml } from "../lib/compose-format";
import { signatureContent } from "../lib/signatures";
import {
  displayAddresses,
  parseAddresses,
  replyRecipients,
} from "../lib/addresses";
import { mailTime, replyHeaders } from "../lib/conversations";
import { chooseBestPreview } from "../lib/mail-preview";
import { senderName } from "../lib/providers";
import type {
  Account,
  Address,
  Compose,
  Detail,
  Mail,
  MailSignature,
} from "../lib/types";

function ParseWarnings({ mail }: { mail: Mail }) {
  if (!mail.parseWarnings?.length) return null;
  return (
    <Alert className="mb-4">
      <AlertTitle>
        {t("reader.conversation.contentMessageEncodingErrors")}
      </AlertTitle>
      <AlertDescription>
        {mail.savedLocally !== false
          ? t("reader.conversation.completeOriginalSavedContent")
          : t("reader.conversation.serverOriginalUnchangedContent")}
        {mail.parseWarnings.map((warning, index) => (
          <p key={index}>{warning}</p>
        ))}
      </AlertDescription>
    </Alert>
  );
}

function TurnRecipients({
  to,
  cc,
  bcc,
  onComposeAddress,
  onAddContact,
}: {
  to: string;
  cc: string;
  bcc: string;
  onComposeAddress?: (address: Address) => void;
  onAddContact?: (address: Address) => void;
}) {
  if (!to && !cc && !bcc) return null;
  return (
    <dl className="turn-recipient-fields">
      {to && (
        <>
          <dt>{t("common.to")}</dt>
          <dd>
            <RecipientAddressSummary
              value={to}
              onComposeAddress={onComposeAddress}
              onAddContact={onAddContact}
            />
          </dd>
        </>
      )}
      {cc && (
        <>
          <dt>{t("common.cc")}</dt>
          <dd>
            <RecipientAddressSummary
              value={cc}
              onComposeAddress={onComposeAddress}
              onAddContact={onAddContact}
            />
          </dd>
        </>
      )}
      {bcc && (
        <>
          <dt>{t("common.bcc")}</dt>
          <dd>
            <RecipientAddressSummary
              value={bcc}
              onComposeAddress={onComposeAddress}
              onAddContact={onAddContact}
            />
          </dd>
        </>
      )}
    </dl>
  );
}

const Turn = memo(function Turn({
  mail,
  isSelected,
  detail,
  detailError,
  own,
  demo,
  onReply,
  onReedit,
  onExport,
  onAttachment,
  onAttachmentPreview,
  onAction,
  onLink,
  onComposeAddress,
  onAddContact,
  onRetryDetail,
  onBodyReady,
  translationActions,
  subjectContainer,
  onAddWorkItem,
}: {
  mail: Mail;
  isSelected: boolean;
  detail: Detail | null;
  detailError: string;
  own: boolean;
  demo: boolean;
  onReply: (detail: Detail, forward?: boolean, all?: boolean) => void;
  onReedit: (detail: Detail) => void;
  onExport: (mail: Mail) => void;
  onAttachment: (mail: Mail, index: number, name: string) => Promise<void>;
  onAttachmentPreview?: (
    mail: Mail,
    index: number,
    name: string,
  ) => Promise<void>;
  onAction: (mail: Mail, action: string, value: string) => void;
  onLink: (href: string) => void;
  onComposeAddress?: (address: Address) => void;
  onAddContact?: (address: Address) => void;
  onRetryDetail: (id: string) => void;
  onBodyReady?: (id: string) => void;
  translationActions: HTMLElement | null;
  subjectContainer?: HTMLElement | null;
  onAddWorkItem?: (item: WorkItem) => void;
}) {
  const senderOnBehalfOf =
    detail?.mail.senderOnBehalfOf || mail.senderOnBehalfOf;
  const [messageActions, setMessageActions] = useState<HTMLDivElement | null>(
    null,
  );
  return (
    <article
      className={`conversation-turn ${own ? "outgoing" : "incoming"}`}
      data-mail-id={mail.id}
      aria-label={t("common.value", {
        value0: own
          ? t("reader.conversation.messagesISent")
          : t("reader.conversation.messagesReceived"),
        value1: mail.subject,
      })}
    >
      <div className="turn-byline">
        <span className="sender-avatar" aria-hidden="true">
          {own
            ? t("reader.conversation.me")
            : senderName(mail.sender).slice(0, 1)}
        </span>
        <div className="turn-sender">
          <SenderIdentity
            sender={mail.sender}
            displayName={own ? t("reader.conversation.me") : undefined}
            onComposeAddress={onComposeAddress}
            onAddContact={onAddContact}
          />
          {senderOnBehalfOf && (
            <span className="turn-sender-via" title={senderOnBehalfOf}>
              {t("reader.sentBehalf", {
                value0: senderOnBehalfOf,
              })}
            </span>
          )}
        </div>
        <div className="turn-translation-actions" ref={setMessageActions} />
        <time dateTime={mail.date}>{mailTime(mail.date)}</time>
        {detail && (
          <OpenPgpIndicator
            mailId={mail.id}
            pgp={detail.pgp}
            attachments={detail.attachments}
            onReload={() => onRetryDetail(mail.id)}
          />
        )}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={t("reader.conversation.messageActions", {
                value0: mail.subject,
              })}
            >
              <MoreHorizontal size={15} />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuGroup>
              <DropdownMenuItem
                disabled={!detail}
                onClick={() => detail && onReply(detail)}
              >
                <Reply size={14} />
                {t("reader.conversation.replyMessage")}
              </DropdownMenuItem>
              <DropdownMenuItem
                disabled={!detail}
                onClick={() => detail && onReply(detail, false, true)}
              >
                <ReplyAll size={14} />
                {t("common.reply")}
              </DropdownMenuItem>
              <DropdownMenuItem
                disabled={!detail}
                onClick={() => detail && onReply(detail, true)}
              >
                <Send size={14} />
                {t("reader.forward")}
              </DropdownMenuItem>
              {own && (
                <DropdownMenuItem
                  disabled={!detail}
                  onClick={() => detail && onReedit(detail)}
                >
                  <SquarePen size={14} />
                  {t("reader.conversation.editNewMessage")}
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              {mail.savedLocally === false && (
                <DropdownMenuItem onClick={() => onAction(mail, "save", "")}>
                  <ArrowDownToLine />
                  {t("archive.saveCompleteMessageLocally")}
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onClick={() => onExport(mail)}>
                <ArrowDownToLine size={14} />
                {t("reader.conversation.exportOriginalMessage")}
              </DropdownMenuItem>
              <DropdownMenuItem
                onClick={() => onAction(mail, "star", String(!mail.starred))}
              >
                <Star size={14} />
                {mail.starred ? t("reader.unstar") : t("reader.star")}
              </DropdownMenuItem>
              <DropdownMenuItem
                variant="destructive"
                onClick={() => onAction(mail, "trash", String(!mail.trashed))}
              >
                <Trash2 size={14} />
                {mail.trashed
                  ? t("reader.conversation.restoreMessage")
                  : t("mail.folder.moveLocalTrash")}
              </DropdownMenuItem>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <Card className={`conversation-bubble ${detail?.html ? "has-html" : ""}`}>
        <TurnRecipients
          to={displayAddresses(detail?.to, mail.recipients)}
          cc={displayAddresses(detail?.cc, mail.cc)}
          bcc={displayAddresses(detail?.bcc)}
          onComposeAddress={onComposeAddress}
          onAddContact={onAddContact}
        />
        {detail && <ParseWarnings mail={detail.mail} />}
        <MailAttachmentNotice
          reported={
            !!detail?.mail.hasAttachments && !detail?.attachments.length
          }
        />
        {!detail ? (
          detailError ? (
            <div role="alert" className="turn-error">
              {t("reader.loadBodyFailed")}
              <Button
                variant="outline"
                size="sm"
                onClick={() => onRetryDetail(mail.id)}
              >
                {t("common.reload")}
              </Button>
            </div>
          ) : (
            <MailBodySkeleton />
          )
        ) : (
          <>
            <OpenPgpBanner
              mailId={mail.id}
              pgp={detail.pgp}
              attachments={detail.attachments}
              onReload={() => onRetryDetail(mail.id)}
            />
            <TranslatableMailBody
              key={`${mail.id}:${mail.hash}:${detail.pgp?.encryptionState ?? ""}`}
              mailId={mail.id}
              mailDate={mail.date}
              subject={detail.mail.subject}
              subjectContainer={isSelected ? subjectContainer : null}
              onAddWorkItem={onAddWorkItem}
              onBodyReady={
                onBodyReady ? () => onBodyReady(mail.id) : undefined
              }
              html={detail.html}
              body={detail.mail.body}
              encrypted={!!detail.pgp?.encrypted}
              title={t("reader.conversation.messageBody", { value0: mail.id })}
              actionsContainer={translationActions}
              messageActionsContainer={messageActions}
              onOpenLink={onLink}
            />
          </>
        )}
        <MailAttachments
          mailId={mail.id}
          demo={demo}
          attachments={detail?.attachments || []}
          onPreview={
            onAttachmentPreview
              ? (index, name) => onAttachmentPreview(mail, index, name)
              : undefined
          }
          onDownload={(index, name) => onAttachment(mail, index, name)}
        />
        <div className="turn-footer">
          <MailStorageStatus savedLocally={mail.savedLocally} demo={demo} />
          {mail.starred && <Star size={12} className="star-on" />}
        </div>
      </Card>
    </article>
  );
});

function QuickReply({
  target,
  accounts,
  onEdit,
  onSent,
  onEditing,
}: {
  target: Detail;
  accounts: Account[];
  onEdit: (draft: Compose) => void;
  onSent: () => void;
  onEditing: (value: boolean) => void;
}) {
  const account = accounts.find(
    (a) => a.id === target.mail.accountId && a.enabled,
  );
  const [draft, setDraft] = useState<Compose | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [ready, setReady] = useState(false);
  const [sending, setSending] = useState(false);
  const persisted = useRef(false);
  const submitting = useRef(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout>>(null);
  const savingDraft = useRef<Promise<unknown>>(Promise.resolve());
  const latest = useRef(draft);
  latest.current = draft;
  useEffect(() => {
    let live = true;
    setReady(false);
    setDraft(null);
    if (!account) return;
    const recipients = replyRecipients(
      target,
      [target.mail.accountEmail, ...accounts.map((a) => a.email)],
      true,
      account.email,
    );
    // A quick reply is a real outgoing mail: it must carry the account
    // signature exactly like the full composer does.
    const signatureRequest = call<MailSignature>("mail_signature", {
      accountId: account.id,
    }).catch(() => null);
    void Promise.all([call<Compose[]>("list_drafts"), signatureRequest])
      .then(([list, signature]) => {
        if (!live) return;
        const existing = list.find(
          (d) =>
            d.replyAnchorId === target.mail.id && d.accountId === account.id,
        );
        persisted.current = !!existing;
        // signatureContent already decides `included` from enabled + content.
        const signatureField = signature
          ? signatureContent(account.id, signature)
          : undefined;
        setDraft(
          existing
            ? {
                ...existing,
                signature: existing.signature ?? signatureField,
              }
            : {
                ...newDraft(account.id),
                format: "plain",
                signature: signatureField,
                replyAnchorId: target.mail.id,
                ...replyHeaders(target.mail),
                ...recipients,
                subject: `Re: ${target.mail.subject.replace(/^(Re|Fwd):\s*/i, "")}`,
              },
        );
        setReady(true);
      })
      .catch((e) => {
        if (live)
          toast.error(
            t("reader.conversation.loadReplyDraftFailed", { value0: e }),
          );
      });
    return () => {
      live = false;
    };
  }, [target.mail.id, account?.id]);
  useEffect(() => {
    if (
      !ready ||
      !draft ||
      sending ||
      (!draft.body.trim() && !persisted.current)
    )
      return;
    setSaving(true);
    setSaveError(false);
    const timer = setTimeout(() => {
      savingDraft.current = savingDraft.current
        .then(() => call("save_draft", { draft }))
        .then(() => setSaving(false))
        .catch((e) => {
          setSaving(false);
          setSaveError(true);
          toast.error(t("reader.conversation.saveDraftFailed", { value0: e }));
        });
    }, 600);
    saveTimer.current = timer;
    return () => clearTimeout(timer);
  }, [draft, ready, sending]);
  // Flush the latest body on navigation; draft identity is per reply target.
  useEffect(
    () => () => {
      const current = latest.current;
      if (
        !submitting.current &&
        current &&
        (current.body.trim() || persisted.current)
      )
        void savingDraft.current
          .then(() => call("save_draft", { draft: current }))
          .catch((e) =>
            toast.error(
              t("reader.conversation.saveDraftFailed", { value0: e }),
            ),
          );
    },
    [],
  );
  useEffect(() => {
    onEditing(
      !!draft &&
        (!!draft.body.trim() || !!draft.html || !!draft.attachments.length),
    );
    return () => onEditing(false);
  }, [draft?.body, draft?.html, draft?.attachments.length, onEditing]);
  async function send() {
    if (!draft || !draft.body.trim() || submitting.current) return;
    submitting.current = true;
    if (saveTimer.current !== null) clearTimeout(saveTimer.current);
    setSending(true);
    try {
      await savingDraft.current;
      await call("save_draft", { draft });
      await queueSendWithUndo(prepareCompose(draft), onSent);
      // A new draft ID prevents a subsequent reply reusing a completed send.
      latest.current = null;
      persisted.current = false;
      setDraft({
        ...newDraft(draft.accountId),
        format: "plain",
        signature: draft.signature,
        replyAnchorId: target.mail.id,
        ...replyHeaders(target.mail),
        to: draft.to,
        cc: draft.cc,
        subject: draft.subject,
      });
      onSent();
    } catch (e) {
      toast.error(String(e), { duration: 10000 });
    } finally {
      submitting.current = false;
      setSending(false);
    }
  }
  const complex =
    !!draft &&
    (!!draft.html ||
      !!draft.deliveryHtml ||
      !!draft.attachments.length ||
      !!draft.forwardFiles?.length ||
      !!draft.forwardSource ||
      !!draft.quote?.included ||
      (draft.format && draft.format !== "plain"));
  if (complex)
    return (
      <div className="conversation-reply quick-rich-draft">
        <span>{t("reader.conversation.existingReplyDraftOriginal")}</span>
        <Button
          size="sm"
          disabled={sending}
          onClick={() => {
            latest.current = null;
            onEdit(draft);
          }}
        >
          <SquarePen size={14} />
          {t("reader.conversation.continueEditingReply")}
        </Button>
      </div>
    );
  return (
    <div className="conversation-reply">
      {account ? (
        <>
          <div className="quick-reply-heading">
            <span title={draft?.to || senderName(target.mail.sender)}>
              {t("reader.conversation.reply")}{" "}
              <strong>{draft?.to || senderName(target.mail.sender)}</strong>
            </span>
            <Button
              variant="ghost"
              size="sm"
              disabled={!ready || sending}
              onClick={() => {
                if (draft) {
                  latest.current = null;
                  const upgraded: Compose =
                    !draft.format || draft.format === "plain"
                      ? {
                          ...draft,
                          format: "rich",
                          html:
                            draft.html ||
                            (draft.body ? textToHtml(draft.body) : ""),
                        }
                      : draft;
                  onEdit(upgraded);
                }
              }}
            >
              <SquarePen size={14} />
              {t("reader.conversation.fullEditor")}
            </Button>
          </div>
          <Textarea
            aria-label={t("reader.conversation.replyBody")}
            placeholder={t("reader.conversation.writeReply")}
            value={draft?.body || ""}
            disabled={!ready || sending}
            onChange={(e) => {
              persisted.current = true;
              setDraft((d) =>
                d
                  ? {
                      ...d,
                      body: e.target.value,
                      deliveryBody: undefined,
                      deliveryHtml: undefined,
                    }
                  : d,
              );
            }}
          />
          <div className="quick-reply-actions">
            <span>
              {sending
                ? t("reader.conversation.sending")
                : saving
                  ? t("compose.savingDraft")
                  : saveError
                    ? t("compose.draft.saveFailed")
                    : draft?.body.trim()
                      ? t("compose.draftSaved")
                      : t("reader.conversation.sendEmail")}
            </span>
            <Button
              size="sm"
              disabled={
                !ready || !draft?.body.trim() || !draft.to.trim() || sending
              }
              onClick={() => void send()}
            >
              <Send size={14} />
              {t("reader.conversation.sendReply")}
            </Button>
          </div>
        </>
      ) : (
        <span>{t("reader.conversation.originalAccountPausedRemoved")}</span>
      )}
    </div>
  );
}

export function ConversationReader({
  selected,
  singleMessage = false,
  revision,
  accounts,
  demo,
  scrollRef,
  translationActions,
  subjectContainer,
  onAddWorkItem,
  editorOpen,
  onReply,
  onReedit,
  onEdit,
  onSent,
  onExport,
  onAttachment,
  onAttachmentPreview,
  onAction,
  onLink,
  onComposeAddress,
  onAddContact,
  onReloadDetail,
  onPreviewsLoaded,
}: {
  selected: Detail;
  singleMessage?: boolean;
  revision?: number;
  accounts: Account[];
  demo: boolean;
  editorOpen: boolean;
  scrollRef: RefObject<HTMLDivElement | null>;
  translationActions: HTMLElement | null;
  subjectContainer?: HTMLElement | null;
  onAddWorkItem?: (item: WorkItem) => void;
  onReply: (detail: Detail, forward?: boolean, all?: boolean) => void;
  onReedit: (detail: Detail) => void;
  onEdit: (draft: Compose) => void;
  onSent: () => void;
  onExport: (mail: Mail) => void;
  onAttachment: (mail: Mail, index: number, name: string) => Promise<void>;
  onAttachmentPreview?: (
    mail: Mail,
    index: number,
    name: string,
  ) => Promise<void>;
  onAction: (mail: Mail, action: string, value: string) => void;
  onLink: (href: string) => void;
  onComposeAddress?: (address: Address) => void;
  onAddContact?: (address: Address) => void;
  onReloadDetail?: () => void;
  onPreviewsLoaded?: (
    updates: Array<{
      id: string;
      conversationId?: string;
      preview: string;
      force?: boolean;
    }>,
  ) => void;
}) {
  const [messages, setMessages] = useState<Mail[]>([selected.mail]);
  const [details, setDetails] = useState<Record<string, Detail>>({
    [selected.mail.id]: selected,
  });
  const [detailErrors, setDetailErrors] = useState<Record<string, string>>({});
  const detailsRef = useRef(details);
  detailsRef.current = details;
  const detailErrorsRef = useRef(detailErrors);
  detailErrorsRef.current = detailErrors;
  // 长会话（>50 封，如 76/820/2,760 封）按 24 封窗口挂载，配合下方视口懒加载，
  // 彻底避免打开长会话时一次性建数十到数千个 iframe 或向 IMAP 拉几十封旧邮件。
  const WINDOW_THRESHOLD = 50;
  const INITIAL_WINDOW = 24;
  const WINDOW_STEP = 36;
  const EAGER_LOCAL_TAIL = 4;
  const [visibleWindow, setVisibleWindow] = useState(INITIAL_WINDOW);
  // 超出首波范围的本地/在线旧邮件统一按需触发加载（滚近视口或点上一封/下一封时加入），
  // 既防止 42/820 封一次性渲染几十个重 iframe 卡死 WebKit，也防止上方未见旧邮件反复撑高把最新封顶飞。
  const [lazyLoadIds, setLazyLoadIds] = useState<string[]>([]);
  const lazyRequestedRef = useRef<Set<string>>(new Set());
  // 用户手动滚动后仍记录当前视口顶部可见的那一封及其相对偏移：
  // 即使锚定已释放，上方旧邮件异步加载/展开也不会把当前阅读位置往下推走。
  const viewportPinRef = useRef<{ id: string; offset: number } | null>(null);
  const [error, setError] = useState("");
  // 打开长对话时先藏住阅读区，让底下的拉底、跳转、对齐、ResizeObserver
  // 修正全部在不可见状态下跑完、稳定后再淡入。爹地看到的是「点开停顿极短，
  // 然后直接是最后一封」，而不是闪几下。
  const [locating, setLocating] = useState(false);
  // 3 秒兜底定时器：切邮件/卸载时必须清掉，否则会把下一封的定位提前揭开。
  const locatingTimer = useRef(0);
  // 无屏取样开关（ANSER_UI_PROBE）；未启用时一行都不采。
  const [probeOn, setProbeOn] = useState(false);
  // 取样帧要带内部状态（消息数 / 线程总数），用 ref 免得每帧重挂 effect。
  const probeState = useRef({ msgs: 1, cc: 0, rv: 0 });
  const [retry, setRetry] = useState(0);
  const [newBelow, setNewBelow] = useState(false);
  const [loadedThread, setLoadedThread] = useState("");
  // 只有「当前正在读的那一封」才在工具栏出翻译按钮：视口里占比最大的那封，
  // 或用户点过的那封。
  const [readingId, setReadingId] = useState(selected.mail.id);
  const [replying, setReplying] = useState(false);
  const replyTarget = useRef("");
  const stream = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const newest = useRef("");
  const anchoring = useRef(true);
  // 当前锁定的目标邮件头 ID：打开对话时为最新一封，点击上一封/下一封/最新时
  // 切换为目标封，用户手动滚动后清空，避免异步正文撑高把视图拉回旧封或拽离目标。
  const anchorId = useRef("");
  // 用户一旦自己滚了，就不要再把他拽回锚定邮件。
  const userScrolled = useRef(false);
  // 本次打开要停在哪个 turn（最新那封），正文加载完再对齐一次用。
  const jumpedNewest = useRef("");
  // 已经完成 iframe/正文首次排版的 turn ID 集合，避免在最新封还是 64px 骨架时就提前揭盖。
  const readyBodiesRef = useRef<Set<string>>(new Set());
  // 线程列表是否已经回来。揭盖（setLocating(false)）必须等到它：一封邮件
  // 的主干正文本身就能让高度「稳定 150ms」，只按高度判稳会在 mail_conversation
  // 返回之前就把单封视图露出来，随后整段被替换——R22 的 21,865→851 就是这么来的。
  const threadLoaded = useRef(false);
  threadLoaded.current = loadedThread === selected.mail.id;
  probeState.current = {
    ...probeState.current,
    msgs: messages.length,
    cc: selected.mail.conversationCount ?? -1,
  };
  const captureViewportPin = useCallback(() => {
    const root = scrollRef.current;
    const content =
      stream.current ??
      root?.querySelector<HTMLElement>(".conversation-stream");
    if (!root || !content) return;
    const rootRect = root.getBoundingClientRect();
    const rootTop = rootRect.top;
    const rootBottom =
      rootRect.bottom > rootRect.top
        ? rootRect.bottom
        : rootTop + Math.max(0, root.clientHeight);
    const turns = [
      ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
    ];
    const firstVisible = turns.find((el) => {
      const rect = el.getBoundingClientRect();
      return rect.bottom > rootTop + 4 && rect.top < rootBottom - 4;
    });
    if (firstVisible?.dataset.mailId) {
      viewportPinRef.current = {
        id: firstVisible.dataset.mailId,
        offset: firstVisible.getBoundingClientRect().top - rootTop,
      };
    } else {
      viewportPinRef.current = null;
    }
  }, [scrollRef]);
  const isTargetDetailLoaded = useCallback(
    (id: string) =>
      id === selected.mail.id ||
      Boolean(detailsRef.current[id]) ||
      Boolean(detailErrorsRef.current[id]),
    [selected.mail.id],
  );
  // 把目标邮件的「头部」对齐到阅读区顶端（Viewport）；若目标在底部且比视口短，
  // 自然夹在最大可滚范围（scrollHeight - clientHeight），绝不把邮件头顶出视口上方。
  const alignHeader = useCallback(
    (targetId?: string) => {
      const root = scrollRef.current;
      const content =
        stream.current ??
        root?.querySelector<HTMLElement>(".conversation-stream");
      if (!root || !content)
        return { aligned: false, found: false, targetReady: false };
      const turns = [
        ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
      ];
      // 显式指定 targetId 时必须精确匹配，绝不静默退化到旧单封 DOM 误判「已对齐」。
      const target = targetId
        ? turns.find((el) => el.dataset.mailId === targetId)
        : turns[turns.length - 1];
      if (!target)
        return { aligned: false, found: false, targetReady: false };
      const resolvedId = target.dataset.mailId || "";
      const detailLoaded = resolvedId
        ? isTargetDetailLoaded(resolvedId)
        : true;
      // 真实 WebView 环境下（iframe 已绑定非空尺寸或存在真实视口高度）等待目标封的
      // HTML iframe 完成 onLoad + resize；jsdom 测试环境 iframe 不触发 onLoad，不阻塞。
      const hasHtmlSkeleton = Boolean(
        target.querySelector(".mail-html-container > .mail-body-skeleton"),
      );
      const isJsdom =
        typeof navigator !== "undefined" &&
        /jsdom/i.test(navigator.userAgent || "");
      const targetReady =
        detailLoaded &&
        (!hasHtmlSkeleton || isJsdom || readyBodiesRef.current.has(resolvedId));
      const delta =
        target.getBoundingClientRect().top - root.getBoundingClientRect().top;
      const hasScrollRange = root.scrollHeight > root.clientHeight;
      const maxScroll = hasScrollRange
        ? root.scrollHeight - root.clientHeight
        : Infinity;
      const desired = Math.max(0, Math.min(maxScroll, root.scrollTop + delta));
      if (Math.abs(desired - root.scrollTop) >= 1) {
        root.scrollTop = desired;
      }
      pinned.current = false;
      automaticScrollTop.current = root.scrollTop;
      const remaining =
        target.getBoundingClientRect().top - root.getBoundingClientRect().top;
      if (resolvedId) {
        viewportPinRef.current = { id: resolvedId, offset: remaining };
      }
      const atLimit =
        hasScrollRange &&
        (Math.abs(root.scrollTop - maxScroll) < 2 ||
          Math.abs(root.scrollTop) < 2);
      return {
        aligned: targetReady && (Math.abs(remaining) < 4 || atLimit),
        found: true,
        targetReady,
      };
    },
    [scrollRef, isTargetDetailLoaded],
  );
  // 打开对话时把最新那封头部对齐到顶端；正文（HTML/iframe）加载会改变高度，
  // 只有目标封正文就绪且实测偏差 < 4px（或已到最大可滚边界）才停止追帧。
  const alignNewest = useCallback(
    (budget = 180) => {
      const root = scrollRef.current;
      const content =
        stream.current ??
        root?.querySelector<HTMLElement>(".conversation-stream");
      if (!root || !content || userScrolled.current || !anchoring.current)
        return;
      const target = anchorId.current || jumpedNewest.current || undefined;
      const result = alignHeader(target);
      if (!result.found) {
        if (budget > 0) requestAnimationFrame(() => alignNewest(budget - 1));
        return;
      }
      if (result.aligned) return;
      if (budget > 0) requestAnimationFrame(() => alignNewest(budget - 1));
    },
    [scrollRef, alignHeader],
  );
  // 每封正文（HTML/iframe）加载完都会撑高布局，登录/图片延迟更明显；
  // details 一变就再对齐一次，直到偏差进 4px 或者用户动手。
  useEffect(() => {
    if (!jumpedNewest.current || userScrolled.current) return;
    if (!anchoring.current) return;
    if (jumpedThread.current !== selected.mail.id) return;
    alignNewest();
  }, [details, alignNewest, selected.mail.id]);
  // 已经为哪个对话做过「打开即定位到最新那封」：只做一次，
  // 否则同步/刷新把 revision 抬高时会重新把视图拉回最新，看起来像"弹回来"。
  const jumpedThread = useRef("");
  const automaticScrollTop = useRef(0);
  // 3 秒兜底也要「先对齐目标头部再揭盖」：绝不再把 scrollTop 砸到 scrollHeight，
  // 避免最新那封比视口高时把它的邮件头顶出视口上方（旧版 a = -221px 的根因）。
  const reveal = useCallback(() => {
    window.clearTimeout(locatingTimer.current);
    probeState.current.rv += 1;
    if (!userScrolled.current && anchoring.current) {
      alignHeader(anchorId.current || jumpedNewest.current || undefined);
    }
    setLocating(false);
  }, [alignHeader]);
  const handleTurnBodyReady = useCallback(
    (id: string) => {
      readyBodiesRef.current.add(id);
      if (!userScrolled.current && anchoring.current) {
        const target = anchorId.current || jumpedNewest.current || undefined;
        const res = alignHeader(target);
        if (
          res.found &&
          res.targetReady &&
          threadLoaded.current &&
          target === id
        ) {
          requestAnimationFrame(() => {
            if (!userScrolled.current && anchoring.current) {
              alignHeader(target);
            }
          });
        }
      } else if (viewportPinRef.current) {
        const root = scrollRef.current;
        const content = stream.current;
        if (
          root &&
          content &&
          Math.abs(root.scrollTop - automaticScrollTop.current) < 2
        ) {
          const pin = viewportPinRef.current;
          const pinEl = [
            ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
          ].find((el) => el.dataset.mailId === pin.id);
          if (pinEl) {
            const curOffset =
              pinEl.getBoundingClientRect().top -
              root.getBoundingClientRect().top;
            const drift = curOffset - pin.offset;
            if (Math.abs(drift) >= 2) {
              root.scrollTop = Math.max(0, root.scrollTop + drift);
              automaticScrollTop.current = root.scrollTop;
            }
          }
        }
      }
    },
    [alignHeader, scrollRef],
  );
  const retryDetail = useCallback((id: string) => {
    setDetailErrors((prev) => {
      if (!(id in prev)) return prev;
      const next = { ...prev };
      delete next[id];
      return next;
    });
    void call<Detail>("mail_detail", { id })
      .then((d) => {
        setDetails((current) =>
          current[id] === d ? current : { ...current, [id]: d },
        );
        if (onPreviewsLoaded) {
          const preview = chooseBestPreview(d.mail.preview, d.mail.body);
          if (preview) {
            const isNewest =
              messages[messages.length - 1]?.id === id;
            const updates: Array<{
              id: string;
              conversationId?: string;
              preview: string;
              force?: boolean;
            }> = [{ id, preview }];
            if (isNewest) {
              updates.push({
                id: selected.mail.id,
                conversationId:
                  selected.mail.conversationId || d.mail.conversationId,
                preview,
                force: true,
              });
            }
            onPreviewsLoaded(updates);
          }
        }
      })
      .catch((e) => {
        setDetailErrors((current) => ({ ...current, [id]: String(e) }));
      });
  }, [messages, onPreviewsLoaded, selected.mail.conversationId, selected.mail.id]);
  const { visibleMessages, hiddenEarlierCount } = useMemo(() => {
    if (messages.length <= WINDOW_THRESHOLD) {
      return { visibleMessages: messages, hiddenEarlierCount: 0 };
    }
    const selectedIndex = messages.findIndex((m) => m.id === selected.mail.id);
    const tailStart = Math.max(0, messages.length - visibleWindow);
    const start =
      selectedIndex >= 0
        ? Math.min(tailStart, Math.max(0, selectedIndex - 4))
        : tailStart;
    return {
      visibleMessages: messages.slice(start),
      hiddenEarlierCount: start,
    };
  }, [messages, selected.mail.id, visibleWindow]);
  // 按需加载触发器：超出最新首波的本地/在线旧邮件仅在滚近视口或被跳转时拉取正文并挂载 iframe。
  const requestTurnLoad = useCallback((ids: string[]) => {
    const fresh = ids.filter((id) => !lazyRequestedRef.current.has(id));
    if (!fresh.length) return;
    for (const id of fresh) lazyRequestedRef.current.add(id);
    setLazyLoadIds((prev) => [...prev, ...fresh]);
  }, []);
  // 统一按「最新封优先、小批渐进、视口懒加载」加载邮件正文：
  // 1) 在线邮件（savedLocally === false）：仅最新封立即可拉，其余仅在完成初始定位后
  //    随用户向上滚动靠近视口或点上一封/下一封时按需拉取（每次最多 2 封，匹配常驻连接池）；
  // 2) 本地已存档邮件：仅最新 4 封立即首波加载，其余滚近视口或跳转时按需加载。
  useEffect(() => {
    if (singleMessage) return;
    let live = true;
    const newestId = visibleMessages[visibleMessages.length - 1]?.id;
    const eagerStart = Math.max(0, visibleMessages.length - EAGER_LOCAL_TAIL);
    const missing = visibleMessages
      .filter((m, idx) => {
        if (m.id === selected.mail.id) return false;
        const existing = detailsRef.current[m.id];
        if (existing && existing.mail.hash === m.hash) return false;
        if (lazyRequestedRef.current.has(m.id)) return true;
        if (m.savedLocally === false) {
          return m.id === newestId;
        }
        return idx >= eagerStart;
      })
      .map((m) => m.id)
      .reverse();
    if (!missing.length) return;
    const anyOnline = missing.some((id) =>
      visibleMessages.some((m) => m.id === id && m.savedLocally === false),
    );
    const firstChunkSize = anyOnline ? 2 : 3;
    const restChunkSize = anyOnline ? 2 : 4;
    const chunks: string[][] = [];
    chunks.push(missing.slice(0, firstChunkSize));
    for (let i = firstChunkSize; i < missing.length; i += restChunkSize) {
      chunks.push(missing.slice(i, i + restChunkSize));
    }
    void (async () => {
      for (let idx = 0; idx < chunks.length; idx++) {
        const chunk = chunks[idx];
        if (!live) return;
        if (idx > 0) {
          await new Promise<void>((resolve) =>
            window.setTimeout(resolve, 16),
          );
          if (!live) return;
        }
        type BatchItem = {
          id: string;
          detail: Detail | null;
          error: string | null;
        };
        let batch: BatchItem[] | null = null;
        try {
          const response = await call<BatchItem[]>("mail_details_batch", {
            ids: chunk,
          });
          if (Array.isArray(response) && response.length === chunk.length) {
            batch = response;
          }
        } catch {
          batch = null;
        }
        if (!live) return;
        if (!batch) {
          batch = await Promise.all(
            chunk.map(async (id) => {
              try {
                const detail = await call<Detail>("mail_detail", { id });
                return { id, detail, error: null };
              } catch (e) {
                return { id, detail: null, error: String(e) };
              }
            }),
          );
        }
        if (!live) return;
        const loadedBatch: Record<string, Detail> = {};
        const errorBatch: Record<string, string> = {};
        for (const item of batch) {
          if (item.detail) loadedBatch[item.id] = item.detail;
          else if (item.error) errorBatch[item.id] = item.error;
        }
        if (Object.keys(loadedBatch).length) {
          setDetails((current) => ({ ...current, ...loadedBatch }));
          if (onPreviewsLoaded) {
            const newestId = visibleMessages[visibleMessages.length - 1]?.id;
            const updates: Array<{
              id: string;
              conversationId?: string;
              preview: string;
              force?: boolean;
            }> = [];
            for (const [id, value] of Object.entries(loadedBatch)) {
              const preview = chooseBestPreview(
                value.mail.preview,
                value.mail.body,
              );
              if (!preview) continue;
              updates.push({ id, preview });
              if (id === newestId) {
                updates.push({
                  id: selected.mail.id,
                  conversationId:
                    selected.mail.conversationId || value.mail.conversationId,
                  preview,
                  force: true,
                });
              }
            }
            if (updates.length) onPreviewsLoaded(updates);
          }
        }
        if (Object.keys(errorBatch).length) {
          setDetailErrors((current) => ({ ...current, ...errorBatch }));
        }
      }
    })();
    return () => {
      live = false;
    };
  }, [visibleMessages, selected.mail.id, singleMessage, lazyLoadIds]);
  // 监听接近视口的未加载邮件（含更早的本地封与在线封）：
  // 必须等线程加载完成且初始定位揭盖（!locating）之后才挂观察器，彻底杜绝
  // 在 scrollTop 尚未落到底部最新封之前误触发顶部 2026/11/27 旧邮件批量拉取！
  useEffect(() => {
    const root = scrollRef.current;
    if (
      !root ||
      singleMessage ||
      locating ||
      loadedThread !== selected.mail.id ||
      typeof IntersectionObserver === "undefined"
    )
      return;
    const eagerStart = Math.max(0, visibleMessages.length - EAGER_LOCAL_TAIL);
    const onlinePending = new Set<string>();
    const localPending = new Set<string>();
    for (let idx = 0; idx < visibleMessages.length; idx++) {
      const m = visibleMessages[idx];
      if (
        m.id === selected.mail.id ||
        detailsRef.current[m.id] ||
        lazyRequestedRef.current.has(m.id)
      ) {
        continue;
      }
      if (m.savedLocally === false) {
        onlinePending.add(m.id);
      } else if (idx < eagerStart) {
        localPending.add(m.id);
      }
    }
    if (!onlinePending.size && !localPending.size) return;
    const allTurns = Array.from(
      root.querySelectorAll<HTMLElement>("article[data-mail-id]"),
    );
    const observers: IntersectionObserver[] = [];
    const bind = (ids: Set<string>, rootMargin: string) => {
      if (!ids.size) return;
      const turns = allTurns.filter(
        (el) => el.dataset.mailId && ids.has(el.dataset.mailId),
      );
      if (!turns.length) return;
      const observer = new IntersectionObserver(
        (entries) => {
          const hit: string[] = [];
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            const id = (entry.target as HTMLElement).dataset.mailId;
            if (id && !lazyRequestedRef.current.has(id)) {
              hit.push(id);
              observer.unobserve(entry.target);
            }
          }
          if (hit.length) requestTurnLoad(hit);
        },
        { root, rootMargin },
      );
      turns.forEach((turn) => observer.observe(turn));
      observers.push(observer);
    };
    bind(localPending, "400px 0px");
    // 在线旧邮件仅在紧邻视口（80px）时才按需下载，不预拉远离视口的 10 封在线邮件。
    bind(onlinePending, "80px 0px");
    return () => observers.forEach((o) => o.disconnect());
  }, [
    visibleMessages,
    selected.mail.id,
    singleMessage,
    locating,
    loadedThread,
    scrollRef,
    requestTurnLoad,
  ]);
  // 把某一封的「头部」对齐到阅读区顶端：三个按钮和打开邮件都用它。
  const jumpTo = useCallback(
    (id: string) => {
      const scroll = scrollRef.current;
      const content =
        stream.current ??
        scroll?.querySelector<HTMLElement>(".conversation-stream");
      if (!scroll || !content) return false;
      const turn = [
        ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
      ].find((element) => element.dataset.mailId === id);
      if (!turn) return false;
      requestTurnLoad([id]);
      userScrolled.current = false;
      anchoring.current = true;
      anchorId.current = id;
      alignHeader(id);
      setReadingId(id);
      return true;
    },
    [scrollRef, alignHeader, requestTurnLoad],
  );
  const bottom = useCallback(() => {
    const latestId = messages[messages.length - 1]?.id ?? selected.mail.id;
    if (!jumpTo(latestId)) {
      const root = scrollRef.current;
      if (root) root.scrollTo(0, root.scrollHeight);
      anchoring.current = false;
      anchorId.current = "";
      automaticScrollTop.current = root?.scrollTop || 0;
      pinned.current = true;
    }
    setNewBelow(false);
  }, [jumpTo, messages, scrollRef, selected.mail.id]);
  const step = useCallback(
    (delta: number) => {
      // 找不到当前那封（异步刷新、DOM 里还没落位）时按滚动位置重新定位，
      // 否则 index = -1 会被夹回最新，看上去就是「点了又弹回来」。
      let index = messages.findIndex((m) => m.id === readingId);
      if (index < 0) {
        const scroll = scrollRef.current;
        const content =
          stream.current ??
          scroll?.querySelector<HTMLElement>(".conversation-stream");
        if (scroll && content) {
          const top = scroll.getBoundingClientRect().top;
          const turns = [
            ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
          ];
          const found = turns.findIndex(
            (turn) => turn.getBoundingClientRect().bottom > top + 4,
          );
          if (found >= 0) index = found;
        }
      }
      const base = index < 0 ? messages.length - 1 : index;
      const next = Math.min(Math.max(base + delta, 0), messages.length - 1);
      const target = messages[next];
      if (!target) return;
      if (hiddenEarlierCount > 0 && next < hiddenEarlierCount) {
        captureViewportPin();
        setVisibleWindow((n) =>
          Math.max(n + WINDOW_STEP, messages.length - next + 6),
        );
        requestTurnLoad([target.id]);
        anchorId.current = target.id;
        anchoring.current = true;
        userScrolled.current = false;
        setReadingId(target.id);
        return;
      }
      jumpTo(target.id);
    },
    [
      messages,
      readingId,
      jumpTo,
      scrollRef,
      hiddenEarlierCount,
      captureViewportPin,
      requestTurnLoad,
    ],
  );
  useEffect(() => {
    // 切换邮件：先只留下当前这封，别让上一封的线程在首帧闪一下。
    setMessages([selected.mail]);
    setDetails((current) => ({ ...current, [selected.mail.id]: selected }));
    setDetailErrors({});
    setVisibleWindow(INITIAL_WINDOW);
    lazyRequestedRef.current.clear();
    readyBodiesRef.current.clear();
    viewportPinRef.current = null;
    setLazyLoadIds([]);
    setLoadedThread("");
    setReadingId(selected.mail.id);
    anchoring.current = true;
    anchorId.current = selected.mail.id;
    pinned.current = true;
    jumpedThread.current = "";
    jumpedNewest.current = "";
    userScrolled.current = false;
    // R22：定位过程必须在「第一帧之前」就藏住，否则先画出单封、再藏、再淡入，
    // 用户看到的就是两次变化。这里同步置位，不再等 mail_conversation 回来。
    const knownThread =
      (selected.mail.conversationCount ?? 1) > 1 ||
      Boolean(selected.mail.inReplyTo?.length);
    if (!singleMessage && knownThread) {
      setLocating(true);
      window.clearTimeout(locatingTimer.current);
      // 兜底：再怎么折腾，3 秒后必须露出来，绝不能卡白屏。
      locatingTimer.current = window.setTimeout(reveal, 3000);
    }
  }, [selected.mail.id, singleMessage, reveal]);
  useEffect(() => () => window.clearTimeout(locatingTimer.current), []);
  useEffect(() => {
    let live = true;
    if (singleMessage) return;
    // R22 取样：DEV 探针下把线程返回的人为推迟 1.2 秒，让「只按高度判稳」
    // 的旧逻辑必然在 mail_conversation 回来之前揭盖，红/绿两次取样才有可
    // 对比的帧。release（import.meta.env.DEV 为 false）与普通 dev 会话
    // （probeOn=false）都不受影响。
    const slow = Number(import.meta.env.VITE_PROBE_SLOW_THREAD || 0);
    const gate =
      import.meta.env.DEV && slow > 0
        ? new Promise<void>((resolve) => setTimeout(resolve, slow))
        : Promise.resolve();
    void gate
      .then(() => call<Mail[]>("mail_conversation", { id: selected.mail.id }))
      .then((list) => {
        if (!live) return;
        const nextList = list.length ? list : [selected.mail];
        setMessages((prev) => {
          if (
            prev.length === nextList.length &&
            prev.every(
              (item, idx) =>
                item.id === nextList[idx].id &&
                item.hash === nextList[idx].hash &&
                item.isRead === nextList[idx].isRead &&
                item.starred === nextList[idx].starred &&
                item.savedLocally === nextList[idx].savedLocally &&
                item.trashed === nextList[idx].trashed,
            )
          ) {
            return prev;
          }
          return nextList;
        });
        setLoadedThread(selected.mail.id);
        const newestTurn = nextList[nextList.length - 1];
        if (onPreviewsLoaded && newestTurn && newestTurn.id !== selected.mail.id) {
          const loadedNewest = detailsRef.current[newestTurn.id]?.mail;
          const preview = chooseBestPreview(
            loadedNewest?.preview ?? newestTurn.preview,
            loadedNewest?.body ?? newestTurn.body,
          );
          if (preview) {
            onPreviewsLoaded([
              {
                id: selected.mail.id,
                conversationId:
                  selected.mail.conversationId || newestTurn.conversationId,
                preview,
                force: true,
              },
            ]);
          }
        }
        // 打开邮件停在最新那封的最上方，只在真正打开这个对话时做一次；
        // 后续 revision 变化（同步、刷新）不再动滚动位置。
        if (jumpedThread.current !== selected.mail.id) {
          jumpedThread.current = selected.mail.id;
          // locating 已经在上面的 effect 里同步置位，这里只保证兜底定时器还在。
          window.clearTimeout(locatingTimer.current);
          locatingTimer.current = window.setTimeout(reveal, 3000);
          const newestId = nextList[nextList.length - 1].id;
          jumpedNewest.current = newestId;
          anchorId.current = newestId;
          anchoring.current = true;
          userScrolled.current = false;
          setReadingId(newestId);
        }
        setError("");
        if (
          newest.current &&
          newest.current !== list.at(-1)?.id &&
          !pinned.current
        )
          setNewBelow(true);
        newest.current = list.at(-1)?.id || "";
      })
      .catch((e) => {
        if (live) {
          setError(String(e));
          reveal();
        }
      });
    return () => {
      live = false;
    };
  }, [selected.mail.id, revision, retry, singleMessage]);
  // 无屏取样开关：由主进程按 ANSER_UI_PROBE 决定，默认关闭。
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    void call<{ enabled: boolean }>("ui_probe")
      .then((r) => {
        setProbeOn(Boolean(r?.enabled));
      })
      .catch(() => {});
  }, []);
  // R22 取样：从挂载起 6 秒内每帧记录滚动位置、内容高度、可见性、
  // 对话轮数与锚点偏差，交给主进程落盘。判据：内容露出（loc=0）之前，
  // 线程必须已经到齐（turns>=2）；露出之后锚点偏差 a 不得出现大幅跳动。
  useEffect(() => {
    if (!import.meta.env.DEV || !probeOn || singleMessage) return;
    const root = scrollRef.current;
    // 盖子的 class 挂在外层壳上，滚动量在 Viewport 上，两个节点分开取。
    const shell =
      root?.closest<HTMLElement>('[data-slot="scroll-area"]') ?? root;
    if (!root || !shell) return;
    const frames: string[] = [];
    const started = performance.now();
    let visibleFrames = 0;
    let timer = 0;
    const tick = () => {
      const el = stream.current;
      const turns = el
        ? [...el.querySelectorAll<HTMLElement>("[data-mail-id]")]
        : [];
      const newest = turns.at(-1);
      const isLocating = shell.classList.contains("locating") ? 1 : 0;
      if (isLocating === 0 && turns.length > 0) {
        visibleFrames += 1;
      }
      frames.push(
        JSON.stringify({
          t: Math.round(performance.now() - started),
          top: Math.round(root.scrollTop),
          h: Math.round(root.scrollHeight),
          ch: Math.round(root.clientHeight),
          vp: Math.round(scrollRef.current?.scrollTop ?? -1),
          same: root === scrollRef.current ? 1 : 0,
          rv: probeState.current.rv,
          op: el ? Number(getComputedStyle(el).opacity || "1") : -1,
          loc: isLocating,
          turns: turns.length,
          msgs: probeState.current.msgs,
          cc: probeState.current.cc,
          anchor: anchorId.current,
          newestId: newest?.dataset.mailId ?? "",
          // 最新那封的头相对阅读区顶端的偏差：这是用户真正感知的锚点。
          a: newest
            ? Math.round(
                newest.getBoundingClientRect().top -
                  root.getBoundingClientRect().top,
              )
            : -9999,
        }),
      );
      const elapsed = performance.now() - started;
      if (elapsed < 6000 || (visibleFrames < 5 && elapsed < 12000)) {
        // 用 setTimeout 而不是 rAF：隐藏窗口里 rAF 会被 WebKit 节流到几乎不触发，
        // 取样就断了；滚动位置是布局量，不依赖绘制也能读准。
        timer = window.setTimeout(tick, 16);
        return;
      }
      void call("ui_probe_write", {
        line: JSON.stringify({ thread: selected.mail.id, frames }),
      }).catch(() => {});
    };
    tick();
    return () => window.clearTimeout(timer);
  }, [probeOn, selected.mail.id, singleMessage]);
  // 线程列表提交到真实 DOM 后立刻对齐目标最新封（不再在 setMessages 提交前用旧单封误判已对齐）。
  useLayoutEffect(() => {
    if (singleMessage) return;
    if (loadedThread !== selected.mail.id) return;
    if (!anchoring.current || userScrolled.current) return;
    const target = anchorId.current || jumpedNewest.current || undefined;
    alignHeader(target);
    alignNewest();
    const confirmTimer = window.setTimeout(() => {
      if (anchoring.current && !userScrolled.current) {
        alignHeader(anchorId.current || jumpedNewest.current || undefined);
      }
    }, 60);
    return () => window.clearTimeout(confirmTimer);
  }, [
    visibleMessages,
    loadedThread,
    selected.mail.id,
    singleMessage,
    alignHeader,
    alignNewest,
  ]);
  useEffect(() => {
    const scroll = scrollRef.current,
      content = stream.current;
    if (!scroll || !content) return;
    // 同上：滚动节点就是 Viewport，别再往外层找。
    const root = scroll;
    let stable: number | undefined;
    const changed = () => {
      if (anchoring.current && !userScrolled.current) {
        // 锚定目标邮件头（默认是对话流最后一封即最新一封；点上一封/下一封后是目标封），
        // 同步补偿偏移，绝不等到下一帧让 WebKit 画出跳动帧。
        const aligned = alignHeader(
          anchorId.current || jumpedNewest.current || undefined,
        );
        if (!aligned.found) return;
        // 只有线程已返回且目标封正文就绪后才开始 150ms 判稳揭盖，
        // 防止在目标封仍是 64px 骨架时提前揭盖，随后正文撑高把邮件头顶飞。
        clearTimeout(stable);
        if (threadLoaded.current && aligned.targetReady) {
          stable = window.setTimeout(() => {
            if (!threadLoaded.current) return;
            reveal();
          }, 150);
        }
      } else if (viewportPinRef.current) {
        // 即使锚定已释放（用户滚过或点击过），上方旧邮件异步加载/展开时
        // 同步补偿 scrollTop，弥补 overflow-anchor: none 避免当前视口往下跳。
        const pin = viewportPinRef.current;
        const pinEl = [
          ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
        ].find((el) => el.dataset.mailId === pin.id);
        if (pinEl) {
          const curOffset =
            pinEl.getBoundingClientRect().top -
            root.getBoundingClientRect().top;
          const drift = curOffset - pin.offset;
          if (Math.abs(drift) >= 2) {
            root.scrollTop = Math.max(0, root.scrollTop + drift);
            automaticScrollTop.current = root.scrollTop;
          }
        }
      } else if (pinned.current) {
        root.scrollTo(0, root.scrollHeight);
      }
      automaticScrollTop.current = root.scrollTop;
    };
    const scrolled = () => {
      // WebKit also emits scroll during iframe/body layout. Only explicit
      // user input releases the initial selected-message anchor.
      if (anchoring.current) return;
      if (Math.abs(root.scrollTop - automaticScrollTop.current) < 2) return;
      automaticScrollTop.current = root.scrollTop;
      captureViewportPin();
      pinned.current =
        root.scrollHeight - root.scrollTop - root.clientHeight < 96;
      if (pinned.current) setNewBelow(false);
    };
    const interact = () => {
      if (anchoring.current) {
        captureViewportPin();
      }
      anchoring.current = false;
      userScrolled.current = true;
      anchorId.current = "";
    };
    const pointerInteract = (event: Event) => {
      // 仅在点击滚动条轨道/容器边界（非正文卡片内部）时释放锚定，避免点击翻译/复制
      // 或选中文本时提前解除锚定，让上方未加载完的旧邮件把正在读的最新封推走。
      const target = event.target as HTMLElement | null;
      if (target && content.contains(target)) return;
      interact();
    };
    const key = (event: Event) => {
      if (
        [
          "ArrowUp",
          "ArrowDown",
          "PageUp",
          "PageDown",
          "Home",
          "End",
          " ",
        ].includes((event as KeyboardEvent).key)
      )
        interact();
    };
    let frame = 0;
    const schedule = () => {
      changed();
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(changed);
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(content);
    const scrollbarShell = root.closest<HTMLElement>('[data-slot="scroll-area"]');
    scroll.addEventListener("scroll", scrolled);
    root.addEventListener("wheel", interact, { passive: true, capture: true });
    root.addEventListener("touchstart", interact, {
      passive: true,
      capture: true,
    });
    scrollbarShell?.addEventListener("pointerdown", pointerInteract, true);
    root.addEventListener("keydown", key, true);
    schedule();
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(stable);
      observer.disconnect();
      scroll.removeEventListener("scroll", scrolled);
      root.removeEventListener("wheel", interact, true);
      root.removeEventListener("touchstart", interact, true);
      scrollbarShell?.removeEventListener("pointerdown", pointerInteract, true);
      root.removeEventListener("keydown", key, true);
    };
  }, [
    scrollRef,
    messages,
    selected.mail.id,
    loadedThread,
    alignHeader,
    reveal,
    captureViewportPin,
  ]);
  const own = (mail: Mail) =>
    parseAddresses(mail.sender).some(
      (a) =>
        a.email.toLowerCase() === mail.accountEmail.toLowerCase() ||
        accounts.some(
          (account) => account.email.toLowerCase() === a.email.toLowerCase(),
        ),
    );
  const target =
    [...messages].reverse().find((m) => !own(m)) || messages.at(-1);
  if (!replying || !messages.some((mail) => mail.id === replyTarget.current))
    replyTarget.current = target?.id || "";
  const targetDetail = details[replyTarget.current];
  // 按对话模式下统一使用会话卡片排版（无论 1 封还是多封，视觉完全一致），
  // 仅在显式单封视图（逐封列表、通知直达单封、独立 .eml 窗口）时走平铺单封排版。
  const showSingle = singleMessage;
  // 若最新一封是自己发出且会话已完成首屏定位，静默补拉最近一封对方邮件（<=2MB）让快捷回复条可用。
  useEffect(() => {
    if (
      showSingle ||
      locating ||
      loadedThread !== selected.mail.id ||
      !target ||
      target.id === selected.mail.id ||
      detailsRef.current[target.id] ||
      lazyRequestedRef.current.has(target.id)
    ) {
      return;
    }
    if (target.savedLocally === false && (target.size || 0) > 2 * 1024 * 1024) {
      return;
    }
    const timer = window.setTimeout(() => {
      requestTurnLoad([target.id]);
    }, 150);
    return () => window.clearTimeout(timer);
  }, [showSingle, locating, loadedThread, selected.mail.id, target, requestTurnLoad]);
  useEffect(() => {
    const root = scrollRef.current;
    if (!root || showSingle) return;
    const clicked = (event: Event) => {
      const target = event.target as HTMLElement | null;
      const turn = target?.closest<HTMLElement>("article[data-mail-id]");
      const id = turn?.dataset.mailId;
      if (id) setReadingId(id);
    };
    root.addEventListener("pointerdown", clicked, true);
    let observer: IntersectionObserver | null = null;
    if (typeof IntersectionObserver !== "undefined") {
      const turns = Array.from(
        root.querySelectorAll<HTMLElement>("article[data-mail-id]"),
      );
      if (turns.length) {
        const ratios = new Map<string, number>();
        observer = new IntersectionObserver(
          (entries) => {
            for (const entry of entries) {
              const id = (entry.target as HTMLElement).dataset.mailId;
              if (id) ratios.set(id, entry.intersectionRatio);
            }
            let best = "";
            let bestRatio = 0;
            for (const [id, ratio] of ratios) {
              if (ratio > bestRatio) {
                best = id;
                bestRatio = ratio;
              }
            }
            if (best) setReadingId(best);
          },
          { root, threshold: [0, 0.15, 0.35, 0.55, 0.75, 1] },
        );
        turns.forEach((turn) => observer!.observe(turn));
      }
    }
    return () => {
      observer?.disconnect();
      root.removeEventListener("pointerdown", clicked, true);
    };
  }, [messages, showSingle, scrollRef, selected.mail.id]);
  return (
    <>
      <MailSummaryLayer>
        {showSingle ? (
          <ScrollArea
            className="reader-scroll"
            type="always"
            viewportRef={scrollRef}
            viewportProps={
              {
                id: "mail-reader-content",
                "data-mail-debug-region": "",
              } as ComponentProps<"div">
            }
          >
            <div className="reader-scroll-content">
              <ParseWarnings mail={selected.mail} />
              <OpenPgpBanner
                mailId={selected.mail.id}
                pgp={selected.pgp}
                attachments={selected.attachments}
                onReload={onReloadDetail}
              />
              <MailAttachmentNotice
                reported={
                  !!selected.mail.hasAttachments && !selected.attachments.length
                }
              />
              <TranslatableMailBody
                key={`${selected.mail.id}:${selected.mail.hash}:${selected.pgp?.encryptionState ?? ""}`}
                mailId={selected.mail.id}
                mailDate={selected.mail.date}
                subject={selected.mail.subject}
                subjectContainer={subjectContainer}
                onAddWorkItem={onAddWorkItem}
                html={selected.html}
                body={selected.mail.body}
                encrypted={!!selected.pgp?.encrypted}
                actionsContainer={translationActions}
                onOpenLink={onLink}
              />
              <MailAttachments
                mailId={selected.mail.id}
                demo={demo}
                attachments={selected.attachments}
                onPreview={
                  onAttachmentPreview
                    ? (index, name) =>
                        onAttachmentPreview(selected.mail, index, name)
                    : undefined
                }
                onDownload={(index, name) =>
                  onAttachment(selected.mail, index, name)
                }
              />
            </div>
          </ScrollArea>
        ) : (
          <ScrollArea
            className={`reader-scroll conversation-scroll${locating ? " locating" : ""}`}
            type="always"
            viewportRef={scrollRef}
            viewportProps={
              {
                id: "mail-reader-content",
                "data-mail-debug-region": "",
              } as ComponentProps<"div">
            }
          >
            <div
              className="reader-scroll-content conversation-stream"
              ref={stream}
            >
              {(messages.length > 1 ||
                (loadedThread !== selected.mail.id &&
                  ((selected.mail.conversationCount ?? 1) > 1 ||
                    Boolean(selected.mail.inReplyTo?.length)))) && (
                <div className="conversation-start">
                  {loadedThread === selected.mail.id ? (
                    <Badge variant="secondary">
                      {messages.length}
                      {t("reader.conversation.messagesConversation")}
                    </Badge>
                  ) : (
                    <span
                      className="conversation-start-skeleton"
                      aria-hidden="true"
                    />
                  )}
                  <span>{t("reader.conversation.chronologicalOrder")}</span>
                </div>
              )}
              {error && (
                <div role="alert" className="turn-error">
                  {t("reader.conversation.loadConversationFailed")}
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => setRetry((n) => n + 1)}
                  >
                    {t("reader.conversation.reloadConversation")}
                  </Button>
                </div>
              )}
              {hiddenEarlierCount > 0 && (
                <div className="flex justify-center py-2">
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      captureViewportPin();
                      setVisibleWindow((n) => n + WINDOW_STEP);
                    }}
                  >
                    {t("reader.conversation.loadEarlier", {
                      value0: hiddenEarlierCount,
                    })}
                  </Button>
                </div>
              )}
              {visibleMessages.map((mail) => (
                <Turn
                  key={mail.id}
                  mail={mail}
                  isSelected={mail.id === selected.mail.id}
                  detail={
                    mail.id === selected.mail.id
                      ? selected
                      : (details[mail.id] ?? null)
                  }
                  detailError={detailErrors[mail.id] ?? ""}
                  own={own(mail)}
                  demo={demo}
                  onReply={onReply}
                  onReedit={onReedit}
                  onExport={onExport}
                  onAttachment={onAttachment}
                  onAttachmentPreview={onAttachmentPreview}
                  onAction={onAction}
                  onLink={onLink}
                  onComposeAddress={onComposeAddress}
                  onAddContact={onAddContact}
                  onRetryDetail={retryDetail}
                  onBodyReady={handleTurnBodyReady}
                  translationActions={
                    mail.id === readingId ? translationActions : null
                  }
                  subjectContainer={subjectContainer}
                  onAddWorkItem={onAddWorkItem}
                />
              ))}
            </div>
          </ScrollArea>
        )}
        {!showSingle && newBelow && (
          <Button
            variant="secondary"
            size="sm"
            className="new-conversation-mail"
            onClick={bottom}
          >
            <ArrowDown size={14} />
            {t("reader.conversation.newMessagesView")}
          </Button>
        )}
        {!showSingle && messages.length > 1 && (
          <div className="reader-jump-controls">
            <Button
              variant="secondary"
              size="icon"
              className="reader-jump-latest"
              onClick={() => step(-1)}
              title={t("reader.conversation.previousMessage")}
              aria-label={t("reader.conversation.previousMessage")}
            >
              <ChevronUp className="size-4" />
            </Button>
            <Button
              variant="secondary"
              size="icon"
              className="reader-jump-latest"
              onClick={() =>
                jumpTo(messages[messages.length - 1]?.id ?? selected.mail.id)
              }
              title={t("reader.conversation.jumpToLatest")}
              aria-label={t("reader.conversation.jumpToLatest")}
            >
              <ArrowDown className="size-4" />
            </Button>
            <Button
              variant="secondary"
              size="icon"
              className="reader-jump-latest"
              onClick={() => step(1)}
              title={t("reader.conversation.nextMessage")}
              aria-label={t("reader.conversation.nextMessage")}
            >
              <ChevronDown className="size-4" />
            </Button>
          </div>
        )}
      </MailSummaryLayer>
      {!showSingle && targetDetail && !editorOpen && !selected.mail.trashed && (
        <QuickReply
          key={targetDetail.mail.id}
          target={targetDetail}
          accounts={accounts}
          onEdit={onEdit}
          onSent={onSent}
          onEditing={setReplying}
        />
      )}
    </>
  );
}
