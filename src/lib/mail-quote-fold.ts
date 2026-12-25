const QUOTE_CONTAINER_SELECTOR = [
  "blockquote[type='cite']",
  "blockquote.gmail_quote",
  ".gmail_quote",
  ".gmail_quote_container",
  ".yahoo_quoted",
  ".moz-cite-prefix",
  ".OutlookMessageHeader",
  ".gmail_attr",
  "#appendonsend",
  "#divRplyFwdMsg",
  "#x_divRplyFwdMsg",
  "#mail-editor-reference-message-container",
  "#_Foxmail_Quote",
  "#FoxmailQuote",
  "#foxmail_quote",
  "#divNeteaseSir",
  "#isForwardContent",
].join(",");

function normalizeLine(text: string): string {
  return text.replace(/[\u00a0\u200b\ufeff]/g, " ").trim();
}

function isReplySeparatorLine(line: string): boolean {
  const s = normalizeLine(line);
  if (!s || s.length > 200) return false;
  if (
    /^[-_=~—–*]{3,}\s*(?:original\s+message|forwarded\s+message|replied\s+message|reply\s+message|original|forwarded|begin\s+forwarded\s+message|原始邮件|转发邮件|回复邮件|邮件原文|转寄的邮件|原邮件|元のメッセージ|転送されたメッセージ)\s*[-_=~—–*]*$/i.test(
      s,
    )
  ) {
    return true;
  }
  return /^(?:begin\s+forwarded\s+message|转发的邮件|转发邮件)\s*[:：]$/i.test(s);
}

function isHorizontalDashLine(line: string): boolean {
  const s = normalizeLine(line);
  return /^[-_=—–]{10,}$/.test(s);
}

function isReplyAttributionLine(line: string): boolean {
  const s = normalizeLine(line).replace(/\s+/g, " ");
  if (!s || s.length > 320) return false;
  return (
    /^On\s+.{4,240}\bwrote\s*[:：]$/i.test(s) ||
    /^At\s+\d{4}[-/年].{2,220}\bwrote\s*[:：]$/i.test(s) ||
    /^In\s+a\s+message\s+dated\s+.{4,220}\bwrites\s*[:：]$/i.test(s) ||
    /^在\s*.{4,220}(?:写道|回复道|说)\s*[:：]$/.test(s) ||
    /^.{1,100}\s*于\s*\d{4}[-/年].{2,160}(?:写道|写到|发送)\s*[:：]?$/.test(s) ||
    /^\d{4}[年/-].{2,180}(?:のメッセージ|書きました)\s*[:：]?$/.test(s) ||
    /^Am\s+.{4,220}\bschrieb\s+.{1,120}[:：]$/i.test(s) ||
    /^Le\s+.{4,220}\ba\s+écrit\s*[:：]$/i.test(s) ||
    /^El\s+.{4,220}\bescribió\s*[:：]$/i.test(s) ||
    /^.{4,220}\btarihinde\s+.{1,120}\byazd[ıi]\s*[:：]$/i.test(s)
  );
}

const FROM_HEADER_RE =
  /^(?:from|发件人|發件人|寄件者|差出人|kimden|von|de)\s*[:：]\s*\S/i;

const SECONDARY_HEADER_RE =
  /^(?:sent|date|to|cc|subject|发送时间|發送時間|时间|日期|收件人|抄送|主题|主題|送信日時|日時|宛先|件名|gönderildi|tarih|kime|bilgi|konu|gesendet|datum|an|betreff|envoyé|à|objet)\s*[:：]/i;

function isFromHeaderLine(line: string): boolean {
  const s = normalizeLine(line);
  return s.length > 0 && s.length <= 320 && FROM_HEADER_RE.test(s);
}

function isSecondaryHeaderLine(line: string): boolean {
  const s = normalizeLine(line);
  return s.length > 0 && s.length <= 320 && SECONDARY_HEADER_RE.test(s);
}

