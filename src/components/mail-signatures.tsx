import { MiddleTruncateFilename } from "./middle-truncate-filename";
import { t } from "@/lib/i18n";
import { useEffect, useRef, useState } from "react";
import { AlertCircle, Download, FileUp, LoaderCircle, X } from "lucide-react";
import { toast } from "sonner";
import { call, publicPreview } from "@/lib/api";
import type {
  Account,
  AppleMailSignaturePreview,
  MailSignature,
} from "@/lib/types";
import {
  emptySignature,
  importSignature,
  plainSignatureToHtml,
  signatureContent,
} from "@/lib/signatures";
import { htmlToText, textToHtml } from "@/lib/compose-format";
import { cn } from "@/lib/utils";
import { MailContent } from "./mail-content";
import { Badge } from "./ui/badge";
import { Button, ButtonLabel } from "./ui/button";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
  CardAction,
} from "./ui/card";
import { Field, FieldLabel, FieldDescription } from "./ui/field";
import { Textarea } from "./ui/textarea";
import { Input } from "./ui/input";
import { Checkbox } from "./ui/checkbox";
import { Switch } from "./ui/switch";
import { Separator } from "./ui/separator";
import { Alert, AlertTitle, AlertDescription } from "./ui/alert";
import { Collapsible, CollapsibleContent } from "./ui/collapsible";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { ScrollArea } from "./ui/scroll-area";
import { SelectField, SelectOption } from "./ui/select-field";
export function MailSignatures({ accounts }: { accounts: Account[] }) {
  const [accountId, setAccountId] = useState(accounts[0]?.id || "");
  const [signature, setSignature] = useState(emptySignature);
  const [saved, setSaved] = useState(emptySignature);
  const [busy, setBusy] = useState(false),
    [loading, setLoading] = useState(false),
    [error, setError] = useState("");
  const file = useRef<HTMLInputElement>(null),
    revision = useRef(0),
    fileRevision = useRef(0);
  const [loadedAccountId, setLoadedAccountId] = useState("");
  const [appleMailOpen, setAppleMailOpen] = useState(false);
  const [appleMailLoading, setAppleMailLoading] = useState(false);
  const [appleMailItems, setAppleMailItems] = useState<
    AppleMailSignaturePreview[]
  >([]);
  const [appleMailError, setAppleMailError] = useState("");
  const savedSignature = useRef(emptySignature());
  const formatDrafts = useRef<{ plain?: string; html?: string }>({});
  const selected = useRef(accountId);
  selected.current = accountId;
  useEffect(() => {
    if (!accounts.some((a) => a.id === accountId))
      setAccountId(accounts[0]?.id || "");
  }, [accounts, accountId]);
  useEffect(() => {
    const current = ++revision.current;
    fileRevision.current++;
    setError("");
    setSignature(emptySignature());
    setSaved(emptySignature());
    setLoadedAccountId("");
    formatDrafts.current = {};
    if (!accountId) return;
    setLoading(true);
    void call<MailSignature>("mail_signature", { accountId })
      .then((value) => {
        if (revision.current === current) {
          savedSignature.current = value;
          formatDrafts.current = {
            [value.useHtml ? "html" : "plain"]: value.text,
          };
          setSaved(value);
          setSignature(value);
          setLoadedAccountId(accountId);
        }
      })
      .catch((e) => {
        if (revision.current === current) setError(String(e));
      })
      .finally(() => {
        if (revision.current === current) setLoading(false);
      });
    return () => {
      revision.current++;
    };
  }, [accountId]);
  async function save() {
    if (busy || loading || !accountId || loadedAccountId !== accountId) return;
    const id = accountId;
    setBusy(true);
    setError("");
    try {
      await call("save_mail_signature", { accountId: id, signature });
      if (selected.current === id) {
        savedSignature.current = signature;
        formatDrafts.current[signature.useHtml ? "html" : "plain"] =
          signature.text;
        setSaved(signature);
        toast.success(t("settings.signature.savedNewMessagesReplies"));
      }
    } catch (e) {
      if (selected.current === id) setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function toggle(enabled: boolean) {
    if (busy || loading || !accountId || loadedAccountId !== accountId) return;
    const id = accountId;
    // Toggle only the persisted enabled flag; keep unsaved edits in the editor.
    const config = { ...savedSignature.current, enabled };
    setBusy(true);
    setError("");
    try {
      await call("save_mail_signature", { accountId: id, signature: config });
      if (selected.current === id) {
        savedSignature.current = config;
        setSaved(config);
        setSignature((current) => ({ ...current, enabled }));
      }
    } catch (e) {
      if (selected.current === id) setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function openAppleMailImport() {
    if (publicPreview || !accountId) return;
    setAppleMailOpen(true);
    setAppleMailLoading(true);
    setAppleMailError("");
    try {
      const items = await call<AppleMailSignaturePreview[]>(
        "preview_apple_mail_signatures",
      );
      setAppleMailItems(items ?? []);
    } catch (e) {
      setAppleMailError(String(e));
      setAppleMailItems([]);
    } finally {
      setAppleMailLoading(false);
    }
  }
  function applyAppleMailSignature(item: AppleMailSignaturePreview) {
    const useHtml = Boolean(item.html.trim());
    const nextText = useHtml ? item.html : item.text;
    formatDrafts.current[useHtml ? "html" : "plain"] = nextText;
    setSignature((current) => ({
      ...current,
      enabled: true,
      useHtml,
      text: nextText,
      fileName: "",
      fileText: "",
      fileHtml: "",
    }));
    setAppleMailOpen(false);
    toast.success(
      t("settings.signature.appleMailLoaded", { value0: item.name }),
    );
  }
  const content = signatureContent(accountId, signature);
  function changeFormat(useHtml: boolean) {
    if (signature.useHtml === useHtml) return;
    const text =
      formatDrafts.current[useHtml ? "html" : "plain"] ??
      (useHtml
        ? plainSignatureToHtml(signature.text)
        : htmlToText(signature.text));
    setSignature({ ...signature, useHtml, text });
  }
  const dirty =
    signature.text !== saved.text ||
    signature.useHtml !== saved.useHtml ||
    signature.fileName !== saved.fileName ||
    signature.fileText !== saved.fileText ||
    signature.fileHtml !== saved.fileHtml;
  return (
    <>
      <Collapsible open={signature.enabled} asChild>
      <Card className="signature-settings-card">
        <CardHeader>
          <CardTitle>{t("settings.signature.emailSignature")}</CardTitle>
          <CardDescription>
            {accounts.length
              ? t("settings.signature.accountOwnSignatureExisting")
              : t("settings.signature.addSendingAccountSet")}
          </CardDescription>
          <CardAction className="flex flex-wrap items-center gap-3">
            <Field className="w-56 max-w-full">
              <FieldLabel className="sr-only">
                {t("settings.signature.sendingAccount")}
              </FieldLabel>
              <SelectField
                className="w-full"
                aria-label={t("settings.signature.account")}
                value={accountId}
                disabled={busy || !accounts.length}
                onValueChange={setAccountId}
              >
                {accounts.map((a) => (
                  <SelectOption key={a.id} value={a.id}>
                    {a.name} · {a.email}
                  </SelectOption>
                ))}
              </SelectField>
            </Field>

            <Switch
              id="signature-enabled"
              aria-label={t("settings.signature.enableEmailSignature")}
              aria-controls="signature-settings-content"
              aria-expanded={signature.enabled}
              checked={signature.enabled}
              disabled={
                busy || loading || loadedAccountId !== accountId || !accountId
              }
              onCheckedChange={(enabled) => void toggle(enabled)}
            />
          </CardAction>
        </CardHeader>
        {error && (
          <CardContent>
            <Alert variant="destructive">
              <AlertCircle />
              <AlertTitle>{t("settings.signature.notSaved")}</AlertTitle>
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          </CardContent>
        )}
        <CollapsibleContent id="signature-settings-content" asChild>
          <CardContent className="mail-signature-layout">
            <div className="mail-signature-toolbar">
              <div className="mail-signature-toolbar-controls">
                <Field orientation="horizontal" className="w-auto">
                  <Checkbox
                    id="signature-html"
                    checked={signature.useHtml}
                    disabled={!accountId || busy || loading}
                    onCheckedChange={(checked) =>
                      changeFormat(checked === true)
                    }
                  />
                  <FieldLabel htmlFor="signature-html">
                    {t("settings.signature.html")}
                  </FieldLabel>
                </Field>
                <Separator
                  orientation="vertical"
                  className="mail-signature-toolbar-divider"
                />
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-medium">
                    {t("settings.signature.file")}
                  </span>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={publicPreview || !accountId || busy || loading}
                    onClick={() => file.current?.click()}
                  >
                    <FileUp data-icon="inline-start" />
                    {t("settings.signature.chooseFile")}
                  </Button>
                  {!publicPreview && (
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={!accountId || busy || loading}
                      onClick={() => void openAppleMailImport()}
                    >
                      <Download data-icon="inline-start" />
                      {t("settings.signature.importAppleMail")}
                    </Button>
                  )}
                  {signature.fileName && (
                    <>
                      <Badge variant="secondary" className="max-w-52">
                        <MiddleTruncateFilename name={signature.fileName} />
                      </Badge>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={t("settings.signature.removeSignatureFile")}
                        disabled={busy || loading}
                        onClick={() => {
                          fileRevision.current++;
                          setSignature((v) => ({
                            ...v,
                            fileName: "",
                            fileText: "",
                            fileHtml: "",
                          }));
                        }}
                      >
                        <X />
                      </Button>
                    </>
                  )}
                  <Input
                    ref={file}
                    type="file"
                    className="sr-only"
                    aria-label={t("settings.signature.importSignatureFile")}
                    disabled={publicPreview || !accountId || busy || loading}
                    accept=".txt,.html,.htm,.png,.jpg,.jpeg,.gif,.webp"
                    onChange={(e) => {
                      const input = e.target.files?.[0],
                        id = accountId;
                      const fileEpoch = ++fileRevision.current;
                      e.target.value = "";
                      if (input && !publicPreview)
                        void importSignature(input)
                          .then((value) => {
                            if (
                              selected.current === id &&
                              fileRevision.current === fileEpoch
                            )
                              setSignature((v) => ({ ...v, ...value }));
                          })
                          .catch((e) => toast.error(String(e)));
                    }}
                  />
                </div>
              </div>
              <FieldDescription className="mail-signature-toolbar-hint">
                {t("settings.signature.importedContentRemainsAvailable")}
              </FieldDescription>
            </div>
            <div className="mail-signature-content">
              <div
                className={cn("signature-editor-grid", {
                  "has-preview": signature.useHtml || !!signature.fileHtml,
                })}
              >
                <Field data-disabled={!accountId || busy || loading}>
                  <FieldLabel htmlFor="signature-text">
                    {signature.useHtml
                      ? t("compose.htmlSource")
                      : t("settings.signature.content")}
                  </FieldLabel>
                  <Textarea
                    id="signature-text"
                    rows={12}
                    className="signature-editor-area"
                    disabled={!accountId || busy || loading}
                    value={signature.text}
                    onChange={(e) => {
                      const text = e.target.value;
                      formatDrafts.current[
                        signature.useHtml ? "html" : "plain"
                      ] = text;
                      setSignature((v) => ({ ...v, text }));
                    }}
                    placeholder={
                      signature.useHtml
                        ? t("settings.signature.pBestRegardsBr")
                        : t("settings.signature.bestRegardsNameCompany")
                    }
                  />
                </Field>
                {(signature.useHtml || signature.fileHtml) && (
                  <Field>
                    <FieldLabel id="signature-preview-label">
                      {t("settings.signature.preview")}
                    </FieldLabel>
                    <div
                      className="signature-preview-frame min-w-0 rounded-md border border-border/70 bg-secondary/35"
                      role="region"
                      aria-labelledby="signature-preview-label"
                    >
                      <div className="min-h-0 flex-1 overflow-auto px-3 py-2">
                        <MailContent
                          html={content.html || textToHtml(content.body)}
                          title={t("settings.signature.preview")}
                          onOpenLink={() => {}}
                        />
                      </div>
                    </div>
                  </Field>
                )}
              </div>
              {signature.fileName && !signature.fileHtml && (
                <Field>
                  <FieldLabel htmlFor="signature-file-content">
                    {t("settings.signature.importedText")}
                  </FieldLabel>
                  <Textarea
                    id="signature-file-content"
                    readOnly
                    value={signature.fileText}
                    rows={5}
                  />
                  <FieldDescription>
                    {t("settings.signature.importReplaceFileContent")}
                  </FieldDescription>
                </Field>
              )}
            </div>
            <div className="mail-signature-footer">
              <Button
                variant={dirty ? "default" : "outline"}
                aria-busy={busy}
                disabled={
                  !accountId || busy || loading || loadedAccountId !== accountId
                }
                onClick={() => void save()}
              >
                <ButtonLabel
                  reserve={[
                    t("settings.signature.saveSignature"),
                    t("common.saving"),
                  ]}
                >
                  {busy
                    ? t("common.saving")
                    : t("settings.signature.saveSignature")}
                </ButtonLabel>
              </Button>
              <Badge variant="outline">
                {dirty ? t("common.unsaved") : t("ai.settings.saved")}
              </Badge>
            </div>
          </CardContent>
        </CollapsibleContent>
      </Card>
      </Collapsible>
      <Dialog open={appleMailOpen} onOpenChange={setAppleMailOpen}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>{t("settings.signature.appleMailTitle")}</DialogTitle>
            <DialogDescription>
              {t("settings.signature.appleMailDesc")}
            </DialogDescription>
          </DialogHeader>
          {appleMailError && (
            <Alert variant="destructive">
              <AlertCircle />
              <AlertDescription>{appleMailError}</AlertDescription>
            </Alert>
          )}
          {appleMailLoading ? (
            <div className="flex items-center gap-2 py-6 text-sm text-muted-foreground">
              <LoaderCircle className="size-4 animate-spin" />
              <span>{t("common.loading")}</span>
            </div>
          ) : appleMailItems.length === 0 ? (
            <p className="py-4 text-sm text-muted-foreground">
              {t("settings.signature.appleMailEmpty")}
            </p>
          ) : (
            <ScrollArea className="max-h-96 pr-3">
              <div className="flex flex-col gap-3">
                {appleMailItems.map((item) => (
                  <div
                    key={item.id}
                    className="rounded-md border border-border/70 p-3 flex flex-col gap-2"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="font-medium text-sm truncate">
                          {item.name}
                        </span>
                        {item.hasImages && (
                          <Badge variant="secondary">
                            {t("settings.signature.appleMailHasImages")}
                          </Badge>
                        )}
                      </div>
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => applyAppleMailSignature(item)}
                      >
                        {t("settings.signature.appleMailUse")}
                      </Button>
                    </div>
                    <div className="rounded border border-border/50 bg-secondary/25 px-3 py-2 max-h-40 overflow-auto">
                      <MailContent
                        html={item.html || textToHtml(item.text)}
                        title={item.name}
                        onOpenLink={() => {}}
                      />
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
              onClick={() => setAppleMailOpen(false)}
            >
              {t("common.cancel")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
