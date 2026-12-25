import { t } from "@/lib/i18n";
import { useCommandAria } from "@/hooks/use-command-aria";
import { useEffect, useRef, useState } from "react";
import { ChevronDown, Copy, Pencil, Trash2, UserPlus } from "lucide-react";
import { toast } from "sonner";
import { call } from "@/lib/api";
import { Command, CommandItem, CommandList } from "./ui/command";
import { Popover, PopoverAnchor, PopoverContent } from "./ui/popover";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { Button } from "./ui/button";
import { Input } from "./ui/input";
import {
  addressTokens,
  displayAddress,
  formatAddress,
  hasAddressName,
  parseAddresses,
} from "@/lib/addresses";
import type { Address } from "@/lib/types";

export type RecipientFieldName = "to" | "cc" | "bcc";

const DRAG_MIME = "application/x-anser-recipient";

function splitRecipientValue(raw: string): {
  chips: Address[];
  draft: string;
} {
  const tokens = addressTokens(raw);
  const chips: Address[] = [];
  const remaining: string[] = [];
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    if (!token) continue;
    const parsed = parseAddresses(token);
    if (parsed.length === 1) {
      chips.push(parsed[0]);
    } else {
      remaining.push(token);
    }
  }
  return { chips, draft: remaining.join(", ") };
}

function serializeRecipients(chips: Address[], draft: string): string {
  const parts = chips.map(formatAddress);
  const trimmed = draft.trim();
  if (trimmed) parts.push(trimmed);
  return parts.join(", ");
}

function enrichFromSuggestions(
  address: Address,
  suggestions: Address[],
): Address {
  if (hasAddressName(address)) return address;
  const hit = suggestions.find(
    (s) =>
      s.email.toLowerCase() === address.email.toLowerCase() &&
      hasAddressName(s),
  );
  return hit ? { name: hit.name, email: address.email } : address;
}

