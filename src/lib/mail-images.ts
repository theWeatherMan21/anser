import {
  isMailLayoutStrip,
  isMailZeroSizeImage,
  isMailImageClipped,
} from "./mail-image-decorations";

export const MAIL_IMAGE_TIMEOUT_MS = 15_000;
export interface MailImageStatus {
  waiting: number;
  timedOut: number;
  failed: number;
}

// Loading feedback describes the visible mail, not hidden analytics requests.
// A zero layout box alone is inconclusive: an unsized content image may not
// have received its intrinsic dimensions yet.
function contentImage(
  image: HTMLImageElement,
  styles: Map<Element, CSSStyleDeclaration>,
) {
  const view = image.ownerDocument.defaultView ?? window;
  const style = (element: Element) => {
    let value = styles.get(element);
    if (!value) {
      value = view.getComputedStyle(element);
      styles.set(element, value);
    }
    return value;
  };
  const own = style(image);
  if (own.visibility === "hidden" || own.visibility === "collapse")
    return false;
  let positionedDescendant = false;
  for (
    let element: Element | null = image;
    element;
    element = element.parentElement
  ) {
    const value = style(element);
    if (
      value.display === "none" ||
      value.opacity === "0" ||
      value.contentVisibility === "hidden" ||
      (!positionedDescendant && isMailImageClipped(element, value)) ||
      (element.tagName === "DETAILS" &&
        !element.hasAttribute("open") &&
        !element.querySelector(":scope > summary")?.contains(image))
    )
      return false;
    // Positioned descendants can escape overflow clips whose containing block
    // is outside that ancestor. Keep uncertain cases in content feedback.
    positionedDescendant ||=
      value.position === "absolute" || value.position === "fixed";
  }
  const rect = image.getBoundingClientRect();
  const dimension = (name: "width" | "height") => {
    if (rect[name] > 0) return rect[name];
    const css = own[name];
    if (/^\d+(?:\.\d+)?px$/.test(css)) return Number.parseFloat(css);
    const attr = image.getAttribute(name);
    return attr !== null && /^\d+(?:\.\d+)?$/.test(attr)
      ? Number(attr)
      : undefined;
  };
  const width = dimension("width"),
    height = dimension("height");
  return !(
    (width !== undefined &&
      height !== undefined &&
      width <= 1 &&
      height <= 1) ||
    isMailLayoutStrip(image, width, height) ||
    isMailZeroSizeImage(image, width, height)
  );
}

export interface WatchMailImagesOptions {
  /** 失败时后台静默自动重载次数（仅对可重试的远程/代理图片生效，兜底期间不弹窗打扰用户）。 */
  autoRetries?: number;
}

function isProxyImageUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return (
      (url.protocol === "anser-image:" ||
        url.hostname === "anser-image.localhost") &&
      url.pathname === "/fetch"
    );
  } catch {
    return false;
  }
}

function stripProxyRetryParam(value: string | null): string | null {
  if (!value || !isProxyImageUrl(value)) return value;
  try {
    const url = new URL(value);
    url.searchParams.delete("_r");
    return url.href;
  } catch {
    return value;
  }
}

function bumpProxyRetryUrl(value: string, token: number): string {
  if (!isProxyImageUrl(value)) return value;
  try {
    const url = new URL(value);
    url.searchParams.set("_r", String(token));
    return url.href;
  } catch {
    return value;
  }
}

function bumpProxyRetrySrcset(value: string, token: number): string {
  return value.replace(
    /(^|[\s,])((?:anser-image:\/\/localhost|https:\/\/anser-image\.localhost)\/fetch\?[^\s]+)/gi,
    (_, prefix: string, raw: string) => {
      const clean = raw.replace(/,+$/, "");
      return prefix + bumpProxyRetryUrl(clean, token) + raw.slice(clean.length);
    },
  );
}

function isUnresolvableInlineCid(image: HTMLImageElement): boolean {
  const src = (image.getAttribute("src") || "").trim().toLowerCase();
  const srcset = (image.getAttribute("srcset") || "").trim().toLowerCase();
  if (!src && !srcset) return false;
  return src.startsWith("cid:") && !srcset;
}

