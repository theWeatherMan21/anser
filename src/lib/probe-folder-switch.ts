// 仅 DEV 构建使用的无屏取样驱动：合成点击侧栏/列表/搜索框，量真实绘制耗时。
// production 构建里 import.meta.env.MODE === "production" 会把整段连同入口消除，
// 产物中不含 probe_ui 标记。不读邮件内容，只输出签名哈希、行数与耗时。

type ProbeCall = (line: string) => Promise<unknown>;

function hashText(value: string): string {
  let h = 5381;
  for (let i = 0; i < value.length; i++)
    h = ((h << 5) + h + value.charCodeAt(i)) | 0;
  return (h >>> 0).toString(16).padStart(8, "0");
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const listRows = () => [...document.querySelectorAll<HTMLElement>(".mail-row")];

/** 列表签名：行数 + 首末行发件人的哈希。任何一个变化都说明列表被重画。 */
function listSignature(): string {
  const rows = listRows();
  const first = rows[0]?.querySelector(".sender-name")?.textContent ?? "";
  const last = rows.at(-1)?.querySelector(".sender-name")?.textContent ?? "";
  return `${rows.length}:${hashText(first)}:${hashText(last)}`;
}

async function waitFor(
  condition: () => boolean,
  timeoutMs: number,
): Promise<number | null> {
  const started = performance.now();
  while (performance.now() - started < timeoutMs) {
    if (condition()) {
      // 两帧稳定：等浏览器真正画一次。隐藏窗口里 rAF 会被节流，
      // 所以再加一个 setTimeout 兜底，避免取样卡死。
      await new Promise<void>((resolve) => {
        let settled = false;
        const done = () => {
          if (!settled) {
            settled = true;
            resolve();
          }
        };
        requestAnimationFrame(() => requestAnimationFrame(done));
        setTimeout(done, 150);
      });
      return Math.round(performance.now() - started);
    }
    await wait(16);
  }
  return null;
}

function setInputValue(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

/** 从一个真实主题里取一个可搜索的片段：优先连续中文，其次 3 字母以上的单词。 */
function searchToken(): string {
  const subject =
    listRows()[0]?.querySelector<HTMLElement>(".mail-row-main")?.textContent ??
    "";
  const cjk = subject.match(/[\u4e00-\u9fa5]{2,}/);
  if (cjk) return cjk[0].slice(0, 4);
  const word = subject.match(/[A-Za-z]{3,}/);
  return word ? word[0] : "";
}

type Probe = {
  stage: string;
  rows?: number;
  clickToRowsMs?: number | null;
  totalMs?: number;
  rounds?: string;
  error?: string;
  turns?: number;
  chars?: string;
  token?: string;
  folder?: string;
  hash?: string;
  bootToListMs?: number | null;
  [key: string]: unknown;
};

export async function runFolderSwitchProbe(
  write: ProbeCall,
  tokens: string[] = [],
): Promise<void> {
  const startedAt = performance.now();
  const emit = async (line: Probe) => {
    await write(JSON.stringify({ kind: "probe_ui", ...line }));
  };

  // 1) 启动 → 真实列表第一屏
  const bootToListMs = await waitFor(() => listRows().length > 0, 120000);
  await emit({
    stage: "list_ready",
    bootToListMs,
    rows: listRows().length,
    msSinceProbe: Math.round(performance.now() - startedAt),
  });
  if (bootToListMs === null) return;

  // Direct-only evidence path: real list clicks, no reader-content injection.
  if (tokens[0] === "__direct__") {
    const runId = `direct-${Date.now()}`;
    const trace = (stage: string, extra: Record<string, unknown> = {}) =>
      void emit({ stage, runId, wall: Date.now(), mono: performance.now(), ...extra });
    const state = () => ({ readerViewport: document.querySelectorAll("#mail-reader-content").length, conversationStream: document.querySelectorAll(".conversation-stream").length, turns: document.querySelectorAll("[data-mail-id]").length,
      selected: document.querySelectorAll(".mail-row.selected, .mail-row.active, [aria-selected=true]").length });
    const observer = new MutationObserver(() => trace("dom_change", state()));
    observer.observe(document.body, { childList: true, subtree: true, attributes: true,
      attributeFilter: ["class", "aria-selected"] });
    document.addEventListener("click", (event) => {
      if ((event.target as Element)?.closest(".mail-row-main")) trace("click_capture", state());
    }, true);
    let sampleCount = 0;
    const positionTimer = window.setInterval(() => {
      const viewport = document.querySelector<HTMLElement>("#mail-reader-content");
      const stream = document.querySelector<HTMLElement>(".conversation-stream");
      const heads = [...document.querySelectorAll<HTMLElement>("[data-mail-id]")];
      const last = heads.at(-1);
      trace("position_sample", { sample: sampleCount++, ...state(),
        top: viewport?.scrollTop ?? null, height: viewport?.scrollHeight ?? null,
        clientHeight: viewport?.clientHeight ?? null,
        newestTop: last && viewport ? last.getBoundingClientRect().top - viewport.getBoundingClientRect().top : null,
        opacity: stream ? getComputedStyle(stream).opacity : null,
        locating: viewport?.closest(".locating") !== null });
      if (sampleCount >= 1000) clearInterval(positionTimer);
    }, 50);
    const scheduled = performance.now();
    trace("control_timer_scheduled", { delay: 1000 });
    await new Promise<void>((resolve) => setTimeout(() => {
      trace("control_timer_fired", { actualDelay: performance.now() - scheduled }); resolve();
    }, 1000));

    for (let repeat = 0; repeat < 3; repeat++) {
      for (const index of [0, 1, 2]) {
        const row = listRows()[index];
        const button = row?.querySelector<HTMLElement>(".mail-row-main");
        await emit({ stage: "direct_before_click", repeat, index,
          target: hashText(row?.textContent ?? ""), wall: Date.now() });
        if (!button) { await emit({ stage: "direct_missing", repeat, index }); continue; }
        button.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        await wait(10000);
        await emit({ stage: "direct_after_click", repeat, index, wall: Date.now(),
          turns: document.querySelectorAll("[data-mail-id]").length });
      }
    }
    await emit({ stage: "done", totalMs: Math.round(performance.now() - startedAt) });
    return;
  }

  // 2) 展开账号：文件夹行只在账号展开后挂载
  const account = document.querySelector<HTMLElement>(".nav-item.account-item");
  if (account) {
    account.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
    const t0 = performance.now();
    const listed = await waitFor(
      () =>
        document.querySelectorAll(".remote-folder-row[data-folder-path]")
          .length > 0,
      20000,
    );
    await emit({
      stage: "expand_account",
      clickToRowsMs: listed,
      totalMs: Math.round(performance.now() - t0),
      rows: document.querySelectorAll(".remote-folder-row[data-folder-path]")
        .length,
    });
    await wait(300);
  }

  // 3) 切文件夹：两轮 × 最多 6 个文件夹，等列表签名变化
  const folders = [
    ...document.querySelectorAll<HTMLElement>(
      ".remote-folder-row[data-folder-path]",
    ),
  ].slice(0, 6);
  await emit({ stage: "folders", rows: folders.length });
  for (const round of [1, 2]) {
    for (const row of folders) {
      const path = row.dataset.folderPath ?? "";
      const target = row.querySelector<HTMLElement>(".folder-item") ?? row;
      const before = listSignature();
      const t0 = performance.now();
      target.dispatchEvent(
        new MouseEvent("click", { bubbles: true, cancelable: true }),
      );
      const painted = await waitFor(() => listSignature() !== before, 30000);
      await emit({
        stage: "folder_switch",
        rounds: `r${round}`,
        hash: hashText(path),
        clickToRowsMs: painted,
        totalMs: Math.round(performance.now() - t0),
        rows: listRows().length,
      });
      await wait(300);
    }
  }

  // 3) 搜索：输入真实主题片段 → 等列表签名变化 → 清空
  const input = document.querySelector<HTMLInputElement>(".search-box input");
  const token = input ? searchToken() : "";
  if (input && token) {
    const before = listSignature();
    const t0 = performance.now();
    setInputValue(input, token);
    const painted = await waitFor(() => listSignature() !== before, 30000);
    await emit({
      stage: "search",
      token: `${token.length}chars`,
      clickToRowsMs: painted,
      totalMs: Math.round(performance.now() - t0),
      rows: listRows().length,
    });
    const cleared = listSignature();
    setInputValue(input, "");
    await waitFor(() => listSignature() !== cleared, 30000);
    await wait(300);
  } else {
    await emit({ stage: "search", error: input ? "no-token" : "no-input" });
  }

  // 4) 打开三封对话：切到「已发送」（有本地正文的邮件都在这里），按外部给的
  //    搜索词逐封点开 → 等阅读区出现正文 → 记录轮数与耗时。
  //    R22 帧序列由 conversation-reader 自己的取样写回，这里只负责触发。
  const sentNav = document.querySelectorAll<HTMLElement>(
    ".primary-nav .nav-item",
  )[2];
  if (sentNav) {
    const before = listSignature();
    sentNav.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
    const painted = await waitFor(() => listSignature() !== before, 30000);
    await emit({
      stage: "nav_sent",
      clickToRowsMs: painted,
      rows: listRows().length,
    });
    await wait(400);
  }

  for (const [index, token] of tokens.slice(0, 3).entries()) {
    const search =
      document.querySelector<HTMLInputElement>(".search-box input");
    if (!search) {
      await emit({ stage: "open", turns: 0, error: "no-search-input" });
      continue;
    }
    const beforeRows = listSignature();
    setInputValue(search, token);
    await waitFor(() => listSignature() !== beforeRows, 30000);
    // 结果里可能包含没有本地正文的邮件（detail 取不到原信 → 阅读区不会挂载），
    // 逐行试到第一封能完整打开的为止，最多试 4 行。
    let opened = false;
    for (const attempt of [0, 1, 2, 3]) {
      const row = listRows()[attempt];
      const button = row?.querySelector<HTMLElement>(".mail-row-main");
      if (!button) {
        await emit({
          stage: "open",
          turns: 0,
          error: "no-row",
          folder: `t${index}`,
          rounds: `a${attempt}`,
        });
        break;
      }
      const before = document.querySelectorAll("[data-mail-id]").length;
      const t0 = performance.now();
      button.dispatchEvent(
        new MouseEvent("click", { bubbles: true, cancelable: true }),
      );
      const painted = await waitFor(() => {
        const turns = [
          ...document.querySelectorAll<HTMLElement>("[data-mail-id]"),
        ];
        const text = turns.map((t) => t.textContent ?? "").join("");
        return (
          turns.length > 0 && text.trim().length > 40 && turns.length !== before
        );
      }, 6000);
      const turns = document.querySelectorAll<HTMLElement>("[data-mail-id]");
      await emit({
        stage: "open",
        turns: turns.length,
        chars: turns.length
          ? [...turns].map((t) => (t.textContent ?? "").trim().length).join("/")
          : "0",
        clickToRowsMs: painted,
        totalMs: Math.round(performance.now() - t0),
        rows: listRows().length,
        folder: `t${index}`,
        rounds: `a${attempt}`,
      });
      if (painted !== null) {
        opened = true;
        break;
      }
    }
    if (!opened) {
      await emit({
        stage: "open",
        turns: 0,
        error: "no-readable-body",
        folder: `t${index}`,
      });
    }
    // 让 R22 取样跑满 2.5 秒再开下一封，避免两封的帧序列串在一起。
    await wait(6500);
  }
  const clear = document.querySelector<HTMLInputElement>(".search-box input");
  if (clear) setInputValue(clear, "");
  await emit({
    stage: "done",
    totalMs: Math.round(performance.now() - startedAt),
  });
}