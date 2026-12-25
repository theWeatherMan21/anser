import { addressTokens, formatAddress, parseAddresses } from "./addresses";
import type { Address, BulkRecipientGroup } from "./types";

const EMAIL_FALLBACK_RE = /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g;

export interface BulkParseResult {
  groups: BulkRecipientGroup[];
  totalAddresses: number;
  skippedCells: number;
  detectedLabelColumn: boolean;
}

function makeGroupId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `grp-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

/**
 * Extracts deduplicated email addresses from a single spreadsheet cell or text chunk.
 * Preserves display names (e.g. `Alice <alice@example.com>`) when present, and falls back
 * to regex extraction for whitespace- or slash-separated email strings.
 */
export function extractAddressesFromCell(cellText: string): Address[] {
  if (!cellText || !cellText.trim()) return [];
  const normalized = cellText
    .replace(/\bmailto:/gi, "")
    .replace(/[\r\n\t]+/g, ", ");

  const seen = new Set<string>();
  const out: Address[] = [];
  const push = (addr: Address) => {
    const email = addr.email.trim();
    if (!email) return;
    const key = email.toLowerCase();
    if (seen.has(key)) return;
    seen.add(key);
    out.push({ name: addr.name.trim(), email });
  };

  for (const rawToken of addressTokens(normalized)) {
    const token = rawToken.trim();
    if (!token) continue;
    const parsed = parseAddresses(token);
    if (parsed.length === 1) {
      push(parsed[0]);
      continue;
    }
    const matches = token.match(EMAIL_FALLBACK_RE);
    if (matches) {
      for (const match of matches) {
        push({ name: "", email: match });
      }
    }
  }
  return out;
}

/**
 * RFC-4180 compliant TSV grid parser that supports Excel's double-quoted multiline cells
 * (`"a@x.com\nb@x.com"`) and escaped quotes (`""`).
 */
export function parseTsvGrid(text: string): string[][] {
  if (!text) return [];
  const input = text.replace(/^\uFEFF/, "");
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let inQuotes = false;

  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    if (inQuotes) {
      if (ch === '"') {
        if (input[i + 1] === '"') {
          cell += '"';
          i++;
        } else {
          inQuotes = false;
        }
      } else {
        cell += ch;
      }
      continue;
    }
    if (ch === '"' && cell.length === 0) {
      inQuotes = true;
    } else if (ch === "\t") {
      row.push(cell);
      cell = "";
    } else if (ch === "\r") {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
      if (input[i + 1] === "\n") i++;
    } else if (ch === "\n") {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
    } else {
      cell += ch;
    }
  }

  if (cell.length > 0 || row.length > 0) {
    row.push(cell);
    rows.push(row);
  }
  return rows;
}

function cellElementToText(cell: Element): string {
  const clone = cell.cloneNode(true) as Element;
  for (const br of clone.querySelectorAll("br")) {
    br.replaceWith("\n");
  }
  for (const block of clone.querySelectorAll("p, div, li")) {
    if (block.nextSibling) {
      block.append("\n");
    }
  }
  return (clone.textContent ?? "")
    .replace(/\u00a0/g, " ")
    .replace(/\r\n/g, "\n")
    .trim();
}

/**
 * Extracts a 2D text grid from an HTML clipboard payload containing a `<table>`
 * (as produced by Excel, Numbers, Google Sheets, and WPS).
 */
export function parseHtmlTableGrid(html: string): string[][] | null {
  if (!html || !/<table\b/i.test(html)) return null;
  if (typeof DOMParser === "undefined") return null;
  const doc = new DOMParser().parseFromString(html, "text/html");
  const table = doc.querySelector("table");
  if (!table) return null;

  const rows: string[][] = [];
  for (const tr of table.querySelectorAll("tr")) {
    if (tr.closest("table") !== table) continue;
    const cells: string[] = [];
    for (const child of tr.children) {
      if (child.tagName === "TD" || child.tagName === "TH") {
        cells.push(cellElementToText(child));
      }
    }
    if (cells.length > 0) rows.push(cells);
  }
  return rows.length > 0 ? rows : null;
}

/**
 * Parses clipboard content (`text/html` table and/or `text/plain` TSV) into recipient groups.
 * - Default: every non-empty cell containing valid email addresses becomes one group.
 * - Auto-detection: if a 2-column grid consistently has `[Label (no emails) | Emails]`,
 *   populates each group's `name` from column 1 (skipping an optional text-only header row).
 */
export function parseBulkClipboard(input: {
  html?: string;
  text?: string;
}): BulkParseResult {
  const htmlGrid = input.html ? parseHtmlTableGrid(input.html) : null;
  const rawGrid = htmlGrid ?? parseTsvGrid(input.text ?? "");
  const nonEmptyRows = rawGrid.filter((row) =>
    row.some((cell) => cell.trim().length > 0),
  );

  if (nonEmptyRows.length === 0) {
    return {
      groups: [],
      totalAddresses: 0,
      skippedCells: 0,
      detectedLabelColumn: false,
    };
  }

  // Check for consistent 2-column [Label | Emails] structure
  const twoColRows = nonEmptyRows.map((row) => row.map((c) => c.trim()));
  const maybeHeaderless =
    twoColRows.length >= 1 &&
    twoColRows.every(
      (row) => row.length === 2 && row[0].length > 0 && row[1].length > 0,
    );
  let dataStart = 0;
  let isLabelPair = false;
  if (maybeHeaderless) {
    const firstRowHasAnyEmail =
      extractAddressesFromCell(twoColRows[0][0]).length > 0 ||
      extractAddressesFromCell(twoColRows[0][1]).length > 0;
    if (!firstRowHasAnyEmail && twoColRows.length >= 2) {
      dataStart = 1;
    }
    const candidateRows = twoColRows.slice(dataStart);
    isLabelPair =
      candidateRows.length >= 1 &&
      candidateRows.every(
        (row) =>
          extractAddressesFromCell(row[0]).length === 0 &&
          extractAddressesFromCell(row[1]).length > 0,
      );
  }

  const groups: BulkRecipientGroup[] = [];
  let totalAddresses = 0;
  let skippedCells = 0;

  if (isLabelPair) {
    for (const row of twoColRows.slice(dataStart)) {
      const addresses = extractAddressesFromCell(row[1]);
      if (addresses.length === 0) continue;
      groups.push({
        id: makeGroupId(),
        name: row[0],
        to: addresses.map(formatAddress).join(", "),
        cc: "",
      });
      totalAddresses += addresses.length;
    }
    return {
      groups,
      totalAddresses,
      skippedCells: 0,
      detectedLabelColumn: true,
    };
  }

  for (const row of nonEmptyRows) {
    for (const rawCell of row) {
      const trimmed = rawCell.trim();
      if (!trimmed) continue;
      const addresses = extractAddressesFromCell(trimmed);
      if (addresses.length > 0) {
        groups.push({
          id: makeGroupId(),
          name: "",
          to: addresses.map(formatAddress).join(", "),
          cc: "",
        });
        totalAddresses += addresses.length;
      } else {
        skippedCells++;
      }
    }
  }

  return {
    groups,
    totalAddresses,
    skippedCells,
    detectedLabelColumn: false,
  };
}

/**
 * Validates and merges a group's To, group Cc, and global Cc lists.
 * Deduplicates addresses case-insensitively and strips any Cc address already in To.
 */
export function mergeBulkGroupRecipients(
  group: BulkRecipientGroup,
  globalCc: string,
): {
  to: Address[];
  cc: Address[];
  toText: string;
  ccText: string;
  invalidTo: boolean;
  invalidCc: boolean;
} {
  const toTokens = addressTokens(group.to).filter(Boolean);
  const toParsed = parseAddresses(group.to);
  const invalidTo = toTokens.length !== toParsed.length;

  const groupCcTokens = addressTokens(group.cc).filter(Boolean);
  const groupCcParsed = parseAddresses(group.cc);
  const globalCcTokens = addressTokens(globalCc).filter(Boolean);
  const globalCcParsed = parseAddresses(globalCc);
  const invalidCc =
    groupCcTokens.length !== groupCcParsed.length ||
    globalCcTokens.length !== globalCcParsed.length;

  const toSeen = new Set<string>();
  const to: Address[] = [];
  for (const addr of toParsed) {
    const key = addr.email.toLowerCase();
    if (!toSeen.has(key)) {
      toSeen.add(key);
      to.push(addr);
    }
  }

  const ccSeen = new Set<string>(toSeen);
  const cc: Address[] = [];
  for (const addr of [...groupCcParsed, ...globalCcParsed]) {
    const key = addr.email.toLowerCase();
    if (!ccSeen.has(key)) {
      ccSeen.add(key);
      cc.push(addr);
    }
  }

  return {
    to,
    cc,
    toText: to.map(formatAddress).join(", "),
    ccText: cc.map(formatAddress).join(", "),
    invalidTo,
    invalidCc,
  };
}

/**
 * Replaces `{{组名}}` or `{{group}}` (case-insensitive) placeholders when present.
 * Leaves text without placeholders completely untouched.
 */
export function applyBulkGroupPlaceholders(
  text: string,
  groupName: string,
): string {
  if (!text) return text;
  if (!/\{\{\s*(?:组名|group)\s*\}\}/i.test(text)) return text;
  return text.replace(/\{\{\s*(?:组名|group)\s*\}\}/gi, groupName);
}

/**
 * Deterministic signature used to detect unsaved preset changes.
 */
export function bulkGroupsSignature(
  groups: BulkRecipientGroup[],
  accountId: string,
  globalCc: string,
): string {
  return JSON.stringify({
    accountId: accountId.trim(),
    globalCc: globalCc.trim(),
    groups: groups.map((g) => ({
      id: g.id,
      name: g.name.trim(),
      to: g.to.trim(),
      cc: g.cc.trim(),
    })),
  });
}

export function countBulkAddresses(groups: BulkRecipientGroup[]): number {
  let total = 0;
  for (const group of groups) {
    total += parseAddresses(group.to).length;
  }
  return total;
}