function isMailHeaderBlockStart(text: string): boolean {
  const rawLines = text
    .slice(0, 1200)
    .split(/\r?\n/)
    .map(normalizeLine)
    .filter(Boolean)
    .slice(0, 8);
  if (rawLines.length === 0) return false;
  if (rawLines.length >= 2) {
    if (
      isFromHeaderLine(rawLines[0]) &&
      rawLines.slice(1, 5).some(isSecondaryHeaderLine)
    ) {
      return true;
    }
    if (
      isHorizontalDashLine(rawLines[0]) &&
      (isFromHeaderLine(rawLines[1]) || isReplySeparatorLine(rawLines[1]))
    ) {
      return true;
    }
  }
  const first = rawLines[0];
  if (first.length <= 600 && FROM_HEADER_RE.test(first)) {
    const hasSecondaryInline =
      /\b(?:Sent|Date|To|Subject)\s*:/i.test(first) ||
      /(?:发送时间|發送時間|日期|收件人|主题|主題)\s*[:：]/.test(first) ||
      /\b(?:Gönderildi|Tarih|Kime|Konu)\s*:/i.test(first);
    if (hasSecondaryInline) return true;
  }
  return false;
}

function hasTopBorderStyle(element: Element): boolean {
  const style = element.getAttribute("style") || "";
  if (!/border-top\s*:/i.test(style)) return false;
  return !/border-top\s*:\s*(?:none|0(?:\D|$))/i.test(style);
}

function nodeHasVisibleContent(node: Node): boolean {
  if (node.nodeType === 3) {
    return normalizeLine(node.textContent || "").length > 0;
  }
  if (node.nodeType !== 1) return false;
  const el = node as Element;
  if (/^(SCRIPT|STYLE|META|LINK|TITLE|NOSCRIPT|HEAD)$/.test(el.tagName)) {
    return false;
  }
  if (el.querySelector("img, svg, video, table")) return true;
  return normalizeLine(el.textContent || "").length > 0;
}

function hasMeaningfulContentBefore(root: Element, target: Element): boolean {
  let cur: Element | null = target;
  while (cur && cur !== root) {
    let prev = cur.previousSibling;
    while (prev) {
      if (nodeHasVisibleContent(prev)) return true;
      prev = prev.previousSibling;
    }
    cur = cur.parentElement;
  }
  return false;
}

function liftOutOfTableParts(root: Element, target: Element): Element | null {
  let el: Element = target;
  while (
    el.parentElement &&
    el.parentElement !== root &&
    /^(TD|TH|TR|TBODY|THEAD|TFOOT|COLGROUP)$/.test(el.tagName)
  ) {
    el = el.parentElement;
  }
  if (/^(TD|TH|TR|TBODY|THEAD|TFOOT|COLGROUP)$/.test(el.tagName)) {
    return null;
  }
  // If wrapping a table's sibling is impossible because parent is TR/TBODY/TABLE, lift to TABLE
  while (
    el.parentElement &&
    el.parentElement !== root &&
    /^(TR|TBODY|THEAD|TFOOT|TABLE)$/.test(el.parentElement.tagName)
  ) {
    el = el.parentElement;
  }
  return el === root ? null : el;
}

function elementTextWithBreaks(el: Element): string {
  let out = "";
  const walk = (node: Node) => {
    if (node.nodeType === 3) {
      out += node.textContent || "";
    } else if (node.nodeType === 1) {
      const tag = (node as Element).tagName;
      if (tag === "BR") {
        out += "\n";
        return;
      }
      if (/^(P|DIV|TR|LI|BLOCKQUOTE|H[1-6])$/.test(tag) && out.length > 0 && !out.endsWith("\n")) {
        out += "\n";
      }
      for (let child = node.firstChild; child; child = child.nextSibling) {
        walk(child);
      }
      if (/^(P|DIV|TR|LI|BLOCKQUOTE|H[1-6])$/.test(tag) && !out.endsWith("\n")) {
        out += "\n";
      }
    }
  };
  walk(el);
  return out;
}

