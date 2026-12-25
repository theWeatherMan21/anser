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
  it("auto-folds Coremail/Foxmail '---- Replied Message ----' history using native <details>/<summary> and syncs state on open toggle", async () => {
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

    const toggle = doc.querySelector<HTMLElement>(
      'summary[data-anser-quote-toggle="true"]',
    )!;
    const folded = doc.querySelector<HTMLDetailsElement>(
      "details[data-anser-folded-quote]",
    )!;
    const foldedBody = folded.querySelector<HTMLElement>(
      '[data-anser-folded-quote-body="true"]',
    )!;
    expect(toggle).toBeTruthy();
    expect(toggle.tagName).toBe("SUMMARY");
    expect(folded.tagName).toBe("DETAILS");
    expect(folded.open).toBe(false);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("collapsed");
    expect(toggle.querySelector(".anser-quote-label-show")?.textContent).toBe(
      "显示历史会话",
    );
    expect(toggle.querySelector(".anser-quote-label-hide")?.textContent).toBe(
      "收起历史会话",
    );
    expect(foldedBody.textContent).toContain("---- Replied Message ----");
    expect(foldedBody.textContent).toContain("Earlier email body");
    expect(doc.body.textContent).toContain("VGM保函请查收");

    folded.open = true;
    await Promise.resolve();
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("expanded");
    expect(toggle.getAttribute("aria-label")).toBe("收起历史会话");
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect(onToggle).toHaveBeenLastCalledWith(true);

    folded.open = false;
    await Promise.resolve();
    expect(folded.getAttribute("data-anser-folded-quote")).toBe("collapsed");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.getAttribute("aria-label")).toBe("显示历史会话");
    expect(onToggle).toHaveBeenCalledTimes(2);
    expect(onToggle).toHaveBeenLastCalledWith(false);
    dispose();
  });

  it("lifts wrapped solo separator so separator and trailing history fold together", () => {
    const doc = htmlDoc(
      `<div><p>Latest reply.</p></div>` +
        `<div><div>---- Replied Message ----</div></div>` +
        `<div><p>Old body</p></div>`,
    );
    foldQuotedHistoryInDocument(doc, {
      showLabel: "显示历史会话",
      hideLabel: "收起历史会话",
    });

    const folded = doc.querySelector<HTMLDetailsElement>(
      "details[data-anser-folded-quote]",
    )!;
    expect(folded).toBeTruthy();
    const foldedBody = folded.querySelector(
      '[data-anser-folded-quote-body="true"]',
    )!;
    expect(foldedBody.textContent).toContain("---- Replied Message ----");
    expect(foldedBody.textContent).toContain("Old body");
    expect(doc.body.textContent).toContain("Latest reply.");
  });

  it("does not render a toggle for a trailing bare separator with no quoted content", () => {
    const doc = htmlDoc(
      `<div><p>Latest reply only.</p></div>` +
        `<div>---- Original Message ----</div>`,
    );
    foldQuotedHistoryInDocument(doc, {
      showLabel: "Show",
      hideLabel: "Hide",
    });
    expect(doc.querySelector('[data-anser-quote-toggle="true"]')).toBeNull();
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

    const bareTrailingSeparator = splitPlainQuotedHistory(
      "Latest reply only.\n\n---- Original Message ----\n",
    );
    expect(bareTrailingSeparator.quoted).toBe("");
  });
});
