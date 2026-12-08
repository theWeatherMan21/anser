// 仅 DEV 构建使用的「切文件夹」取样驱动：合成点击侧栏文件夹行，量点击到列表
// 有新行绘制的耗时。production 构建里 import.meta.env.MODE === "production"
// 会把这整段连同入口一起消除，产物中不含 folder_switch 标记。
// 不读邮件内容，只输出文件夹名哈希、行数与耗时。

type ProbeCall = (line: string) => Promise<unknown>;

function hashPath(value: string): string {
  let h = 5381;
  for (let i = 0; i < value.length; i++) h = ((h << 5) + h + value.charCodeAt(i)) | 0;
  return (h >>> 0).toString(16).padStart(8, "0");
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

function listSignature(): string {
  const rows = document.querySelectorAll<HTMLElement>("[data-mail-id]");
  return `${rows.length}:${rows[0]?.dataset.mailId ?? ""}`;
}

async function waitForPaint(before: string, timeoutMs: number): Promise<number | null> {
  const started = performance.now();
  while (performance.now() - started < timeoutMs) {
    if (listSignature() !== before) {
      // 两帧稳定：等浏览器真正画一次新列表。
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      return Math.round(performance.now() - started);
    }
    await wait(16);
  }
  return null;
}

export async function runFolderSwitchProbe(write: ProbeCall): Promise<void> {
  await wait(3500);
  const rows = [
    ...document.querySelectorAll<HTMLElement>(
      ".remote-folder-row[data-folder-path]"
    ),
  ].slice(0, 6);
  if (!rows.length) {
    await write(
    JSON.stringify({
      kind: "folder_switch",
      error: "no-folder-rows",
      counts: {
        folderPaths: document.querySelectorAll("[data-folder-path]").length,
        remoteRows: document.querySelectorAll(".remote-folder-row").length,
        treeItems: document.querySelectorAll('[role="treeitem"]').length,
        buttons: document.querySelectorAll("button").length,
        bodyChars: document.body.innerText.length,
        mailRows: document.querySelectorAll("[data-mail-id]").length,
      },
    }),
  );
    return;
  }
  await write(
    JSON.stringify({ kind: "folder_switch", folders: rows.length, start: Date.now() }),
  );
  for (const round of [1, 2]) {
    for (const row of rows) {
      const path = row.dataset.folderPath ?? "";
      const before = listSignature();
      const started = performance.now();
      row.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
      const painted = await waitForPaint(before, 20000);
      const total = Math.round(performance.now() - started);
      await write(
        JSON.stringify({
          kind: "folder_switch",
          round,
          folder: hashPath(path),
          clickToRowsMs: painted,
          totalMs: total,
          rows: document.querySelectorAll("[data-mail-id]").length,
        }),
      );
      await wait(400);
    }
  }
  await write(JSON.stringify({ kind: "folder_switch", done: true }));
}