function isRetryableNetworkImage(image: HTMLImageElement): boolean {
  const src = (image.getAttribute("src") || "").trim();
  const srcset = (image.getAttribute("srcset") || "").trim();
  if (src) {
    if (isProxyImageUrl(src)) return true;
    const lower = src.toLowerCase();
    return lower.startsWith("https://") || lower.startsWith("http://");
  }
  return /(?:https?:\/\/|anser-image:\/\/)/i.test(srcset);
}

// Each image gets one deadline. Layout observers must not extend it. The
// browser may still finish a late request; that removes the timeout notice.
export function watchMailImages(
  doc: Document,
  changed: (status: MailImageStatus) => void,
  domEvents = true,
  options: WatchMailImagesOptions = {},
) {
  const maxAutoRetries = Math.max(0, options.autoRetries ?? 0);
  const autoRetryDelays = [1200, 3000];
  let retryCounter = 0;
  const images = new Map<
    HTMLImageElement,
    {
      source: string;
      expired: boolean;
      autoAttempts: number;
      retrying: boolean;
      timer?: ReturnType<typeof setTimeout>;
      retryTimer?: ReturnType<typeof setTimeout>;
      reported?: "failed" | "timeout";
    }
  >();
  let disposed = false;
  let previous = "";
  let poll: ReturnType<typeof setInterval> | undefined;
  const source = (image: HTMLImageElement) =>
    JSON.stringify([
      stripProxyRetryParam(image.getAttribute("src")),
      image.getAttribute("srcset")?.replace(/&_r=\d+/g, "") ?? null,
    ]);
  // Only the failing resource is printed, exactly as authored so the line can be
  // scanned and pasted as-is. Native frames load images through an in-app proxy
  // whose query carries the authored address, so unwrap it: the proxy URL alone
  // does not say where the image actually came from.
  const authored = (value: string) => {
    try {
      const url = new URL(value);
      if (
        (url.protocol === "anser-image:" ||
          url.hostname === "anser-image.localhost") &&
        url.pathname === "/fetch"
      ) {
        const target = url.searchParams.get("url");
        if (target) return target;
      }
    } catch {
      /* A relative or malformed source is reported as authored. */
    }
    return value;
  };
  const report = (image: HTMLImageElement, reason: "failed" | "timeout") => {
    const raw = image.getAttribute("src") || image.getAttribute("srcset") || "";
    const target = authored(raw);
    const url = target.startsWith("data:")
      ? `data-url(length=${target.length})`
      : target;
    const srcset = image.getAttribute("srcset");
    const alt = image.getAttribute("alt");
    const details = [
      `reason=${reason}`,
      `url=${url}`,
      srcset && !target.startsWith("data:") ? `srcset=${authored(srcset)}` : "",
      alt ? `alt=${alt}` : "",
    ].filter(Boolean);
    console.warn(`[anser:mail-image] ${details.join(" ")}`);
  };
  function reloadImageElement(image: HTMLImageElement) {
    const src = image.getAttribute("src"),
      srcset = image.getAttribute("srcset");
    const nextToken = ++retryCounter;
    // Reuse the exact sanitized upstream URL; for the local in-app proxy, bump
    // only the proxy-local `_r` token (never forwarded upstream) so WKWebView
    // cannot coalesce an identical `src` into a silent no-op.
    image.removeAttribute("srcset");
    image.removeAttribute("src");
    if (src !== null) {
      image.setAttribute(
        "src",
        isProxyImageUrl(src) ? bumpProxyRetryUrl(src, nextToken) : src,
      );
    }
    if (srcset !== null) {
      image.setAttribute(
        "srcset",
        /anser-image/i.test(srcset)
          ? bumpProxyRetrySrcset(srcset, nextToken)
          : srcset,
      );
    }
  }
  function refresh() {
    if (disposed) return;
    const styles = new Map<Element, CSSStyleDeclaration>();
    for (const image of doc.images) {
      if (isUnresolvableInlineCid(image)) {
        image.toggleAttribute(
          "data-anser-image-unavailable",
          image.complete && image.naturalWidth === 0,
        );
      }
    }
    const current = new Set(
      [...doc.images].filter(
        (image) =>
          (image.getAttribute("src") || image.getAttribute("srcset")) &&
          !isUnresolvableInlineCid(image) &&
          contentImage(image, styles),
      ),
    );
    for (const [image, entry] of images) {
      if (!current.has(image) || entry.source !== source(image)) {
        clearTimeout(entry.timer);
        clearTimeout(entry.retryTimer);
        image.removeAttribute("data-anser-image-unavailable");
        images.delete(image);
      }
    }
    const status = { waiting: 0, timedOut: 0, failed: 0 };
    for (const image of current) {
      let entry = images.get(image);
      if (!entry) {
        entry = {
          source: source(image),
          expired: false,
          autoAttempts: 0,
          retrying: false,
        };
        images.set(image, entry);
      }
      const failedNow = image.complete && image.naturalWidth === 0;
      const canAutoRetry =
        maxAutoRetries > 0 &&
        entry.autoAttempts < maxAutoRetries &&
        isRetryableNetworkImage(image);
      if (failedNow && canAutoRetry) {
        clearTimeout(entry.timer);
        entry.timer = undefined;
        image.removeAttribute("data-anser-image-unavailable");
        if (!entry.retrying) {
          const delay =
            autoRetryDelays[
              Math.min(entry.autoAttempts, autoRetryDelays.length - 1)
            ];
          entry.autoAttempts += 1;
          entry.retrying = true;
          entry.expired = false;
          const targetEntry = entry;
          targetEntry.retryTimer = setTimeout(() => {
            targetEntry.retryTimer = undefined;
            targetEntry.retrying = false;
            if (disposed || images.get(image) !== targetEntry) return;
            reloadImageElement(image);
            refresh();
          }, delay);
        }
        status.waiting++;
        continue;
      }
      if (entry.retrying) {
        status.waiting++;
        continue;
      }
      const unavailable = image.complete
        ? image.naturalWidth === 0
        : entry.expired;
      image.toggleAttribute("data-anser-image-unavailable", unavailable);
      if (image.complete) {
        clearTimeout(entry.timer);
        entry.timer = undefined;
        if (image.naturalWidth === 0) {
          status.failed++;
          if (entry.reported !== "failed") {
            entry.reported = "failed";
            report(image, "failed");
          }
        } else {
          clearTimeout(entry.retryTimer);
          entry.retryTimer = undefined;
          entry.retrying = false;
        }
      } else if (entry.expired) {
        status.timedOut++;
        if (entry.reported !== "timeout") {
          entry.reported = "timeout";
          report(image, "timeout");
        }
      } else {
        status.waiting++;
        if (!entry.timer) {
          const waiting = entry;
          entry.timer = setTimeout(() => {
            waiting.expired = true;
            waiting.timer = undefined;
            refresh();
          }, MAIL_IMAGE_TIMEOUT_MS);
        }
      }
    }
    const signature = JSON.stringify(status);
    if (signature !== previous) {
      previous = signature;
      changed(status);
    }
    // WebKit's scripts-disabled frame can suppress DOM load/error listeners.
    // Poll only unresolved images so fixed-size late loads are still noticed.
    if (status.waiting + status.timedOut > 0) {
      poll ??= setInterval(refresh, 1000);
    } else {
      clearInterval(poll);
      poll = undefined;
    }
  }
  function retry() {
    if (disposed) return;
    // A layout/style change may have hidden a formerly visible failed image.
    refresh();
    for (const [image, entry] of images) {
      if (!entry.expired && !(image.complete && image.naturalWidth === 0))
        continue;
      clearTimeout(entry.timer);
      clearTimeout(entry.retryTimer);
      images.delete(image);
      reloadImageElement(image);
    }
    refresh();
  }
  if (domEvents) {
    doc.addEventListener("load", refresh, true);
    doc.addEventListener("error", refresh, true);
  }
  refresh();
  return {
    refresh,
    retry,
    dispose() {
      disposed = true;
      clearInterval(poll);
      for (const [image, entry] of images) {
        clearTimeout(entry.timer);
        clearTimeout(entry.retryTimer);
        image.removeAttribute("data-anser-image-unavailable");
      }
      images.clear();
      if (domEvents) {
        doc.removeEventListener("load", refresh, true);
        doc.removeEventListener("error", refresh, true);
      }
    },
  };
}
