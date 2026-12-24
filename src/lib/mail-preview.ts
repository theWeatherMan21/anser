/**
 * Shared frontend preview helpers: keep list-row hot-patching, refresh merging,
 * and background prefetch selection consistent with Rust `Store::preview_is_dirty`
 * and `Store::should_upgrade_preview`.
 */

const MIME_DIRTY_SUBSTRINGS = [
  "content-transfer-",
  "content-type:",
  "multipart",
  "mime encoded message",
  "boundary=",
  "nextpart",
];

export function previewFromBody(body: string): string {
  return body.replace(/\s+/g, " ").trim().slice(0, 140);
}

export function isDirtyPreview(text: string | undefined | null): boolean {
  const trimmed = (text ?? "").trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (trimmed.startsWith("--")) {
    const rest = trimmed.slice(2);
    const firstToken = rest.split(/\s+/)[0] ?? "";
    if (
      !rest.startsWith(">") &&
      !/^\s/.test(rest) &&
      firstToken.length >= 8 &&
      !/^[-=_]+$/.test(firstToken)
    ) {
      return true;
    }
  }
  if (MIME_DIRTY_SUBSTRINGS.some((needle) => lower.includes(needle))) {
    return true;
  }
  const qpMatches = trimmed.match(/=[0-9A-F]{2}/g);
  if (
    (qpMatches && qpMatches.length >= 2) ||
    /=(?:20|3D|0A|0D|[89A-F][0-9A-F])/.test(trimmed)
  ) {
    return true;
  }
  const tokens = trimmed.split(/\s+/);
  if (tokens.length === 1) {
    const tok = tokens[0];
    if (tok.length >= 12 && /^[A-Za-z0-9+/=]+$/.test(tok)) {
      const hasUpper = /[A-Z]/.test(tok);
      const hasLower = /[a-z]/.test(tok);
      const hasB64Punct = /[+/=]/.test(tok);
      if ((hasUpper && hasLower) || hasB64Punct) {
        let transitions = 0;
        for (let i = 1; i < tok.length; i++) {
          const prevUpper = tok[i - 1] >= "A" && tok[i - 1] <= "Z";
          const currUpper = tok[i] >= "A" && tok[i] <= "Z";
          if (prevUpper !== currUpper) transitions++;
        }
        if (tok.length >= 28 && (hasB64Punct || transitions >= 4)) return true;
        if (transitions >= 3 || hasB64Punct) {
          try {
            let candidate = tok.replace(/=+$/, "");
            if (candidate.length % 4 === 1) candidate = candidate.slice(0, -1);
            while (candidate.length % 4 !== 0) candidate += "=";
            const decoded = atob(candidate);
            if (/[\s\r\n\t]/.test(decoded)) return true;
          } catch {
            // Not valid base64.
          }
        }
      }
    }
    return false;
  }
  const nonWs = trimmed.replace(/\s+/g, "");
  const spaced = trimmed.length - nonWs.length;
  if (nonWs.length > 24 && (spaced * 100) / Math.max(1, trimmed.length) < 5) {
    const allLongChunks = tokens
      .slice(0, Math.max(0, tokens.length - 1))
      .every((t) => t.length >= 16);
    const b64Chars = (nonWs.match(/[A-Za-z0-9+/=]/g) ?? []).length;
    if (allLongChunks && (b64Chars * 100) / nonWs.length >= 98) return true;
  }
  return false;
}

/**
 * Pick the cleaner, fuller preview between a stored snippet and a parsed body.
 * Prevents truncated 11-char snippets ("Dear Jared,") or raw Base64 ("RGVhciBDbGllbnQNCg0")
 * from overriding the full parsed body when a message is opened.
 */
export function chooseBestPreview(
  stored: string | undefined | null,
  body?: string | undefined | null,
): string {
  const cleanStored = (stored ?? "").trim();
  const storedUsable =
    cleanStored && !isDirtyPreview(cleanStored) ? cleanStored : "";
  const bodyPreview = body ? previewFromBody(body) : "";
  const bodyUsable =
    bodyPreview && !isDirtyPreview(bodyPreview) ? bodyPreview : "";
  if (!storedUsable) return bodyUsable;
  if (!bodyUsable) return storedUsable;
  return bodyUsable.length > storedUsable.length ? bodyUsable : storedUsable;
}

/** True when a candidate preview should replace the currently displayed preview. */
export function shouldReplacePreview(
  current: string | undefined | null,
  candidate: string | undefined | null,
): boolean {
  const next = (candidate ?? "").trim();
  if (!next || isDirtyPreview(next)) return false;
  const cur = (current ?? "").trim();
  if (!cur || isDirtyPreview(cur)) return true;
  return next.length > cur.length;
}

/** True when a list row preview is blank, dirty, or looks severely truncated. */
export function needsPreviewBackfill(text: string | undefined | null): boolean {
  const trimmed = (text ?? "").trim();
  if (!trimmed) return true;
  if (isDirtyPreview(trimmed)) return true;
  return trimmed.length < 24;
}