function findHtmlQuoteStart(doc: Document): Element | null {
  const body = doc.body;
  if (!body) return null;

  const blockCandidates = [
    ...body.querySelectorAll(
      "div, p, blockquote, section, article, table, hr, pre",
    ),
  ];

  for (const el of blockCandidates) {
    if (el === body) continue;
    // Skip elements inside already-excluded tags
    if (el.closest("script, style, noscript, template")) continue;

    // 1. Known quote container markers (Gmail, Apple Mail, Outlook, Foxmail, NetEase)
    if (el.matches(QUOTE_CONTAINER_SELECTOR)) {
      const lifted = liftOutOfTableParts(body, el);
      if (lifted && hasMeaningfulContentBefore(body, lifted)) {
        // Include an immediately preceding <hr> or attribution/separator sibling if present
        const prev = lifted.previousElementSibling;
        if (prev && hasMeaningfulContentBefore(body, prev)) {
          const prevText = normalizeLine(prev.textContent || "");
          if (
            prev.tagName === "HR" ||
            isReplySeparatorLine(prevText) ||
            isReplyAttributionLine(prevText)
          ) {
            return prev;
          }
        }
        return lifted;
      }
      continue;
    }

    // 2. Outlook border-top separator containing From:/Sent: header block
    if (
      (el.tagName === "DIV" || el.tagName === "P") &&
      hasTopBorderStyle(el) &&
      isMailHeaderBlockStart(elementTextWithBreaks(el))
    ) {
      const lifted = liftOutOfTableParts(body, el);
      if (lifted && hasMeaningfulContentBefore(body, lifted)) {
        return lifted;
      }
      continue;
    }

    // 3. Leaf/shallow block matching reply separator / attribution / header block
    const text = elementTextWithBreaks(el);
    const trimmed = normalizeLine(text);
    if (!trimmed) continue;

    // Avoid matching a huge outer wrapper div (like .WordSection1) that wraps the whole email
    const hasBlockChildren = !!el.querySelector(
      "div, p, blockquote, table, section, article",
    );
    if (!hasBlockChildren) {
      if (
        isReplySeparatorLine(trimmed) ||
        isReplyAttributionLine(trimmed) ||
        isMailHeaderBlockStart(text)
      ) {
        const lifted = liftOutOfTableParts(body, el);
        if (lifted && hasMeaningfulContentBefore(body, lifted)) {
          const prev = lifted.previousElementSibling;
          if (
            prev &&
            prev.tagName === "HR" &&
            hasMeaningfulContentBefore(body, prev)
          ) {
            return prev;
          }
          return lifted;
        }
      }

      // Consecutive sibling header lines (<p>From: ...</p><p>Date: ...</p> or <p>Sent: ...</p>)
      if (isFromHeaderLine(trimmed)) {
        let sib = el.nextElementSibling;
        let checked = 0;
        let matchedSecondary = false;
        while (sib && checked < 4) {
          const sibText = normalizeLine(sib.textContent || "");
          if (sibText) {
            checked++;
            if (isSecondaryHeaderLine(sibText)) {
              matchedSecondary = true;
              break;
            }
          }
          sib = sib.nextElementSibling;
        }
        if (matchedSecondary) {
          const lifted = liftOutOfTableParts(body, el);
          if (lifted && hasMeaningfulContentBefore(body, lifted)) {
            const prev = lifted.previousElementSibling;
            if (
              prev &&
              (prev.tagName === "HR" ||
                isHorizontalDashLine(prev.textContent || "")) &&
              hasMeaningfulContentBefore(body, prev)
            ) {
              return prev;
            }
            return lifted;
          }
        }
      }
    }

    // 4. <hr> followed immediately by a mail header block or reply separator
    if (el.tagName === "HR") {
      let next = el.nextElementSibling;
      while (next && !normalizeLine(next.textContent || "")) {
        next = next.nextElementSibling;
      }
      if (next) {
        const nextText = next.textContent || "";
        const nextTrimmed = normalizeLine(nextText);
        if (
          isReplySeparatorLine(nextTrimmed) ||
          isReplyAttributionLine(nextTrimmed) ||
          isMailHeaderBlockStart(nextText) ||
          isFromHeaderLine(nextTrimmed)
        ) {
          const lifted = liftOutOfTableParts(body, el);
          if (lifted && hasMeaningfulContentBefore(body, lifted)) {
            return lifted;
          }
        }
      }
    }

    // 5. Generic <blockquote> (when not already matched by selector above) with meaningful content before it
    if (el.tagName === "BLOCKQUOTE" && trimmed.length >= 20) {
      const lifted = liftOutOfTableParts(body, el);
      if (lifted && hasMeaningfulContentBefore(body, lifted)) {
        const prev = lifted.previousElementSibling;
        if (prev && hasMeaningfulContentBefore(body, prev)) {
          const prevText = normalizeLine(prev.textContent || "");
          if (
            prev.tagName === "HR" ||
            isReplySeparatorLine(prevText) ||
            isReplyAttributionLine(prevText)
          ) {
            return prev;
          }
        }
        return lifted;
      }
    }
  }

  return null;
}

