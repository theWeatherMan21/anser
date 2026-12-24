// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import {
  foldQuotedHistoryInDocument,
  splitPlainQuotedHistory,
} from "./mail-quote-fold";

function htmlDoc(body: string): Document {
  return new DOMParser().parseFromString(
    `<!doctype html><html><head></head><body>${body}</body></html>`,
    "text/html",
  );
}

describe("foldQuotedHistoryInDocument", () => {
  it("auto-folds Coremail/Foxmail '---- Replied Message ----' history and expands on toggle click", () => {
    const doc = htmlDoc(
      `<div><p>Dear Jared, VGM保函请查收。</p></div>` +
        `<div>---- Replied Message ----</div>` +
        `<div>From: WINPAX-Jared &lt;op25.ngb@winpax.cn&gt;<br>Date: 11/27/2026</div>` +
        `<p>Earlier email body</p>`,
    );
    const onToggle = vi.fn();
    const dispose = foldQuotedHistoryInDocument(doc, {
      showLabel: "显示历史会话",
      hideLabel: "收起历史会话",
      onToggle,
    });

    const toggle = doc.querySelector<HTMLButtonElement>(
      '[data-anser-quote-toggle="true"]',
    )!;
    const folded = doc.querySelector<HTMLElement>("[data-anser-folded-quote]")!;
    expect(toggle).toBeTruthy();
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("collapsed");
    expect(folded.textContent).toContain("---- Replied Message ----");
    expect(folded.textContent).toContain("Earlier email body");
    expect(doc.body.textContent).toContain("VGM保函请查收");

    toggle.click();
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("expanded");
    expect(toggle.textContent).toContain("收起历史会话");
    expect(onToggle).toHaveBeenCalledTimes(1);

    toggle.click();
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("collapsed");
    expect(onToggle).toHaveBeenCalledTimes(2);
    dispose();
  });

  it("folds Gmail, Outlook, and Apple Mail quote containers while keeping pure forwards expanded", () => {
    const gmail = htmlDoc(
      `<div>Latest reply here.</div>` +
        `<div class="gmail_quote"><div class="gmail_attr">On Thu, Alice wrote:</div><blockquote>Old Gmail thread</blockquote></div>`,
    );
    foldQuotedHistoryInDocument(gmail, {
      showLabel: "Show",
      hideLabel: "Hide",
    });
    expect(
      gmail
        .querySelector("[data-anser-folded-quote]")
        ?.getAttribute("data-anser-folded-quote"),
    ).toBe("collapsed");

    const outlook = htmlDoc(
      `<div class="WordSection1"><p>Please confirm ETD.</p>` +
        `<div style="border:none;border-top:solid #E1E1E1 1.0pt"><p><b>From:</b> Alice<br><b>Sent:</b> Thu<br><b>Subject:</b> RE: Cargo</p></div>` +
        `<p>Earlier Outlook body</p></div>`,
    );
    foldQuotedHistoryInDocument(outlook, {
      showLabel: "Show",
      hideLabel: "Hide",
    });
    expect(
      outlook
        .querySelector("[data-anser-folded-quote]")
        ?.getAttribute("data-anser-folded-quote"),
    ).toBe("collapsed");

    // Pure forward with no authored content above quote must NOT collapse
    const pureForward = htmlDoc(
      `<blockquote type="cite"><p>Forwarded message with no preamble.</p></blockquote>`,
    );
    foldQuotedHistoryInDocument(pureForward, {
      showLabel: "Show",
      hideLabel: "Hide",
    });
    expect(
      pureForward.querySelector('[data-anser-quote-toggle="true"]'),
    ).toBeNull();
  });
});

describe("splitPlainQuotedHistory", () => {
  it("splits plain-text replies at quoted history markers and leaves non-quoted bodies intact", () => {
    const res = splitPlainQuotedHistory(
      "Thanks, noted!\n\nOn Thu, Dec 17, 2026 Alice wrote:\n> Old line 1\n> Old line 2",
    );
    expect(res.authored).toBe("Thanks, noted!");
    expect(res.quoted).toContain("On Thu, Dec 17, 2026 Alice wrote:");

    const simple = splitPlainQuotedHistory("Just a normal single email.");
    expect(simple.authored).toBe("Just a normal single email.");
    expect(simple.quoted).toBe("");

    const pureQuote = splitPlainQuotedHistory("> Only quoted text\n> Line 2");
    expect(pureQuote.quoted).toBe("");
  });
});