export function RecipientInput({
  id,
  value,
  onChange,
  suggestions,
  autoFocus = false,
  ariaInvalid,
  ariaDescribedBy,
  fieldName,
  onMoveAddress,
}: {
  id: string;
  value: string;
  onChange: (s: string) => void;
  suggestions: Address[];
  autoFocus?: boolean;
  ariaInvalid?: boolean;
  ariaDescribedBy?: string;
  fieldName?: RecipientFieldName;
  onMoveAddress?: (address: Address, target: RecipientFieldName) => void;
}) {
  const initial = splitRecipientValue(value);
  const [chips, setChips] = useState<Address[]>(initial.chips);
  const [draft, setDraft] = useState<string>(initial.draft);
  const [selectedIndex, setSelectedIndex] = useState<number | null>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [dragOver, setDragOver] = useState(false);
  const [menuIndex, setMenuIndex] = useState<number | null>(null);

  const inputRef = useRef<HTMLInputElement>(null);
  const lastEmittedRef = useRef<string>(value);
  const chipsRef = useRef(chips);
  chipsRef.current = chips;
  const draftRef = useRef(draft);
  draftRef.current = draft;

  useEffect(() => {
    if (value === lastEmittedRef.current) return;
    lastEmittedRef.current = value;
    const parsed = splitRecipientValue(value);
    setChips(parsed.chips);
    setDraft(parsed.draft);
    setSelectedIndex(null);
  }, [value]);

  function emit(nextChips: Address[], nextDraft: string) {
    setChips(nextChips);
    setDraft(nextDraft);
    const serialized = serializeRecipients(nextChips, nextDraft);
    lastEmittedRef.current = serialized;
    onChange(serialized);
  }

  function addUnique(base: Address[], incoming: Address[]): Address[] {
    const seen = new Set(base.map((a) => a.email.toLowerCase()));
    const merged = [...base];
    for (const raw of incoming) {
      const addr = enrichFromSuggestions(raw, suggestions);
      const key = addr.email.toLowerCase();
      if (!seen.has(key)) {
        seen.add(key);
        merged.push(addr);
      }
    }
    return merged;
  }

  function commitText(text: string): boolean {
    const normalized = text.replace(/[\r\n]+/g, ", ");
    const tokens = addressTokens(normalized).filter(Boolean);
    if (!tokens.length) return false;
    const valid: Address[] = [];
    const leftover: string[] = [];
    for (const token of tokens) {
      const parsed = parseAddresses(token);
      if (parsed.length === 1) valid.push(parsed[0]);
      else leftover.push(token);
    }
    if (!valid.length) return false;
    const nextChips = addUnique(chipsRef.current, valid);
    emit(nextChips, leftover.join(", "));
    setSelectedIndex(null);
    setOpen(false);
    setActive(0);
    return true;
  }

  function removeChip(index: number) {
    const next = chipsRef.current.filter((_, i) => i !== index);
    emit(next, draftRef.current);
    setSelectedIndex(null);
    setMenuIndex(null);
    inputRef.current?.focus();
  }

  function editChip(index: number) {
    const target = chipsRef.current[index];
    if (!target) return;
    const next = chipsRef.current.filter((_, i) => i !== index);
    const editable = displayAddress(target);
    const mergedDraft = draftRef.current.trim()
      ? `${draftRef.current.trim()}, ${editable}`
      : editable;
    emit(next, mergedDraft);
    setSelectedIndex(null);
    setMenuIndex(null);
    requestAnimationFrame(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    });
  }

  async function copyChip(addr: Address) {
    try {
      await navigator.clipboard.writeText(addr.email);
      toast.success(t("contacts.address.copiedEmailAddress"));
    } catch {
      toast.error(t("contacts.address.copyEmailAddressFailed"));
    }
  }

  async function saveChipToContacts(addr: Address) {
    try {
      await call("save_contact", {
        contact: {
          id: crypto.randomUUID(),
          name: hasAddressName(addr) ? addr.name : addr.email.split("@")[0] || "",
          email: addr.email,
        },
      });
      toast.success(t("contacts.action.contactSaved"));
    } catch (e) {
      toast.error(String(e));
    }
  }

  const term = draft.trim().toLowerCase();
  const used = new Set(chips.map((a) => a.email.toLowerCase()));
  const options = term
    ? suggestions
        .filter(
          (a) =>
            !used.has(a.email.toLowerCase()) &&
            `${a.name} ${a.email}`.toLowerCase().includes(term),
        )
        .slice(0, 6)
    : [];

  const aria = useCommandAria(
    open && options.length > 0,
    active,
    draft,
    options.length,
  );

  function choose(address: Address) {
    const nextChips = addUnique(chipsRef.current, [address]);
    emit(nextChips, "");
    setSelectedIndex(null);
    setOpen(false);
    setActive(0);
    inputRef.current?.focus();
  }

  const moveTargets: { target: RecipientFieldName; label: string }[] = (
    [
      { target: "to", label: t("compose.recipients.moveToTo") },
      { target: "cc", label: t("compose.recipients.moveToCc") },
      { target: "bcc", label: t("compose.recipients.moveToBcc") },
    ] as const
  ).filter((item) => item.target !== fieldName);

  const duplicateNames = new Set<string>();
  const seenNames = new Set<string>();
  for (const chip of chips) {
    if (!hasAddressName(chip)) continue;
    const key = chip.name.trim().toLowerCase();
    if (seenNames.has(key)) duplicateNames.add(key);
    else seenNames.add(key);
  }

  return (
    <Popover open={open && options.length > 0} onOpenChange={setOpen}>
      <PopoverAnchor asChild>
        <div
          className={`recipient-input${chips.length > 0 ? " has-chips" : ""}${draft.length > 0 ? " has-draft" : ""}${dragOver ? " is-drag-over" : ""}`}
          data-invalid={ariaInvalid ? "true" : undefined}
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) {
              e.preventDefault();
              setSelectedIndex(null);
              inputRef.current?.focus();
            }
          }}
          onDragOver={(e) => {
            if (e.dataTransfer.types.includes(DRAG_MIME)) {
              e.preventDefault();
              e.dataTransfer.dropEffect = "move";
              setDragOver(true);
            }
          }}
          onDragLeave={() => setDragOver(false)}
          onDrop={(e) => {
            setDragOver(false);
            const payload = e.dataTransfer.getData(DRAG_MIME);
            if (!payload) return;
            e.preventDefault();
            try {
              const parsed = JSON.parse(payload) as {
                address: Address;
                fromField?: RecipientFieldName;
              };
              if (!parsed?.address?.email) return;
              if (
                parsed.fromField &&
                fieldName &&
                parsed.fromField === fieldName
              )
                return;
              if (onMoveAddress && fieldName && parsed.fromField) {
                onMoveAddress(parsed.address, fieldName);
              } else {
                emit(addUnique(chipsRef.current, [parsed.address]), draftRef.current);
              }
            } catch {
              // ignore malformed drag payload
            }
          }}
        >
          {chips.map((addr, index) => {
            const label =
              hasAddressName(addr) &&
              !duplicateNames.has(addr.name.trim().toLowerCase())
                ? addr.name
                : addr.email;
            const selected = selectedIndex === index;
            return (
              <span
                key={`${addr.email.toLowerCase()}-${index}`}
                className={`recipient-token${selected ? " is-selected" : ""}`}
                title={displayAddress(addr)}
                draggable
                onDragStart={(e) => {
                  e.dataTransfer.setData(
                    DRAG_MIME,
                    JSON.stringify({ address: addr, fromField: fieldName }),
                  );
                  e.dataTransfer.effectAllowed = "move";
                }}
                onMouseDown={(e) => {
                  // Keep focus in field while allowing selection & double-click
                  if ((e.target as HTMLElement).closest("button")) return;
                  e.preventDefault();
                  setSelectedIndex(index);
                  inputRef.current?.focus();
                }}
                onDoubleClick={(e) => {
                  e.preventDefault();
                  editChip(index);
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  setSelectedIndex(index);
                  setMenuIndex(index);
                }}
              >
                <span className="recipient-token-label">{label}</span>
                <DropdownMenu
                  open={menuIndex === index}
                  onOpenChange={(isOpen) => setMenuIndex(isOpen ? index : null)}
                >
                  <DropdownMenuTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      className="recipient-token-trigger"
                      aria-label={t("compose.recipients.addressMenu", {
                        value0: label,
                      })}
                      onClick={(e) => {
                        e.stopPropagation();
                        setSelectedIndex(index);
                      }}
                    >
                      <ChevronDown className="size-3" aria-hidden="true" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" className="min-w-48">
                    <DropdownMenuLabel className="flex flex-col gap-0.5 font-normal">
                      {hasAddressName(addr) && (
                        <span className="text-xs font-semibold text-foreground">
                          {addr.name}
                        </span>
                      )}
                      <span className="break-all text-xs text-muted-foreground">
                        {addr.email}
                      </span>
                    </DropdownMenuLabel>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem onSelect={() => void copyChip(addr)}>
                      <Copy className="size-3.5" aria-hidden="true" />
                      {t("compose.recipients.copyAddress")}
                    </DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => editChip(index)}>
                      <Pencil className="size-3.5" aria-hidden="true" />
                      {t("compose.recipients.editAddress")}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                      onSelect={() => void saveChipToContacts(addr)}
                    >
                      <UserPlus className="size-3.5" aria-hidden="true" />
                      {t("compose.recipients.addToContacts")}
                    </DropdownMenuItem>
                    {onMoveAddress && fieldName && (
                      <>
                        <DropdownMenuSeparator />
                        {moveTargets.map((item) => (
                          <DropdownMenuItem
                            key={item.target}
                            onSelect={() => {
                              removeChip(index);
                              onMoveAddress(addr, item.target);
                            }}
                          >
                            {item.label}
                          </DropdownMenuItem>
                        ))}
                      </>
                    )}
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      variant="destructive"
                      onSelect={() => removeChip(index)}
                    >
                      <Trash2 className="size-3.5" aria-hidden="true" />
                      {t("compose.recipients.removeAddress")}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </span>
            );
          })}
          <Input
            ref={inputRef}
            id={id}
            autoFocus={autoFocus}
            value={draft}
            className="recipient-token-input"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            placeholder={
              chips.length === 0
                ? t("compose.recipients.separateMultipleAddressesCommas")
                : ""
            }
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={open && options.length > 0}
            aria-controls={aria.controls}
            aria-activedescendant={aria.activeDescendant}
            aria-invalid={ariaInvalid || undefined}
            aria-describedby={ariaDescribedBy}
            onFocus={() => setOpen(true)}
            onBlur={() => {
              setOpen(false);
              setSelectedIndex(null);
              if (draftRef.current.trim()) {
                commitText(draftRef.current);
              }
            }}
            onPaste={(e) => {
              const pasted = e.clipboardData?.getData("text");
              if (!pasted) return;
              const combined = draftRef.current
                ? `${draftRef.current}${pasted}`
                : pasted;
              if (
                /[,;，；\r\n]/.test(pasted) ||
                parseAddresses(combined).length > 0
              ) {
                if (commitText(combined)) {
                  e.preventDefault();
                }
              }
            }}
            onChange={(e) => {
              const next = e.target.value;
              setSelectedIndex(null);
              // Auto-tokenize immediately on comma/semicolon delimiter
              if (/[,;，；]\s*$/.test(next)) {
                const body = next.replace(/[,;，；\s]+$/, "");
                if (commitText(body)) return;
              }
              emit(chipsRef.current, next);
              setOpen(true);
              setActive(0);
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              // Copy selected chip with Cmd/Ctrl+C
              if (
                selectedIndex !== null &&
                (e.metaKey || e.ctrlKey) &&
                e.key.toLowerCase() === "c"
              ) {
                const target = chipsRef.current[selectedIndex];
                if (target) {
                  e.preventDefault();
                  void copyChip(target);
                }
                return;
              }
              if (open && options.length > 0) {
                if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  setOpen(false);
                  return;
                }
                if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  setActive(
                    (i) =>
                      (i + (e.key === "ArrowDown" ? 1 : -1) + options.length) %
                      options.length,
                  );
                  return;
                }
                if (e.key === "Enter" || e.key === "Tab") {
                  e.preventDefault();
                  choose(options[Math.min(active, options.length - 1)]);
                  return;
                }
              }
              if (
                (e.key === "Enter" ||
                  e.key === "," ||
                  e.key === ";" ||
                  (e.key === "Tab" && draftRef.current.trim().length > 0)) &&
                draftRef.current.trim()
              ) {
                if (commitText(draftRef.current)) {
                  e.preventDefault();
                  return;
                }
              }
              if (
                e.key === " " &&
                draftRef.current.trim() &&
                /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(draftRef.current.trim())
              ) {
                if (commitText(draftRef.current)) {
                  e.preventDefault();
                  return;
                }
              }
              if (
                (e.key === "Backspace" || e.key === "Delete") &&
                draftRef.current === "" &&
                chipsRef.current.length > 0
              ) {
                e.preventDefault();
                if (selectedIndex !== null) {
                  removeChip(selectedIndex);
                } else if (e.key === "Backspace") {
                  setSelectedIndex(chipsRef.current.length - 1);
                }
                return;
              }
              if (
                e.key === "ArrowLeft" &&
                draftRef.current === "" &&
                chipsRef.current.length > 0
              ) {
                e.preventDefault();
                setSelectedIndex((prev) =>
                  prev === null
                    ? chipsRef.current.length - 1
                    : Math.max(0, prev - 1),
                );
                return;
              }
              if (e.key === "ArrowRight" && selectedIndex !== null) {
                e.preventDefault();
                if (selectedIndex >= chipsRef.current.length - 1) {
                  setSelectedIndex(null);
                } else {
                  setSelectedIndex(selectedIndex + 1);
                }
                return;
              }
            }}
          />
        </div>
      </PopoverAnchor>
      <PopoverContent
        className="w-max min-w-72 max-w-[min(416px,var(--radix-popover-content-available-width))] p-1"
        align="start"
        onOpenAutoFocus={(e) => e.preventDefault()}
        onCloseAutoFocus={(e) => e.preventDefault()}
        onInteractOutside={(e) => {
          if ((e.target as HTMLElement).id === id) e.preventDefault();
        }}
      >
        <Command
          label={t("compose.recipients.recipientSuggestions")}
          shouldFilter={false}
          value={options[Math.min(active, options.length - 1)]?.email}
          onValueChange={(email) => {
            const index = options.findIndex((a) => a.email === email);
            if (index >= 0) setActive(index);
          }}
        >
          <CommandList ref={aria.listRef}>
            {options.map((a, i) => (
              <CommandItem
                key={a.email}
                value={a.email}
                ref={(element) => aria.itemRef(i, element)}
                className="flex-col items-start gap-0.5"
                onMouseDown={(e) => e.preventDefault()}
                onSelect={() => choose(a)}
              >
                <strong>{hasAddressName(a) ? a.name : a.email}</strong>
                {hasAddressName(a) && (
                  <small className="max-w-full break-all text-muted-foreground">
                    {a.email}
                  </small>
                )}
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