const FOLD_STYLE_ID = "anser-quote-fold-style";

const FOLD_STYLE_CSS = `
details[data-anser-folded-quote] {
  display: block !important;
  margin: 0;
  padding: 0;
  border: 0;
}
details[data-anser-folded-quote]:not([open]) > [data-anser-folded-quote-body="true"] {
  display: none !important;
}
details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"] {
  display: inline-flex !important;
  align-items: center;
  gap: 6px;
  margin: 12px 0 4px;
  padding: 3px 10px;
  border-radius: 999px;
  border: 1px solid rgba(128, 128, 128, 0.28);
  background: rgba(128, 128, 128, 0.1);
  color: #555;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", sans-serif;
  font-size: 12px;
  line-height: 1.4;
  cursor: pointer !important;
  user-select: none;
  list-style: none !important;
  transition: background-color 120ms ease, border-color 120ms ease;
}
details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"]::-webkit-details-marker,
details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"]::marker {
  display: none !important;
  content: "" !important;
}
details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"]:hover {
  background: rgba(128, 128, 128, 0.18);
  border-color: rgba(128, 128, 128, 0.42);
}
details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"] .anser-quote-dots {
  font-weight: 700;
  letter-spacing: 1px;
  line-height: 1;
}
details[data-anser-folded-quote]:not([open]) > summary[data-anser-quote-toggle="true"] .anser-quote-label-hide {
  display: none !important;
}
details[data-anser-folded-quote][open] > summary[data-anser-quote-toggle="true"] .anser-quote-label-show {
  display: none !important;
}
[data-mail-color-scheme="dark"] details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"] {
  border-color: rgba(255, 255, 255, 0.2);
  background: rgba(255, 255, 255, 0.08);
  color: #c8c8cc;
}
[data-mail-color-scheme="dark"] details[data-anser-folded-quote] > summary[data-anser-quote-toggle="true"]:hover {
  background: rgba(255, 255, 255, 0.15);
  border-color: rgba(255, 255, 255, 0.32);
}
`;

export function foldQuotedHistoryInDocument(
  doc: Document,
  options: {
    showLabel: string;
    hideLabel: string;
    onToggle?: (expanded: boolean) => void;
  },
): () => void {
  if (!doc.body || doc.querySelector('[data-anser-quote-toggle="true"]')) {
    return () => {};
  }
  const start = findHtmlQuoteStart(doc);
  if (!start || !start.parentElement) return () => {};

  let anchor: Element = start;
  while (
    anchor.parentElement &&
    anchor.parentElement !== doc.body &&
    !anchor.nextSibling
  ) {
    let hasVisiblePrev = false;
    let prev = anchor.previousSibling;
    while (prev) {
      if (nodeHasVisibleContent(prev)) {
        hasVisiblePrev = true;
        break;
      }
      prev = prev.previousSibling;
    }
    if (!hasVisiblePrev) {
      anchor = anchor.parentElement;
    } else {
      break;
    }
  }
  const parent = anchor.parentElement;
  if (!parent) return () => {};

  // Ensure there is actual folded content (not an empty marker or bare separator)
  const nodesToFold: Node[] = [];
  let cursor: Node | null = anchor;
  while (cursor) {
    nodesToFold.push(cursor);
    cursor = cursor.nextSibling;
  }
  const hasFoldedText = nodesToFold.some(nodeHasVisibleContent);
  if (!hasFoldedText) return () => {};
  if (nodesToFold.length === 1 && nodesToFold[0] === anchor) {
    if (anchor.tagName === "HR") return () => {};
    if (!anchor.querySelector("img, svg, video, table")) {
      const trimmed = normalizeLine(anchor.textContent || "");
      if (isReplySeparatorLine(trimmed) || isHorizontalDashLine(trimmed)) {
        return () => {};
      }
    }
  }

  if (!doc.getElementById(FOLD_STYLE_ID)) {
    const style = doc.createElement("style");
    style.id = FOLD_STYLE_ID;
    style.textContent = FOLD_STYLE_CSS;
    (doc.head || doc.documentElement).appendChild(style);
  }

  const details = doc.createElement("details");
  details.setAttribute("data-anser-folded-quote", "collapsed");

  const summary = doc.createElement("summary");
  summary.setAttribute("data-anser-quote-toggle", "true");
  summary.setAttribute("aria-expanded", "false");
  summary.setAttribute("aria-label", options.showLabel);
  summary.title = options.showLabel;

  const dots = doc.createElement("span");
  dots.className = "anser-quote-dots";
  dots.setAttribute("aria-hidden", "true");
  dots.textContent = "•••";

  const showSpan = doc.createElement("span");
  showSpan.className = "anser-quote-label-show";
  showSpan.textContent = options.showLabel;

  const hideSpan = doc.createElement("span");
  hideSpan.className = "anser-quote-label-hide";
  hideSpan.textContent = options.hideLabel;

  summary.append(dots, showSpan, hideSpan);

  const bodyWrapper = doc.createElement("div");
  bodyWrapper.setAttribute("data-anser-folded-quote-body", "true");
  for (const node of nodesToFold) {
    bodyWrapper.appendChild(node);
  }

  details.append(summary, bodyWrapper);
  parent.appendChild(details);

  const MutationObs = doc.defaultView?.MutationObserver ?? MutationObserver;
  const observer = new MutationObs(() => {
    const expanded = details.hasAttribute("open");
    details.setAttribute(
      "data-anser-folded-quote",
      expanded ? "expanded" : "collapsed",
    );
    const nextLabel = expanded ? options.hideLabel : options.showLabel;
    summary.setAttribute("aria-expanded", String(expanded));
    summary.setAttribute("aria-label", nextLabel);
    summary.title = nextLabel;
    options.onToggle?.(expanded);
  });
  observer.observe(details, { attributes: true, attributeFilter: ["open"] });

  return () => {
    observer.disconnect();
  };
}

