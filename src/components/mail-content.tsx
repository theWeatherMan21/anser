import { t } from "@/lib/i18n";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { isTauri } from "@tauri-apps/api/core";
import { ImageOff, LoaderCircle } from "lucide-react";
import { call } from "../lib/api";
import { MailBodySkeleton } from "./mail-skeleton";
import { disableNativeContextMenu } from "../lib/context-menu";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { watchMailImages, type MailImageStatus } from "../lib/mail-images";
import {
  applyMailColorScheme,
  classifyMailImages,
  interceptMailLinks,
  isMailDocument,
  safeMailHtml,
  type MailColorScheme,
} from "../lib/mail-html";
import { mailDocumentHeight } from "../lib/mail-layout";
import { foldQuotedHistoryInDocument } from "../lib/mail-quote-fold";
import { applyThemeAppearance, useTheme } from "../lib/theme";

// 同一次渲染批次内按主题外观+配色缓存解析出的深色底色，微任务后自动失效：
// 避免 42 封长对话同时挂载时重复触发 42 次同步 getComputedStyle 重排与二次渲染，
// 同时确保后续切换主题/配色或动态样式变更时立即读到最新 --background。
const darkBackgroundCache = new Map<string, string>();
let clearCacheScheduled = false;
let lastAppliedThemeKey = "";

function scheduleDarkBackgroundCacheClear() {
  if (clearCacheScheduled) return;
  clearCacheScheduled = true;
  queueMicrotask(() => {
    clearCacheScheduled = false;
    darkBackgroundCache.clear();
  });
}

function resolveThemeBackground(
  appearance: "light" | "dark",
  palette: string,
  colorScheme: MailColorScheme,
): string {
  if (colorScheme === "light") return "#fff";
  const key = `${appearance}:${palette}`;
  const cached = darkBackgroundCache.get(key);
  if (cached) return cached;
  if (lastAppliedThemeKey !== key) {
    applyThemeAppearance(appearance, palette as never);
    lastAppliedThemeKey = key;
  }
  const value =
    typeof document !== "undefined"
      ? getComputedStyle(document.documentElement)
          .getPropertyValue("--background")
          .trim()
      : "";
  if (value) {
    darkBackgroundCache.set(key, value);
    scheduleDarkBackgroundCacheClear();
  }
  return value || "rgb(28, 28, 30)";
}

