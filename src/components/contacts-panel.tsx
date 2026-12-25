import { t } from "@/lib/i18n";
import { useConfirmation } from "@/hooks/use-confirmation";
import { useEffect, useRef, useState } from "react";
import {
  Plus,
  Search,
  UserRound,
  Users,
  Pencil,
  Trash2,
  Mail,
  X,
  ShieldCheck,
  Upload,
  RefreshCw,
} from "lucide-react";
import { call } from "@/lib/api";
import { hasAddressName, parseAddresses } from "@/lib/addresses";
import type {
  Address,
  Contact,
  ContactGroup,
  PgpImportResult,
  PgpKeyInfo,
} from "@/lib/types";
import { formatFingerprint } from "./openpgp-banner";
import { Button } from "./ui/button";
import { Badge } from "./ui/badge";
import { Input } from "./ui/input";
import { Textarea } from "./ui/textarea";
import { Separator } from "./ui/separator";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
} from "./ui/input-group";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "./ui/empty";
import { Label } from "./ui/label";
import { SidebarTrigger } from "./ui/sidebar";
import { Skeleton } from "./ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "./ui/dialog";
import { toast } from "sonner";

export function ContactsPanel({
  initial,
  onCompose,
  onComposeGroup,
}: {
  initial: Address | null;
  onCompose: (address: Address) => void;
  onComposeGroup?: (to: string) => void;
}) {
  const { askConfirmation, confirmationDialog } = useConfirmation();
  const [contacts, setContacts] = useState<Contact[]>([]),
    [contactGroups, setContactGroups] = useState<ContactGroup[]>([]),
    [pgpKeys, setPgpKeys] = useState<PgpKeyInfo[]>([]),
    [keyPaste, setKeyPaste] = useState(""),
    [importingKey, setImportingKey] = useState(false),
    [search, setSearch] = useState(""),
    [sourceFilter, setSourceFilter] = useState<
      "all" | "manual" | "auto" | "groups"
    >("all"),
    [syncingAuto, setSyncingAuto] = useState(false),
    [syncingGroups, setSyncingGroups] = useState(false);
  const [editing, setEditing] = useState<Contact | null>(
    initial ? { ...initial, id: crypto.randomUUID() } : null,
  );
  const [editingGroup, setEditingGroup] = useState<{
    id: string;
    name: string;
    membersText: string;
    sourcePresetId?: string;
    sourcePresetName?: string;
    sourceGroupId?: string;
  } | null>(null);
  const [busy, setBusy] = useState(false),
    [loading, setLoading] = useState(true),
    [loadFailed, setLoadFailed] = useState(false);
  const searchInput = useRef<HTMLInputElement>(null);
  async function refresh() {
    try {
      const [list, keys, groups] = await Promise.all([
        call<Contact[]>("list_contacts"),
        call<PgpKeyInfo[]>("list_pgp_keys").catch(() => [] as PgpKeyInfo[]),
        call<ContactGroup[]>("list_contact_groups").catch(
          () => [] as ContactGroup[],
        ),
      ]);
      setContacts(list);
      setPgpKeys(keys);
      setContactGroups(Array.isArray(groups) ? groups : []);
      setLoadFailed(false);
    } catch (e) {
      setLoadFailed(true);
      toast.error(String(e));
    } finally {
      setLoading(false);
    }
  }
  const pgpKeyFor = (email: string) => {
    const normalized = email.trim().toLowerCase();
    if (!normalized) return undefined;
    return pgpKeys.find(
      (k) => !k.revoked && k.emails.some((e) => e.toLowerCase() === normalized),
    );
  };
  useEffect(() => {
    void refresh();
  }, []);
  async function save() {
    if (!editing) return;
    setBusy(true);
    try {
      await call("save_contact", { contact: editing });
      setEditing(null);
      await refresh();
      toast.success(t("contacts.action.contactSaved"));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function syncAuto() {
    setSyncingAuto(true);
    try {
      const count = await call<number>("sync_auto_contacts");
      await refresh();
      toast.success(t("contacts.refreshedAuto", { value0: count }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSyncingAuto(false);
    }
  }
  async function syncBulkGroups() {
    setSyncingGroups(true);
    try {
      const list = await call<ContactGroup[]>("sync_bulk_groups_to_contacts", {
        extraGroups: null,
        extraLabel: null,
      });
      const safe = Array.isArray(list) ? list : [];
      setContactGroups(safe);
      toast.success(t("contacts.groupsSyncedToast", { value0: safe.length }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSyncingGroups(false);
    }
  }
  async function saveGroup() {
    if (!editingGroup) return;
    setBusy(true);
    try {
      await call<ContactGroup>("save_contact_group", {
        group: {
          id: editingGroup.id,
          name: editingGroup.name.trim(),
          members: editingGroup.membersText
            .split(/\r?\n/)
            .map((line) => line.trim())
            .filter(Boolean),
          source: "manual",
          sourcePresetId: editingGroup.sourcePresetId ?? "",
          sourcePresetName: editingGroup.sourcePresetName ?? "",
          sourceGroupId: editingGroup.sourceGroupId ?? "",
          updatedAt: "",
        },
      });
      setEditingGroup(null);
      await refresh();
      toast.success(t("contacts.groupSavedToast"));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  }
  const filteredBySource = contacts.filter((c) => {
    if (sourceFilter === "manual") return c.source !== "auto";
    if (sourceFilter === "auto") return c.source === "auto";
    return true;
  });
  const matching = filteredBySource.filter((c) =>
    `${c.name} ${c.email}`.toLowerCase().includes(search.toLowerCase()),
  );
  const matchingGroups = contactGroups.filter((g) => {
    if (!search.trim()) return true;
    const needle = search.toLowerCase();
    return `${g.name} ${g.sourcePresetName ?? ""} ${g.members.join(" ")}`
      .toLowerCase()
      .includes(needle);
  });
  const parsedEditingGroupCount = editingGroup
    ? new Set(
        parseAddresses(editingGroup.membersText).map((a) =>
          a.email.trim().toLowerCase(),
        ),
      ).size
    : 0;
  const RENDER_CAP = 200;
  const visible = matching.slice(0, RENDER_CAP);
  const manualCount = contacts.filter((c) => c.source !== "auto").length;
  const autoCount = contacts.length - manualCount;
  const addContact = () =>
    setEditing({ id: crypto.randomUUID(), name: "", email: "" });
  const addGroup = () =>
    setEditingGroup({ id: "", name: "", membersText: "" });
  const clearSearch = () => {
    setSearch("");
    searchInput.current?.focus();
  };
  return (
    <section className="workspace-panel">
      <div className="panel-heading">
        <div className="page-title-row">
          <SidebarTrigger
            title={t("app.toggleSidebar")}
            aria-label={t("app.toggleSidebar")}
          />
          <span className="page-title-text">
            <h1>{t("app.contacts")}</h1>
            {sourceFilter === "groups" ? (
              <span className="page-title-count tabular-nums">
                {t("contacts.groupsCount", { value0: contactGroups.length })}
              </span>
            ) : (
              contacts.length > 0 && (
                <span className="page-title-count tabular-nums">
                  {contacts.length === 1
                    ? t("contacts.localContact")
                    : t("contacts.localContacts", { value0: contacts.length })}
                </span>
              )
            )}
          </span>
        </div>
        <div className="flex items-center gap-2">
          {sourceFilter === "groups" ? (
            <>
              <Button
                variant="outline"
                disabled={syncingGroups}
                onClick={() => void syncBulkGroups()}
              >
                <RefreshCw className={syncingGroups ? "animate-spin" : ""} />
                {t("contacts.syncBulkGroups")}
              </Button>
              <Button onClick={addGroup}>
                <Plus />
                {t("contacts.newGroup")}
              </Button>
            </>
          ) : (
            <>
              <Button
                variant="outline"
                disabled={syncingAuto}
                onClick={() => void syncAuto()}
              >
                <RefreshCw className={syncingAuto ? "animate-spin" : ""} />
                {t("contacts.refreshAuto")}
              </Button>
              {(loading || contacts.length > 0) && (
                <Button onClick={addContact}>
                  <Plus />
                  {t("contacts.addContact")}
                </Button>
              )}
            </>
          )}
        </div>
      </div>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <InputGroup className="contact-search !mb-0">
          <InputGroupAddon>
            <Search />
          </InputGroupAddon>
          <InputGroupInput
            ref={searchInput}
            aria-label={t("contacts.searchContacts")}
            placeholder={
              sourceFilter === "groups"
                ? t("contacts.searchGroups")
                : t("contacts.searchNameEmail")
            }
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          {search && (
            <InputGroupAddon align="inline-end">
              <InputGroupButton
                size="icon-sm"
                aria-label={t("common.clearSearch")}
                onClick={clearSearch}
              >
                <X />
              </InputGroupButton>
            </InputGroupAddon>
          )}
        </InputGroup>
        <div className="flex flex-wrap items-center gap-1">
          {(
            [
              ["all", t("contacts.filter.all"), contacts.length],
              ["manual", t("contacts.filter.saved"), manualCount],
              ...(autoCount > 0
                ? ([["auto", t("contacts.filter.auto"), autoCount]] as const)
                : []),
              ["groups", t("contacts.filter.groups"), contactGroups.length],
            ] as const
          ).map(([key, label, count]) => (
            <Button
              key={key}
              type="button"
              size="sm"
              variant={sourceFilter === key ? "secondary" : "ghost"}
              onClick={() => setSourceFilter(key)}
            >
              {label}
              <span className="ml-1 text-xs text-muted-foreground tabular-nums">
                {count}
              </span>
            </Button>
          ))}
        </div>
      </div>
      {sourceFilter === "groups" ? (
        <div className="contact-list">
          {matchingGroups.map((g) => (
            <article className="contact-group-card" key={g.id}>
              <div className="flex items-start gap-2.5">
                <span className="contact-avatar">
                  <Users size={18} />
                </span>
                <div className="contact-identity">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <strong title={g.name}>{g.name}</strong>
                    <Badge
                      variant="secondary"
                      className="h-4 shrink-0 px-1.5 text-[10px] tabular-nums"
                    >
                      {t("contacts.groupMemberCount", {
                        value0: g.members.length,
                      })}
                    </Badge>
                    <Badge
                      variant="outline"
                      className="h-4 shrink-0 px-1.5 text-[10px] font-normal text-muted-foreground"
                    >
                      {g.source === "bulk"
                        ? g.sourcePresetName
                          ? t("contacts.groupSourceBulkPreset", {
                              value0: g.sourcePresetName,
                            })
                          : t("contacts.groupSourceBulk")
                        : t("contacts.groupSourceManual")}
                    </Badge>
                  </div>
                  <p className="contact-group-members" title={g.members.join(", ")}>
                    {g.members.slice(0, 5).join(", ")}
                    {g.members.length > 5
                      ? ` ${t("contacts.groupMoreMembers", {
                          value0: g.members.length - 5,
                        })}`
                      : ""}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-0.5">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("contacts.composeToGroup")}
                    onClick={() => {
                      const to = g.members.join(", ");
                      if (onComposeGroup) onComposeGroup(to);
                      else onCompose({ name: g.name, email: to });
                    }}
                  >
                    <Mail size={16} />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("contacts.editGroup")}
                    onClick={() =>
                      setEditingGroup({
                        id: g.id,
                        name: g.name,
                        membersText: g.members.join("\n"),
                        sourcePresetId: g.sourcePresetId,
                        sourcePresetName: g.sourcePresetName,
                        sourceGroupId: g.sourceGroupId,
                      })
                    }
                  >
                    <Pencil size={15} />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    title={t("contacts.deleteGroup")}
                    className="contact-delete"
                    onClick={async () => {
                      if (
                        await askConfirmation({
                          title: t("contacts.confirmDeleteGroup"),
                          description: t("contacts.deleteGroupDesc", {
                            value0: g.name,
                          }),
                          action: t("contacts.deleteGroup"),
                          destructive: true,
                        })
                      )
                        void call("delete_contact_group", { id: g.id })
                          .then(refresh)
                          .catch((e) => toast.error(String(e)));
                    }}
                  >
                    <Trash2 size={15} />
                  </Button>
                </div>
              </div>
            </article>
          ))}
          {!loading && matchingGroups.length === 0 && (
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  {search ? <Search /> : <Users />}
                </EmptyMedia>
                <EmptyTitle>
                  {search
                    ? t("contacts.noMatchingGroups")
                    : t("contacts.noGroupsTitle")}
                </EmptyTitle>
                {!search && (
                  <EmptyDescription>
                    {t("contacts.noGroupsDesc")}
                  </EmptyDescription>
                )}
              </EmptyHeader>
              <EmptyContent>
                {search ? (
                  <Button variant="outline" onClick={clearSearch}>
                    {t("common.clearSearch")}
                  </Button>
                ) : (
                  <div className="flex flex-wrap items-center justify-center gap-2">
                    <Button
                      variant="outline"
                      disabled={syncingGroups}
                      onClick={() => void syncBulkGroups()}
                    >
                      <RefreshCw
                        className={syncingGroups ? "animate-spin" : ""}
                      />
                      {t("contacts.syncBulkGroups")}
                    </Button>
                    <Button onClick={addGroup}>
                      <Plus />
                      {t("contacts.newGroup")}
                    </Button>
                  </div>
                )}
              </EmptyContent>
            </Empty>
          )}
        </div>
      ) : (
        <>
          {matching.length > RENDER_CAP && (
            <p className="mb-3 text-xs text-muted-foreground">
              {t("contacts.showingCount", {
                value0: RENDER_CAP,
                value1: matching.length,
              })}
            </p>
          )}
          <div className="contact-list">
        {visible.map((c) => {
          const contactKey = pgpKeyFor(c.email);
          return (
            <article className="contact-card" key={c.id}>
              <span className="contact-avatar">
                <UserRound size={19} />
              </span>
              <div className="contact-identity">
                <div className="flex items-center gap-1.5">
                  <strong title={hasAddressName(c) ? c.name : c.email}>
                    {hasAddressName(c) ? c.name : c.email}
                  </strong>
                  {c.source === "auto" && (
                    <Badge
                      variant="outline"
                      className="h-4 shrink-0 px-1 text-[10px] font-normal text-muted-foreground"
                    >
                      {t("contacts.autoCollectedBadge")}
                    </Badge>
                  )}
                  {contactKey && (
                    <Badge
                      variant="secondary"
                      className="h-4 shrink-0 gap-0.5 px-1 text-[10px]"
                      title={formatFingerprint(contactKey.fingerprint)}
                    >
                      <ShieldCheck size={10} aria-hidden="true" />
                      PGP
                    </Badge>
                  )}
                </div>
                {hasAddressName(c) && <p title={c.email}>{c.email}</p>}
              </div>
              <Button
                variant="ghost"
                size="icon-sm"
                title={t("compose.compose")}
                onClick={() => onCompose(c)}
              >
                <Mail size={16} />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                title={t("contacts.editContact")}
                onClick={() => setEditing(c)}
              >
                <Pencil size={15} />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                title={t("contacts.deleteContact")}
                data-reveal-row-action=""
                className="contact-delete"
                onClick={async () => {
                  if (
                    await askConfirmation({
                      title: t("contacts.confirmDelete"),
                      description: t("contacts.deleteLocalContactRecord", {
                        value0: c.name || c.email,
                      }),
                      action: t("contacts.deleteContact"),
                      destructive: true,
                    })
                  )
                    void call("delete_contact", { id: c.id })
                      .then(refresh)
                      .catch((e) => toast.error(String(e)));
                }}
              >
                <Trash2 size={15} />
              </Button>
            </article>
          );
        })}
        {loading && (
          <>
            <span role="status" className="sr-only">
              {t("contacts.loadingContacts")}
            </span>
            {[0, 1, 2].map((index) => (
              <div className="contact-card" aria-hidden="true" key={index}>
                <Skeleton className="contact-avatar" />
                <div className="contact-identity flex flex-col gap-2">
                  <Skeleton className="h-3 w-24" />
                  <Skeleton className="h-3 w-40 max-w-full" />
                </div>
              </div>
            ))}
          </>
        )}
        {!loading && !visible.length && loadFailed && (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <UserRound />
              </EmptyMedia>
              <EmptyTitle>{t("common.readFailed")}</EmptyTitle>
            </EmptyHeader>
            <EmptyContent>
              <Button
                variant="outline"
                onClick={() => {
                  setLoading(true);
                  void refresh();
                }}
              >
                {t("common.retry")}
              </Button>
            </EmptyContent>
          </Empty>
        )}
        {!loading && !visible.length && !loadFailed && (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                {search ? <Search /> : <UserRound />}
              </EmptyMedia>
              <EmptyTitle>
                {search
                  ? t("contacts.noMatchingContacts")
                  : t("contacts.saveFrequentContacts")}
              </EmptyTitle>
              {!search && (
                <EmptyDescription>
                  {t("contacts.addContactsSenderMenu")}
                </EmptyDescription>
              )}
            </EmptyHeader>
            <EmptyContent>
              {search ? (
                <Button variant="outline" onClick={clearSearch}>
                  {t("common.clearSearch")}
                </Button>
              ) : (
                <Button onClick={addContact}>
                  <Plus />
                  {t("contacts.addContact")}
                </Button>
              )}
            </EmptyContent>
          </Empty>
        )}
          </div>
        </>
      )}
      <Dialog
        open={!!editingGroup}
        onOpenChange={(v) => {
          if (!v && !busy) setEditingGroup(null);
        }}
      >
        <DialogContent className="sm:max-w-[460px]">
          <DialogHeader>
            <DialogTitle>
              {editingGroup?.id
                ? t("contacts.editGroup")
                : t("contacts.newGroup")}
            </DialogTitle>
            <DialogDescription>{t("contacts.groupDialogDesc")}</DialogDescription>
          </DialogHeader>
          {editingGroup && (
            <form
              className="contact-form"
              onSubmit={(e) => {
                e.preventDefault();
                void saveGroup();
              }}
            >
              <div className="field">
                <Label htmlFor="contact-group-name">
                  {t("contacts.groupNameLabel")}
                </Label>
                <Input
                  id="contact-group-name"
                  autoFocus
                  required
                  value={editingGroup.name}
                  placeholder={t("contacts.groupNamePlaceholder")}
                  onChange={(e) =>
                    setEditingGroup({ ...editingGroup, name: e.target.value })
                  }
                />
              </div>
              <div className="field">
                <div className="flex items-center justify-between gap-2">
                  <Label htmlFor="contact-group-members">
                    {t("contacts.groupMembersLabel")}
                  </Label>
                  <span className="text-xs text-muted-foreground tabular-nums">
                    {t("contacts.groupMemberCount", {
                      value0: parsedEditingGroupCount,
                    })}
                  </span>
                </div>
                <Textarea
                  id="contact-group-members"
                  rows={6}
                  required
                  value={editingGroup.membersText}
                  placeholder={t("contacts.groupMembersPlaceholder")}
                  onChange={(e) =>
                    setEditingGroup({
                      ...editingGroup,
                      membersText: e.target.value,
                    })
                  }
                />
              </div>
              <Button
                type="submit"
                disabled={
                  busy ||
                  !editingGroup.name.trim() ||
                  parsedEditingGroupCount === 0
                }
              >
                {busy ? t("common.saving") : t("contacts.saveGroup")}
              </Button>
            </form>
          )}
        </DialogContent>
      </Dialog>
      <Dialog
        open={!!editing}
        onOpenChange={(v) => {
          if (!v && !busy) setEditing(null);
        }}
      >
        <DialogContent className="sm:max-w-[430px]">
          <DialogHeader>
            <DialogTitle>{t("contacts.contactDetails")}</DialogTitle>
            <DialogDescription>
              {t("contacts.savedDeviceAvailableAddress")}
            </DialogDescription>
          </DialogHeader>
          {editing && (
            <form
              className="contact-form"
              onSubmit={(e) => {
                e.preventDefault();
                void save();
              }}
            >
              <div className="field">
                <Label htmlFor="contact-name">{t("common.name")}</Label>
                <Input
                  id="contact-name"
                  autoFocus
                  value={editing.name}
                  onChange={(e) =>
                    setEditing({ ...editing, name: e.target.value })
                  }
                />
              </div>
              <div className="field">
                <Label htmlFor="contact-email">
                  {t("encryption.settings.email")}
                </Label>
                <Input
                  id="contact-email"
                  type="email"
                  required
                  value={editing.email}
                  onChange={(e) =>
                    setEditing({ ...editing, email: e.target.value })
                  }
                />
              </div>
              <Button type="submit" disabled={busy}>
                {busy ? t("common.saving") : t("contacts.saveContact")}
              </Button>
              {editing.email.trim() && (
                <>
                  <Separator className="my-1" />
                  <div className="space-y-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="flex items-center gap-1.5 text-xs font-medium">
                        <ShieldCheck
                          className="h-3.5 w-3.5"
                          aria-hidden="true"
                        />
                        {t("contacts.openpgpPublicKey")}
                      </span>
                      {pgpKeyFor(editing.email) && (
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          className="h-6 px-2 text-xs text-destructive"
                          onClick={async () => {
                            const k = pgpKeyFor(editing.email);
                            if (!k) return;
                            try {
                              await call("delete_pgp_key", {
                                fingerprint: k.fingerprint,
                              });
                              await refresh();
                              toast.success(
                                t("encryption.settings.openpgpKeyRemoved"),
                              );
                            } catch (err) {
                              toast.error(String(err));
                            }
                          }}
                        >
                          {t("contacts.removeKey")}
                        </Button>
                      )}
                    </div>
                    {pgpKeyFor(editing.email) ? (
                      <div className="rounded-md border p-2 text-xs">
                        <div className="flex items-center gap-1.5">
                          <Badge variant="secondary" className="text-[10px]">
                            {pgpKeyFor(editing.email)!.algorithm}
                          </Badge>
                          <span className="truncate text-muted-foreground">
                            {pgpKeyFor(editing.email)!.userIds[0] ||
                              pgpKeyFor(editing.email)!.email}
                          </span>
                        </div>
                        <p className="mt-1 font-mono text-[11px] text-muted-foreground break-all">
                          {formatFingerprint(
                            pgpKeyFor(editing.email)!.fingerprint,
                          )}
                        </p>
                      </div>
                    ) : (
                      <div className="space-y-2">
                        <Textarea
                          rows={4}
                          className="font-mono text-xs"
                          placeholder="-----BEGIN PGP PUBLIC KEY BLOCK-----"
                          value={keyPaste}
                          onChange={(e) => setKeyPaste(e.target.value)}
                        />
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={importingKey || !keyPaste.trim()}
                          onClick={async () => {
                            setImportingKey(true);
                            try {
                              const res = await call<PgpImportResult>(
                                "import_pgp_keys",
                                {
                                  armored: keyPaste,
                                  accountId: null,
                                  passphrase: null,
                                  rememberPassphrase: false,
                                },
                              );
                              setKeyPaste("");
                              await refresh();
                              toast.success(
                                t("encryption.settings.importedOpenpgpKeyS", {
                                  value0: res.imported.length,
                                }),
                              );
                            } catch (err) {
                              toast.error(String(err));
                            } finally {
                              setImportingKey(false);
                            }
                          }}
                        >
                          <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                          {importingKey
                            ? t("common.importing")
                            : t("encryption.reader.importPublicKey")}
                        </Button>
                      </div>
                    )}
                  </div>
                </>
              )}
            </form>
          )}
        </DialogContent>
      </Dialog>
      {confirmationDialog}
    </section>
  );
}