/**
 * Splits plain-text email body into authored top part and quoted history tail.
 * Returns `quoted: ""` when no history quote exists or when there is no authored
 * content above the quote (e.g., pure forwards).
 */
export function splitPlainQuotedHistory(body: string): {
  authored: string;
  quoted: string;
} {
  if (!body.trim()) return { authored: body, quoted: "" };
  const lines = body.split(/\r?\n/);
  const nonEmptyAfter = (idx: number, count: number): string[] => {
    const out: string[] = [];
    for (let i = idx + 1; i < lines.length && out.length < count; i++) {
      const t = normalizeLine(lines[i]);
      if (t) out.push(t);
    }
    return out;
  };

  let cutLine = -1;
  let sawAuthored = false;
  for (let i = 0; i < lines.length; i++) {
    const trimmed = normalizeLine(lines[i]);
    if (!trimmed) continue;

    let isQuoteStart = false;
    if (isReplySeparatorLine(trimmed) || isReplyAttributionLine(trimmed)) {
      isQuoteStart = true;
    } else if (isHorizontalDashLine(trimmed)) {
      const next = nonEmptyAfter(i, 2);
      if (
        next.some(
          (n) =>
            isFromHeaderLine(n) ||
            isReplySeparatorLine(n) ||
            isReplyAttributionLine(n),
        )
      ) {
        isQuoteStart = true;
      }
    } else if (isFromHeaderLine(trimmed)) {
      const next = nonEmptyAfter(i, 3);
      if (next.some(isSecondaryHeaderLine)) {
        isQuoteStart = true;
      }
    } else if (/^>/.test(trimmed)) {
      isQuoteStart = true;
    }

    if (isQuoteStart) {
      if (sawAuthored) {
        cutLine = i;
      }
      break;
    }
    sawAuthored = true;
  }

  if (cutLine <= 0) return { authored: body, quoted: "" };
  const authored = lines.slice(0, cutLine).join("\n").trimEnd();
  const quoted = lines.slice(cutLine).join("\n").trimStart();
  const hasRealQuotedContent = quoted
    .split(/\r?\n/)
    .map(normalizeLine)
    .some(
      (line) =>
        line.length > 0 &&
        !isReplySeparatorLine(line) &&
        !isHorizontalDashLine(line),
    );
  if (!authored.trim() || !quoted.trim() || !hasRealQuotedContent) {
    return { authored: body, quoted: "" };
  }
  return { authored, quoted };
}