export function MailContent({
  html,
  onOpenLink,
  title = t("common.messageBody"),
  inspectable = false,
  originalColors = false,
  collapseQuotedHistory = true,
  onDocumentReady,
  statusOverlay,
}: {
  html: string;
  title?: string;
  inspectable?: boolean;
  originalColors?: boolean;
  collapseQuotedHistory?: boolean;
  onDocumentReady?: (doc: Document | null) => void;
  onOpenLink: (href: string) => void;
  statusOverlay?: ReactNode;
}) {
  const { appearance, palette } = useTheme();
  const colorScheme: MailColorScheme =
    appearance === "dark" && !originalColors ? "dark" : "light";
  const background = useMemo(
    () => resolveThemeBackground(appearance, palette, colorScheme),
    [appearance, colorScheme, palette],
  );
  useLayoutEffect(() => {
    const key = `${appearance}:${palette}`;
    if (lastAppliedThemeKey !== key) {
      applyThemeAppearance(appearance, palette);
      lastAppliedThemeKey = key;
      darkBackgroundCache.delete(key);
    }
  }, [appearance, palette]);
  const colorSchemeRef = useRef(colorScheme);
  colorSchemeRef.current = colorScheme;
  const backgroundRef = useRef(background);
  backgroundRef.current = background;
  const notifyDocument = useRef(onDocumentReady);
  notifyDocument.current = onDocumentReady;
  const frame = useRef<HTMLIFrameElement>(null);
  const cleanup = useRef<() => void>(() => {});
  const initialized = useRef<Document | null>(null);
  const [ready, setReady] = useState(false);
  const [images, setImages] = useState<MailImageStatus>({
    waiting: 0,
    timedOut: 0,
    failed: 0,
  });
  const retryImages = useRef(() => {});
  // Build srcDoc only when the message HTML itself changes so switching between
  // light/dark modes or palettes transitions colors in-place without reloading
  // the iframe or re-downloading images.
  const content = useMemo(() => {
    const id = crypto.randomUUID();
    return {
      id,
      srcDoc: safeMailHtml(
        html,
        id,
        isTauri(),
        isTauri(),
        colorSchemeRef.current,
        backgroundRef.current,
      ),
    };
  }, [html]);
  const srcDoc = content.srcDoc;
  const open = useRef(onOpenLink);
  open.current = onOpenLink;
  useEffect(() => {
    const doc = initialized.current;
    if (!doc) return;
    const authorDark = doc.defaultView?.matchMedia?.(
      "(prefers-color-scheme: dark)",
    );
    let pending = 0;
    let frames = 0;
    const apply = () => {
      if (initialized.current !== doc) return;
      // WebKit updates an embedded document's media queries on a later frame.
      if (
        colorScheme === "dark" &&
        authorDark?.matches === false &&
        frames < 2
      ) {
        frames++;
        pending = requestAnimationFrame(apply);
        return;
      }
      applyMailColorScheme(doc, colorScheme, background, true);
    };
    apply();
    return () => cancelAnimationFrame(pending);
  }, [background, colorScheme]);
  useEffect(() => {
    setReady(false);
    setImages({ waiting: 0, timedOut: 0, failed: 0 });
    retryImages.current = () => {};
    initialized.current = null;
    cleanup.current();
    // DOM can be readable before onLoad, which waits for every remote image.
    let pending = 0;
    const waitForDocument = () => {
      const doc = frame.current?.contentDocument;
      if (
        doc &&
        isMailDocument(doc, content.id) &&
        doc.readyState !== "loading"
      )
        loaded();
      else pending = requestAnimationFrame(waitForDocument);
    };
    pending = requestAnimationFrame(waitForDocument);
    return () => {
      cancelAnimationFrame(pending);
      cleanup.current();
    };
  }, [srcDoc, inspectable]);
  // Release detached WKWebView iframe DOM, stylesheets, and decoded bitmaps
  // immediately on unmount so multi-hour sessions do not retain stale pages.
  useEffect(() => {
    const el = frame.current;
    return () => {
      if (el) el.srcdoc = "";
    };
  }, []);
  function loaded() {
    const iframe = frame.current;
    const doc = iframe?.contentDocument;
    if (
      !iframe ||
      !doc?.body ||
      !isMailDocument(doc, content.id) ||
      initialized.current === doc
    )
      return;
    cleanup.current();
    initialized.current = doc;
    // Email templates often declare html/body height:100%. Force content
    // height so resizing the frame cannot grow its own measurement forever.
    for (const element of [doc.documentElement, doc.body]) {
      element.style.setProperty("height", "auto", "important");
      element.style.setProperty("min-height", "0", "important");
      element.style.setProperty("max-height", "none", "important");
      element.style.setProperty("overflow", "visible", "important");
    }
    // The frame grows to the measured content height, so it never needs its own
    // vertical scrollbar. Letting one appear while the frame is still short
    // narrows the body by the scrollbar width and re-wraps the text; when the
    // frame then grows the bar disappears and the text wraps back, which keeps
    // the lower half oscillating on widths near a wrap boundary. Horizontal
    // overflow still scrolls and is compensated in the measured height.
    doc.documentElement.style.setProperty("overflow-x", "auto", "important");
    doc.documentElement.style.setProperty("overflow-y", "hidden", "important");
    // Keep the usual block layout, while containing collapsed margins and
    // floats in the measured body. Preserve templates with custom flex/grid.
    if (doc.defaultView?.getComputedStyle(doc.body).display === "block")
      doc.body.style.setProperty("display", "flow-root", "important");
    applyMailColorScheme(doc, colorSchemeRef.current, backgroundRef.current);
    const resize = () => {
      const height = `${mailDocumentHeight(doc)}px`;
      if (iframe.style.height !== height) iframe.style.height = height;
    };
    let pendingResize = 0;
    const scheduleResize = () => {
      if (pendingResize) return;
      pendingResize = requestAnimationFrame(() => {
        pendingResize = 0;
        resize();
      });
    };
    const nativeFrame = isTauri();
    const lookupNativeLogos = nativeFrame
      ? (urls: string[]) =>
          call<Record<string, string>>("classify_mail_images", { urls })
      : undefined;
    let pendingClassify = 0;
    const scheduleClassifyLogos = () => {
      if (pendingClassify || !doc.images.length) return;
      pendingClassify = window.setTimeout(() => {
        pendingClassify = 0;
        if (initialized.current === doc) {
          void classifyMailImages(doc, lookupNativeLogos);
        }
      }, 0);
    };
    const imageTracker = watchMailImages(
      doc,
      (status) => {
        setImages(status);
        scheduleClassifyLogos();
        scheduleResize();
      },
      !nativeFrame,
      { autoRetries: nativeFrame ? 2 : 0 },
    );
    retryImages.current = imageTracker.retry;
    let pendingRefresh = 0;
    const refresh = () => {
      if (pendingRefresh) return;
      pendingRefresh = requestAnimationFrame(() => {
        pendingRefresh = 0;
        if (initialized.current !== doc) return;
        imageTracker.refresh();
        scheduleClassifyLogos();
        resize();
      });
    };
    // Height changes are the result of this observer's work, not a reason to
    // measure the frame again. Width changes still need text/table reflow.
    let frameWidth = iframe.getBoundingClientRect().width;
    const observer = new ResizeObserver((entries) => {
      if (
        entries.some((entry) => {
          if (entry.target !== iframe) return true;
          const changed = entry.contentRect.width !== frameWidth;
          frameWidth = entry.contentRect.width;
          return changed;
        })
      )
        refresh();
    });
    observer.observe(doc.body);
    observer.observe(iframe);
    const ignoredInternalAttrs = new Set([
      "data-anser-logo",
      "data-anser-image-unavailable",
      "data-anser-light-image-surface",
      "data-mail-color-scheme",
      "data-anser-folded-quote",
    ]);
    const mutations = new MutationObserver((records) => {
      const meaningful = records.some(
        (record) =>
          record.type !== "attributes" ||
          !record.attributeName ||
          !ignoredInternalAttrs.has(record.attributeName),
      );
      if (meaningful) refresh();
    });
    mutations.observe(doc.body, {
      subtree: true,
      childList: true,
      attributes: true,
      characterData: true,
    });
    // Keep the WebView's native "Inspect Element" menu inside read-only mail.
    // The frame remains scripts-disabled; editor/signature menus are unchanged.
    const restoreContextMenu = inspectable
      ? () => {}
      : disableNativeContextMenu(doc);
    const restoreLinks = nativeFrame
      ? () => {}
      : interceptMailLinks(doc, (href) => open.current(href));
    const restoreQuoteFold = collapseQuotedHistory
      ? foldQuotedHistoryInDocument(doc, {
          showLabel: t("reader.quote.showHistory"),
          hideLabel: t("reader.quote.hideHistory"),
          onToggle: (expanded) => {
            if (expanded && colorSchemeRef.current === "dark") {
              applyMailColorScheme(
                doc,
                colorSchemeRef.current,
                backgroundRef.current,
                false,
              );
            }
            resize();
            scheduleResize();
          },
        })
      : () => {};
    if (!nativeFrame) {
      doc.addEventListener("load", refresh, true);
      doc.addEventListener("error", refresh, true);
    }
    resize();
    setReady(true);
    scheduleClassifyLogos();
    notifyDocument.current?.(doc);
    cleanup.current = () => {
      notifyDocument.current?.(null);
      cancelAnimationFrame(pendingResize);
      cancelAnimationFrame(pendingRefresh);
      window.clearTimeout(pendingClassify);
      observer.disconnect();
      mutations.disconnect();
      imageTracker.dispose();
      restoreContextMenu();
      retryImages.current = () => {};
      restoreLinks();
      restoreQuoteFold();
      if (!nativeFrame) {
        doc.removeEventListener("load", refresh, true);
        doc.removeEventListener("error", refresh, true);
      }
    };
  }
  const failed = images.failed
    ? t("reader.body.failed", { value0: images.failed })
    : "";
  const timedOut = images.timedOut
    ? t("reader.body.timedOut", { value0: images.timedOut })
    : "";
  const imageErrors =
    failed && timedOut
      ? t("reader.body.value", { value0: failed, value1: timedOut })
      : failed || timedOut;
  const missingImageCount = images.failed + images.timedOut;
  return (
    <div
      className="mail-html-container"
      data-mail-debug-region={inspectable ? "" : undefined}
      aria-busy={!ready || images.waiting > 0}
    >
      {!ready && <MailBodySkeleton />}
      <iframe
        ref={frame}
        className={`mail-html mail-html-${colorScheme}`}
        title={title}
        sandbox="allow-same-origin allow-top-navigation-by-user-activation"
        referrerPolicy="no-referrer"
        srcDoc={srcDoc}
        onLoad={loaded}
      />
      {ready &&
        (statusOverlay ||
          images.waiting > 0 ||
          images.timedOut + images.failed > 0) && (
          <div className="mail-body-status-stack">
            {statusOverlay}
            {images.waiting > 0 && (
              <Badge
                variant="secondary"
                className="mail-status-pill"
                role="status"
                aria-label={t("reader.loading.images")}
                data-mail-image-state="loading"
              >
                <LoaderCircle className="animate-spin" aria-hidden="true" />
                <span>{t("reader.loading.loadingImages")}</span>
              </Badge>
            )}
            {images.timedOut + images.failed > 0 && (
              <div data-mail-image-state="error" role="alert">
                <Button
                  type="button"
                  variant="secondary"
                  className="mail-status-pill"
                  aria-label={t("reader.body.reloadImages")}
                  onClick={() => retryImages.current()}
                >
                  <ImageOff aria-hidden="true" />
                  <span className="mail-status-detail">
                    {missingImageCount === 1
                      ? t("reader.body.imageFailedLoad", {
                          value0: imageErrors,
                        })
                      : t("reader.body.imagesFailedLoad", {
                          value0: missingImageCount,
                          value1: imageErrors,
                        })}
                  </span>
                  <span className="mail-status-action">
                    {t("reader.body.reloadImages")}
                  </span>
                </Button>
              </div>
            )}
          </div>
        )}
    </div>
  );
}
