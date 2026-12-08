import { queueSendWithUndo } from "@/lib/send-undo-toast";
import type { WorkItem } from "@/lib/workbench";
import { t } from "@/lib/i18n";
import {
  useCallback,
  useEffect,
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
import { prepareCompose } from "../lib/compose-format";
import { signatureContent } from "../lib/signatures";
import {
  displayAddresses,
  parseAddresses,
  replyRecipients,
} from "../lib/addresses";
import { mailTime, replyHeaders } from "../lib/conversations";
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

function Turn({
  mail,
  selected,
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
  onLoaded,
  translationActions,
  subjectContainer,
  onAddWorkItem,
}: {
  mail: Mail;
  selected: Detail | null;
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
  onLoaded: (detail: Detail) => void;
  translationActions: HTMLElement | null;
  subjectContainer?: HTMLElement | null;
  onAddWorkItem?: (item: WorkItem) => void;
}) {
  const [localActions, setLocalActions] = useState<HTMLDivElement | null>(null);
  const [detail, setDetail] = useState<Detail | null>(selected);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const senderOnBehalfOf =
    detail?.mail.senderOnBehalfOf || mail.senderOnBehalfOf;
  useEffect(() => {
    let live = true;
    setError("");
    if (selected) {
      setDetail(selected);
      onLoaded(selected);
    } else
      void call<Detail>("mail_detail", { id: mail.id })
        .then((d) => {
          if (live) {
            setDetail(d);
            onLoaded(d);
          }
        })
        .catch((e) => {
          if (live) setError(String(e));
        });
    return () => {
      live = false;
    };
  }, [
    mail.id,
    mail.hash,
    selected?.mail.id,
    selected?.mail.hash,
    retry,
    onLoaded,
  ]);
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
        <time dateTime={mail.date}>{mailTime(mail.date)}</time>
        {detail && (
          <OpenPgpIndicator
            mailId={mail.id}
            pgp={detail.pgp}
            attachments={detail.attachments}
            onReload={() => setRetry((n) => n + 1)}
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
        {!selected && <div className="shrink-0" ref={setLocalActions} />}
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
          error ? (
            <div role="alert" className="turn-error">
              {t("reader.loadBodyFailed")}
              <Button
                variant="outline"
                size="sm"
                onClick={() => setRetry((n) => n + 1)}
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
              onReload={() => setRetry((n) => n + 1)}
            />
            <TranslatableMailBody
              key={`${mail.id}:${mail.hash}:${detail.pgp?.encryptionState ?? ""}`}
              mailId={mail.id}
              mailDate={mail.date}
              subject={detail.mail.subject}
              subjectContainer={selected ? subjectContainer : null}
              onAddWorkItem={onAddWorkItem}
              html={detail.html}
              body={detail.mail.body}
              encrypted={!!detail.pgp?.encrypted}
              title={t("reader.conversation.messageBody", { value0: mail.id })}
              actionsContainer={selected ? translationActions : localActions}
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
}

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
          existing || {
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
                  onEdit(draft);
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
}) {
  const [messages, setMessages] = useState<Mail[]>([selected.mail]);
  const [details, setDetails] = useState<Record<string, Detail>>({
    [selected.mail.id]: selected,
  });
  const [error, setError] = useState("");
  // 打开长对话时先藏住阅读区，让底下的拉底、跳转、对齐、ResizeObserver
  // 修正全部在不可见状态下跑完、稳定后再淡入。爹地看到的是「点开停顿极短，
  // 然后直接是最后一封」，而不是闪几下。
  const [locating, setLocating] = useState(false);
  // 3 秒兜底定时器：切邮件/卸载时必须清掉，否则会把下一封的定位提前揭开。
  const locatingTimer = useRef(0);
  // 无屏取样开关（ANSER_UI_PROBE）；未启用时一行都不采。
  const probeOn = useRef(false);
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
  // 用户一旦自己滚了，就不要再把他拽回最新那封。
  const userScrolled = useRef(false);
  // 本次打开要停在哪个 turn（最新那封），正文加载完再对齐一次用。
  const jumpedNewest = useRef("");
  // 打开对话时把最新那封对齐到顶端；正文（HTML/iframe）加载会改变高度，
  // 所以按「实测偏差 < 4px」判定，而不是固定帧数。
  const alignNewest = useCallback(
    (budget = 600) => {
      const scroll = scrollRef.current;
      const content =
        stream.current ??
        scroll?.querySelector<HTMLElement>(".conversation-stream");
      if (!scroll || !content || userScrolled.current) return;
      // scrollRef 不一定是真正的滚动节点（ScrollArea 把滚动放在外层），
      // 拿它算 delta 会永远「没对齐」，于是一路重试到预算用光。
      const root =
        scroll.closest<HTMLElement>('[data-slot="scroll-area"]') ?? scroll;
      const turns = [
        ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
      ];
      const newest = turns[turns.length - 1];
      if (!newest) {
        // 一个 750 封的对话要几秒钟才把最后一个 turn 挂上去，纯帧计数会等不到。
        // 先把视图滚到底，用户至少能看见最新那封，等节点出现再精确对齐。
        root.scrollTop = root.scrollHeight;
        if (budget > 0) requestAnimationFrame(() => alignNewest(budget - 1));
        return;
      }
      const delta =
        newest.getBoundingClientRect().top - root.getBoundingClientRect().top;
      if (Math.abs(delta) < 4) {
        anchoring.current = false;
        pinned.current = false;
        automaticScrollTop.current = root.scrollTop;
        return;
      }
      newest.scrollIntoView({
        block: "start",
        inline: "nearest",
        behavior: "instant" as ScrollBehavior,
      });
      if (budget > 0) requestAnimationFrame(() => alignNewest(budget - 1));
    },
    [scrollRef],
  );
  useEffect(() => {
    const scroll = scrollRef.current;
    if (!scroll) return;
    const stop = () => {
      userScrolled.current = true;
    };
    scroll.addEventListener("wheel", stop, { passive: true });
    scroll.addEventListener("touchstart", stop, { passive: true });
    scroll.addEventListener("keydown", stop);
    return () => {
      scroll.removeEventListener("wheel", stop);
      scroll.removeEventListener("touchstart", stop);
      scroll.removeEventListener("keydown", stop);
    };
  }, [scrollRef]);
  // 每封正文（HTML/iframe）加载完都会撑高布局，登录/图片延迟更明显；
  // details 一变就再对齐一次，直到偏差进 4px 或者用户动手。
  useEffect(() => {
    if (!jumpedNewest.current || userScrolled.current) return;
    if (jumpedThread.current !== selected.mail.id) return;
    alignNewest();
  }, [details, alignNewest, selected.mail.id]);
  // 已经为哪个对话做过「打开即定位到最新那封」：只做一次，
  // 否则同步/刷新把 revision 抬高时会重新把视图拉回最新，看起来像"弹回来"。
  const jumpedThread = useRef("");
  const automaticScrollTop = useRef(0);
  const loaded = useCallback(
    (detail: Detail) =>
      setDetails((d) =>
        d[detail.mail.id] === detail ? d : { ...d, [detail.mail.id]: detail },
      ),
    [],
  );
  const bottom = useCallback(() => {
    const scroll = scrollRef.current;
    const root =
      scroll?.closest<HTMLElement>('[data-slot="scroll-area"]') ?? scroll;
    if (root) root.scrollTo(0, root.scrollHeight);
    anchoring.current = false;
    automaticScrollTop.current = root?.scrollTop || 0;
    pinned.current = true;
    setNewBelow(false);
  }, [scrollRef]);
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
      // 只让浏览器滚一次：scrollIntoView 已经把这封的头部对齐到顶端，之后再按
      // rect 差值手动修正一次等于把偏移加倍；ScrollArea 的真实滚动节点不是
      // scrollRef 时偏得更多。
      turn.scrollIntoView({
        block: "start",
        inline: "nearest",
        behavior: "instant" as ScrollBehavior,
      });
      anchoring.current = false;
      automaticScrollTop.current = (
        scroll.closest<HTMLElement>('[data-slot="scroll-area"]') ?? scroll
      ).scrollTop;
      pinned.current = false;
      setReadingId(id);
      return true;
    },
    [scrollRef],
  );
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
      if (target) jumpTo(target.id);
    },
    [messages, readingId, jumpTo, scrollRef],
  );
  useEffect(() => {
    // 切换邮件：先只留下当前这封，别让上一封的线程在首帧闪一下。
    setMessages([selected.mail]);
    setDetails((current) => ({ ...current, [selected.mail.id]: selected }));
    setLoadedThread("");
    setReadingId(selected.mail.id);
    anchoring.current = true;
    pinned.current = true;
    jumpedThread.current = "";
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
      locatingTimer.current = window.setTimeout(() => setLocating(false), 3000);
    }
  }, [selected.mail.id, singleMessage]);
  useEffect(() => () => window.clearTimeout(locatingTimer.current), []);
  useEffect(() => {
    let live = true;
    if (singleMessage) return;
    void call<Mail[]>("mail_conversation", { id: selected.mail.id })
      .then((list) => {
        if (!live) return;
        setMessages(list.length ? list : [selected.mail]);
        setLoadedThread(selected.mail.id);
        // 打开邮件停在最新那封的最上方，只在真正打开这个对话时做一次；
        // 后续 revision 变化（同步、刷新）不再动滚动位置。
        if (jumpedThread.current !== selected.mail.id) {
          jumpedThread.current = selected.mail.id;
          // locating 已经在上面的 effect 里同步置位，这里只保证兜底定时器还在。
          window.clearTimeout(locatingTimer.current);
          locatingTimer.current = window.setTimeout(
            () => setLocating(false),
            3000,
          );
          const newestId = (list.length ? list[list.length - 1] : selected.mail)
            .id;
          jumpedNewest.current = newestId;
          if (scrollRef.current)
            scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
          jumpTo(newestId);
          // 正文加载会撑高布局，跳的那一刻高度还没定；这里持续对齐到
          // 「最新那封的头距离阅读区顶端 < 4px」为止，用户一动就停。
          alignNewest();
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
        if (live) setError(String(e));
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
        probeOn.current = Boolean(r?.enabled);
      })
      .catch(() => {});
  }, []);
  // R22 取样：打开一封后 2.5 秒内每帧记录滚动位置与内容透明度，交给主进程落盘。
  // 判据：内容一旦可见（op≥1），之后不得再出现滚动位移。
  useEffect(() => {
    if (!import.meta.env.DEV || !probeOn.current || singleMessage) return;
    if (loadedThread !== selected.mail.id) return;
    const root =
      scrollRef.current?.closest<HTMLElement>('[data-slot="scroll-area"]') ??
      scrollRef.current;
    if (!root) return;
    const frames: string[] = [];
    const started = performance.now();
    let timer = 0;
    const tick = () => {
      const el = stream.current;
      frames.push(
        JSON.stringify({
          t: Math.round(performance.now() - started),
          top: Math.round(root.scrollTop),
          h: Math.round(root.scrollHeight),
          op: el ? Number(getComputedStyle(el).opacity || "1") : -1,
        }),
      );
      if (performance.now() - started < 2500) {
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
  }, [loadedThread, selected.mail.id, singleMessage]);
  useEffect(() => {
    const scroll = scrollRef.current,
      content = stream.current;
    if (!scroll || !content) return;
    const root =
      scroll.closest<HTMLElement>('[data-slot="scroll-area"]') ?? scroll;
    let stable: number | undefined;
    const changed = () => {
      if (anchoring.current) {
        // 锚定「对话流最后一封」（也就是最新那封）的头部，而不是点开的那封：
        // 点开旧邮件时用被点的那封当锚点，会把视图拉回旧邮件，正是爹地
        // 复报的「显示的不是最新的那封」。
        //
        // 滚动读写一律走 root：scrollRef 指向的是内容层，真正的滚动节点是
        // 外层 ScrollArea。jumpTo 之外如果还用 scroll 算差值，正文一加载
        // 高度变化就把视图再推偏一次。
        const turns = [
          ...content.querySelectorAll<HTMLElement>("[data-mail-id]"),
        ];
        const turn = turns[turns.length - 1];
        if (!turn) return;
        const delta =
          turn.getBoundingClientRect().top - root.getBoundingClientRect().top;
        if (Math.abs(delta) >= 4) {
          root.scrollTop += delta;
          pinned.current = false;
        }
        // 稳定判据不再是「离顶不到 4px」——750 封的正文和图片会一直撑高，
        // 那个条件几秒都满足不了，只能等到 3 秒兜底，露出时又没对齐完，
        // 看着就是跳到中间某封。改成：高度停止变化满 150ms 就算稳定，
        // 那一刻直接贴底（贴底必然是最新那封），再露出来。
        clearTimeout(stable);
        stable = window.setTimeout(() => {
          root.scrollTop = root.scrollHeight;
          automaticScrollTop.current = root.scrollTop;
          anchoring.current = false;
          setLocating(false);
        }, 150);
      } else if (pinned.current) root.scrollTo(0, root.scrollHeight);
      automaticScrollTop.current = root.scrollTop;
    };
    const scrolled = () => {
      // WebKit also emits scroll during iframe/body layout. Only explicit
      // user input releases the initial selected-message anchor.
      if (anchoring.current) return;
      if (Math.abs(root.scrollTop - automaticScrollTop.current) < 2) return;
      pinned.current =
        root.scrollHeight - root.scrollTop - root.clientHeight < 96;
      if (pinned.current) setNewBelow(false);
    };
    const interact = () => {
      anchoring.current = false;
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
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(changed);
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(content);
    scroll.addEventListener("scroll", scrolled);
    root.addEventListener("wheel", interact, { passive: true, capture: true });
    root.addEventListener("touchstart", interact, {
      passive: true,
      capture: true,
    });
    root.addEventListener("pointerdown", interact, true);
    root.addEventListener("keydown", key, true);
    schedule();
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(stable);
      observer.disconnect();
      scroll.removeEventListener("scroll", scrolled);
      root.removeEventListener("wheel", interact, true);
      root.removeEventListener("touchstart", interact, true);
      root.removeEventListener("pointerdown", interact, true);
      root.removeEventListener("keydown", key, true);
    };
  }, [scrollRef, messages, selected.mail.id]);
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
  const showSingle =
    singleMessage ||
    (messages.length === 1 &&
      (selected.mail.conversationCount || 1) === 1 &&
      !selected.mail.inReplyTo?.length &&
      !selected.mail.references?.length);
  useEffect(() => {
    const root = scrollRef.current;
    if (!root || showSingle || typeof IntersectionObserver === "undefined")
      return;
    const turns = Array.from(
      root.querySelectorAll<HTMLElement>("article[data-mail-id]"),
    );
    if (!turns.length) return;
    const ratios = new Map<string, number>();
    const observer = new IntersectionObserver(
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
    turns.forEach((turn) => observer.observe(turn));
    const clicked = (event: Event) => {
      const target = event.target as HTMLElement | null;
      const turn = target?.closest<HTMLElement>("article[data-mail-id]");
      const id = turn?.dataset.mailId;
      if (id) setReadingId(id);
    };
    root.addEventListener("pointerdown", clicked, true);
    return () => {
      observer.disconnect();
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
              {messages.map((mail) => (
                <Turn
                  key={mail.id}
                  mail={mail}
                  selected={mail.id === selected.mail.id ? selected : null}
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
                  onLoaded={loaded}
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
        {!showSingle && (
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
