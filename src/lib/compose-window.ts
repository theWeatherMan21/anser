import type { Compose } from "./types";

const WINDOW_SIZE_KEY = "anser-compose-window-size";
const MIN_WIDTH = 480;
const MIN_HEIGHT = 400;
const MIN_TOP = 40;
const DEFAULT_WIDTH = 760;
const DEFAULT_HEIGHT = 660;

export interface ComposeWindowRect {
  width: number;
  height: number;
  x: number;
  y: number;
}

export type ResizeEdge = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

export function resizeCursor(mode: ResizeEdge | "move"): string {
  switch (mode) {
    case "n":
    case "s":
      return "ns-resize";
    case "e":
    case "w":
      return "ew-resize";
    case "nw":
    case "se":
      return "nwse-resize";
    case "ne":
    case "sw":
      return "nesw-resize";
    case "move":
      return "grabbing";
  }
}

export function clampComposeRect(
  rect: ComposeWindowRect,
  viewportWidth = typeof window !== "undefined" ? window.innerWidth : 1280,
  viewportHeight = typeof window !== "undefined" ? window.innerHeight : 860,
): ComposeWindowRect {
  const maxWidth = Math.max(MIN_WIDTH, viewportWidth - 24);
  const maxHeight = Math.max(MIN_HEIGHT, viewportHeight - MIN_TOP - 12);
  const width = Math.min(maxWidth, Math.max(MIN_WIDTH, Math.round(rect.width)));
  const height = Math.min(
    maxHeight,
    Math.max(MIN_HEIGHT, Math.round(rect.height)),
  );
  const maxX = Math.max(12, viewportWidth - width - 12);
  const maxY = Math.max(MIN_TOP, viewportHeight - height - 12);
  const x = Math.min(maxX, Math.max(12, Math.round(rect.x)));
  const y = Math.min(maxY, Math.max(MIN_TOP, Math.round(rect.y)));
  return { width, height, x, y };
}

export function initialComposeRect(): ComposeWindowRect {
  const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
  const vh = typeof window !== "undefined" ? window.innerHeight : 860;
  let width = DEFAULT_WIDTH;
  let height = DEFAULT_HEIGHT;
  let x: number | undefined;
  let y: number | undefined;
  try {
    const raw =
      typeof localStorage !== "undefined"
        ? localStorage.getItem(WINDOW_SIZE_KEY)
        : null;
    if (raw) {
      const parsed = JSON.parse(raw) as {
        width?: number;
        height?: number;
        x?: number;
        y?: number;
      };
      if (typeof parsed.width === "number" && Number.isFinite(parsed.width)) {
        width = parsed.width;
      }
      if (typeof parsed.height === "number" && Number.isFinite(parsed.height)) {
        height = parsed.height;
      }
      if (typeof parsed.x === "number" && Number.isFinite(parsed.x)) {
        x = parsed.x;
      }
      if (typeof parsed.y === "number" && Number.isFinite(parsed.y)) {
        y = parsed.y;
      }
    }
  } catch {
    // ignore invalid storage
  }
  const clamped = clampComposeRect(
    {
      width,
      height,
      x: x ?? Math.round((vw - width) / 2),
      y: y ?? Math.round(Math.max(MIN_TOP, (vh - height) / 2)),
    },
    vw,
    vh,
  );
  return clamped;
}

export function persistComposeRect(rect: ComposeWindowRect) {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(
        WINDOW_SIZE_KEY,
        JSON.stringify({
          width: Math.round(rect.width),
          height: Math.round(rect.height),
          x: Math.round(rect.x),
          y: Math.round(rect.y),
        }),
      );
    }
  } catch {
    // ignore storage failures
  }
}

export function persistComposeSize(width: number, height: number) {
  try {
    if (typeof localStorage !== "undefined") {
      let existing: { x?: number; y?: number } = {};
      const raw = localStorage.getItem(WINDOW_SIZE_KEY);
      if (raw) {
        try {
          existing = JSON.parse(raw) as { x?: number; y?: number };
        } catch {
          existing = {};
        }
      }
      localStorage.setItem(
        WINDOW_SIZE_KEY,
        JSON.stringify({
          ...existing,
          width: Math.round(width),
          height: Math.round(height),
        }),
      );
    }
  } catch {
    // ignore storage failures
  }
}

export function resizeComposeRect(
  start: ComposeWindowRect,
  edge: ResizeEdge,
  dx: number,
  dy: number,
  viewportWidth = typeof window !== "undefined" ? window.innerWidth : 1280,
  viewportHeight = typeof window !== "undefined" ? window.innerHeight : 860,
): ComposeWindowRect {
  const maxWidth = Math.max(MIN_WIDTH, viewportWidth - 24);
  const maxHeight = Math.max(MIN_HEIGHT, viewportHeight - MIN_TOP - 12);
  let { x, y, width, height } = start;

  if (edge.includes("e")) {
    const rightCap = Math.min(
      maxWidth,
      Math.max(MIN_WIDTH, viewportWidth - 12 - start.x),
    );
    width = Math.min(rightCap, Math.max(MIN_WIDTH, start.width + dx));
  }
  if (edge.includes("s")) {
    const bottomCap = Math.min(
      maxHeight,
      Math.max(MIN_HEIGHT, viewportHeight - 12 - start.y),
    );
    height = Math.min(bottomCap, Math.max(MIN_HEIGHT, start.height + dy));
  }
  if (edge.includes("w")) {
    const right = start.x + start.width;
    const nextWidth = Math.min(
      Math.min(maxWidth, right - 12),
      Math.max(MIN_WIDTH, start.width - dx),
    );
    width = nextWidth;
    x = right - nextWidth;
  }
  if (edge.includes("n")) {
    const bottom = start.y + start.height;
    const nextHeight = Math.min(
      Math.min(maxHeight, bottom - MIN_TOP),
      Math.max(MIN_HEIGHT, start.height - dy),
    );
    height = nextHeight;
    y = bottom - nextHeight;
  }
  return clampComposeRect({ x, y, width, height }, viewportWidth, viewportHeight);
}

/**
 * Comparable fingerprint of user-authored compose fields so we can tell
 * whether closing via Alt+W / close button should prompt to save draft.
 * Intentionally ignores async signature hydration until toggled by the user.
 */
export function composeDirtyFingerprint(draft: Compose): string {
  return JSON.stringify({
    accountId: draft.accountId,
    to: draft.to.trim(),
    cc: draft.cc.trim(),
    bcc: draft.bcc.trim(),
    subject: draft.subject,
    body: draft.body,
    html: draft.html || "",
    source: draft.source || "",
    format: draft.format || "plain",
    attachments: draft.attachments,
    forwardFiles: (draft.forwardFiles || []).map((f) => [f.id, f.included]),
    quoteIncluded: draft.quote ? !!draft.quote.included : null,
    signatureIncluded: draft.signature ? !!draft.signature.included : null,
    pgpSign: !!draft.pgpSign,
    pgpEncrypt: !!draft.pgpEncrypt,
    pgpAttachPublicKey: !!draft.pgpAttachPublicKey,
  });
}
