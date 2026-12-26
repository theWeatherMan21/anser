// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { RulesPanel } from "./rules-panel";
import { SidebarProvider } from "./ui/sidebar";
import * as api from "@/lib/api";
import { setInterfaceLanguage } from "@/lib/i18n";
import { makeDemo } from "@/lib/demo";
import type { FolderSettings, Rule } from "@/lib/types";
import type { RuleExecution } from "./rule-executions";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
let root: Root, host: HTMLDivElement, hits: RuleExecution[];
const data = makeDemo();
const account = data.accounts[1];
const folders = ["INBOX", "Archive", "&UXZO1mWHTvZZOQ-", "Isolated"].map(
  (name, i) => ({
    accountId: account.id,
    name,
    displayName: ["收件箱", "归档", "其他文件夹", "异常目录"][i],
    delimiter: "/",
    selectable: true,
    roles: [],
    syncError: name === "Isolated" ? "目录已隔离" : undefined,
  }),
);
const settings: FolderSettings = { folders, mappings: [] };
const showTasks = vi.fn();
async function click(label: string) {
  const button = [...document.querySelectorAll("button")].find(
    (b) => b.textContent?.trim() === label,
  );
  expect(button).toBeTruthy();
  await act(async () => button!.click());
}
async function select(label: string, option: string) {
  await act(async () =>
    document
      .querySelector(`[aria-label="${label}"]`)!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      ),
  );
  const item = [...document.querySelectorAll('[role="option"]')].find(
    (e) => e.textContent === option,
  );
  expect(item).toBeTruthy();
  await act(async () => (item as HTMLElement).click());
}
async function render(rules: Rule[] = []) {
  await act(async () =>
    root.render(
      <SidebarProvider>
        <RulesPanel
          data={{ ...data, rules }}
          onChange={vi.fn()}
          onShowTasks={showTasks}
        />
      </SidebarProvider>,
    ),
  );
}
function legacyServerRule(action: "serverCopy" | "serverMove"): Rule {
  return {
    id: "existing-server-rule",
    name: "已有服务器规则",
    accountId: "",
    enabled: true,
    mode: "all",
    conditions: [{ field: "subject", operator: "contains", value: "" }],
    action,
    destination: "",
    sourceFolder: "",
    actions: [{ action, destination: "", sourceFolder: "" }],
    stop: true,
  };
}
async function openExistingRule() {
  await act(async () =>
    document.querySelector<HTMLButtonElement>('[title="编辑规则"]')!.click(),
  );
}
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  HTMLElement.prototype.scrollIntoView = vi.fn();
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: false,
      addEventListener() {},
      removeEventListener() {},
    })),
  );
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  hits = [];
  showTasks.mockClear();
  vi.spyOn(api, "call").mockImplementation(async <T,>(command: string) => {
    if (command === "folder_settings") return settings as T;
    if (command === "rule_executions") return hits as T;
    if (command === "rule_runs") return [] as T;
    if (command === "preview_rule") return ["example subject"] as T;
    return undefined as T;
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("places a single primary rule action with the empty state or heading", async () => {
  await render();
  const createButtons = () =>
    [...host.querySelectorAll("button")].filter(
      (button) => button.textContent === "新建规则",
    );
  const [emptyAction] = createButtons();
  expect(createButtons()).toHaveLength(1);
  expect(emptyAction.dataset.variant).toBe("default");
  expect(emptyAction.closest('[data-slot="empty"]')).not.toBeNull();
  await act(async () => emptyAction.click());
  expect(document.querySelector('[role="dialog"]')).toBeTruthy();

  await render([legacyServerRule("serverMove")]);
  expect(createButtons().map((button) => button.dataset.variant)).toEqual([
    "default",
  ]);
  expect(createButtons()[0].closest(".panel-heading")).not.toBeNull();
});

it("requires account/source/target, excludes isolated and same folders, and only previews before saving", async () => {
  await render([legacyServerRule("serverMove")]);
  await openExistingRule();
  expect(
    (
      document.querySelector(
        '[aria-label="规则来源文件夹"]',
      ) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  await select("规则适用账号", account.email);
  await select("规则来源文件夹", "收件箱");
  await act(async () =>
    document
      .querySelector('[aria-label="规则目标文件夹"]')!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      ),
  );
  const options = [...document.querySelectorAll('[role="option"]')].map(
    (e) => e.textContent,
  );
  expect(options).not.toContain("收件箱");
  expect(options).not.toContain("异常目录");
  expect(options).toContain("其他文件夹");
  const target = [...document.querySelectorAll('[role="option"]')].find(
    (e) => e.textContent === "其他文件夹",
  )!;
  await act(async () => (target as HTMLElement).click());
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenCalledWith("preview_rule", {
    rule: expect.objectContaining({
      action: "serverMove",
      accountId: account.id,
      sourceFolder: "INBOX",
      destination: "&UXZO1mWHTvZZOQ-",
    }),
  });
  expect(api.call).not.toHaveBeenCalledWith("run_rules");
  expect(document.body.textContent).toContain("example subject");
  await act(async () =>
    document
      .querySelector("form")!
      .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
  );
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        sourceFolder: "INBOX",
        destination: "&UXZO1mWHTvZZOQ-",
        action: "serverMove",
      }),
    ],
  });
});
it("clears destinations when switching back to local actions", async () => {
  await render([legacyServerRule("serverCopy")]);
  await openExistingRule();
  await select("规则适用账号", account.email);
  await select("规则来源文件夹", "收件箱");
  await select("规则目标文件夹", "归档");
  await select("规则执行动作", "移动到本地文件夹");
  expect(document.querySelector('[aria-label="规则来源文件夹"]')).toBeNull();
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      sourceFolder: "",
      destination: "",
      action: "folder",
    }),
  });
});
it("shows task uncertainty without offering replay and retries only a failed enqueue", async () => {
  hits = ["uncertain", "blocked", "completed"].map((status) => ({
    id: status,
    ruleId: "r-inv",
    ruleName: "发票归类",
    mailId: `mail-${status}`,
    accountEmail: account.email,
    sender: "finance@example.com",
    subject: status,
    action: "serverMove",
    source: "收件箱",
    target: "归档",
    status,
    error: status === "uncertain" ? "连接中断，结果未确认" : "",
    operationId: status === "blocked" ? null : "task",
    updatedAt: "2026-11-14T10:00:00+08:00",
  }));
  await render();
  const historyTrigger = document.querySelector<HTMLButtonElement>(
    'button[aria-label="展开或收起规则执行记录"]',
  );
  if (historyTrigger?.getAttribute("aria-expanded") === "false")
    await act(async () => historyTrigger.click());
  expect(document.body.textContent).toContain("结果未确认");
  expect(document.body.textContent).toContain("连接中断，结果未确认");
  const rows = [...document.querySelectorAll(".rule-history-row")];
  expect(rows).toHaveLength(3);
  const uncertain = rows.find((row) => row.textContent?.includes("uncertain"))!;
  expect(uncertain.textContent).toContain("收件箱");
  expect(uncertain.textContent).toContain("归档");
  expect(uncertain.textContent).toContain("移动");
  await click("查看任务");
  expect(showTasks).toHaveBeenCalledOnce();
  await click("重试执行");
  expect(api.call).toHaveBeenCalledWith("retry_rule_execution", {
    id: "blocked",
  });
  await click("忽略");
  expect(api.call).toHaveBeenCalledWith("dismiss_rule_execution", {
    id: "blocked",
  });
  expect(api.call).not.toHaveBeenCalledWith(
    "directory_operation_action",
    expect.anything(),
  );
});

it("offers cancel task on queued server operations inside rule history", async () => {
  hits = [
    {
      id: "queued-hit",
      ruleId: "r-inv",
      ruleName: "发票归类",
      mailId: "mail-q1",
      accountEmail: account.email,
      sender: "finance@example.com",
      subject: "Queued Invoice",
      action: "serverMove",
      source: "收件箱",
      target: "归档",
      status: "queued",
      error: "",
      operationId: "op-queued-1",
      updatedAt: "2026-12-25T10:00:00+08:00",
    },
  ];
  await render();
  const historyTrigger = document.querySelector<HTMLButtonElement>(
    'button[aria-label="展开或收起规则执行记录"]',
  );
  if (historyTrigger?.getAttribute("aria-expanded") === "false")
    await act(async () => historyTrigger.click());
  await click("取消任务");
  expect(api.call).toHaveBeenCalledWith("directory_operation_action", {
    id: "op-queued-1",
    action: "cancel",
  });
});

it("binds execution summaries and expandable history directly to each rule card", async () => {
  const openMail = vi.fn();
  const rule: Rule = {
    id: "rule-bound-1",
    name: "波兰代理分拣",
    accountId: account.id,
    enabled: true,
    mode: "all",
    conditions: [{ field: "subject", operator: "contains", value: "Poland" }],
    action: "serverMove",
    sourceFolder: "INBOX",
    destination: "The Great Baltic",
    actions: [
      {
        action: "serverMove",
        sourceFolder: "INBOX",
        destination: "The Great Baltic",
      },
    ],
    stop: false,
  };
  vi.spyOn(api, "call").mockImplementation(async <T,>(command: string) => {
    if (command === "folder_settings") return settings as T;
    if (command === "rule_history_summary")
      return [
        {
          ruleId: rule.id,
          total: 2,
          completed: 1,
          pending: 0,
          attention: 1,
          lastAt: "2026-12-25T10:00:00+08:00",
        },
      ] as T;
    if (command === "rule_history")
      return [
        {
          id: "exec-1",
          ruleId: rule.id,
          ruleName: rule.name,
          mailId: "mail-poland-1",
          accountEmail: account.email,
          sender: "agent@terramar.pl",
          subject: "Booking Poland #123",
          action: "serverMove",
          source: "收件箱",
          target: "The Great Baltic",
          status: "completed",
          error: "",
          operationId: "op-1",
          updatedAt: "2026-12-25T10:00:00+08:00",
        },
      ] as T;
    if (command === "rule_runs") return [] as T;
    return undefined as T;
  });

  await act(async () =>
    root.render(
      <SidebarProvider>
        <RulesPanel
          data={{ ...data, rules: [rule] }}
          onChange={vi.fn()}
          onShowTasks={showTasks}
          onOpenMail={openMail}
        />
      </SidebarProvider>,
    ),
  );
  expect(document.body.textContent).toContain("命中 2 封 · 1 完成");
  expect(document.body.textContent).toContain("1 需处理");
  await click("命中 2 封 · 1 完成");
  expect(document.body.textContent).toContain("Booking Poland #123");
  expect(document.body.textContent).toContain("The Great Baltic");
  await click("Booking Poland #123");
  expect(openMail).toHaveBeenCalledWith("mail-poland-1");
});
it("does not expose a full-address Gmail account as a supported remote rule account", async () => {
  await render([legacyServerRule("serverCopy")]);
  await openExistingRule();
  await act(async () =>
    document
      .querySelector('[aria-label="规则适用账号"]')!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      ),
  );
  const gmail = [...document.querySelectorAll('[role="option"]')].find(
    (e) => e.textContent === data.accounts[0].email,
  )!;
  expect(gmail.getAttribute("data-disabled")).not.toBeNull();
});

it("offers all local and remote copy and move destinations in a fixed-width row", async () => {
  await render();
  await click("新建规则");
  expect(
    document.querySelector('[data-slot="dialog-content"]')?.className,
  ).toContain("w-[900px]");
  const row = document.querySelector(
    '[aria-label="规则执行动作"]',
  )?.parentElement;
  expect(
    row?.querySelector('input[placeholder="例如：项目 / 设计"]'),
  ).not.toBeNull();
  expect(row?.lastElementChild?.className).toContain("ml-auto");
  await act(async () =>
    document
      .querySelector('[aria-label="规则执行动作"]')!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      ),
  );
  const options = [...document.querySelectorAll('[role="option"]')].map(
    (item) => item.textContent,
  );
  expect(options).toEqual(
    expect.arrayContaining([
      "复制到本地文件夹",
      "移动到本地文件夹",
      "复制到远程文件夹",
      "移动到远程文件夹",
    ]),
  );
});

it("offers complete save without a folder and save-and-classify with a local destination", async () => {
  await render();
  await click("新建规则");
  await select("规则执行动作", "完整保存到本地");
  expect(
    document.querySelector('input[placeholder="例如：项目 / 设计"]'),
  ).toBeNull();
  await select("规则执行动作", "完整保存并归入本地文件夹");
  expect(
    document.querySelector('input[placeholder="例如：项目 / 设计"]'),
  ).not.toBeNull();
  await select("条件字段", "正文");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      action: "saveFolder",
      conditions: [expect.objectContaining({ field: "body" })],
    }),
  });
  expect(api.call).not.toHaveBeenCalledWith("run_rules");
});
it("saves move and mark-read as ordered steps in one rule", async () => {
  await render([legacyServerRule("serverMove")]);
  await openExistingRule();
  await select("规则适用账号", account.email);
  await select("规则来源文件夹", "收件箱");
  await select("规则目标文件夹", "归档");
  await click("添加动作");
  await select("规则执行动作 2", "标记为已读");
  await act(async () =>
    document
      .querySelector("form")!
      .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
  );
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        actions: [
          expect.objectContaining({
            action: "serverMove",
            sourceFolder: "INBOX",
            destination: "Archive",
          }),
          expect.objectContaining({ action: "read" }),
        ],
      }),
    ],
  });
});
it("offers size and boundary text comparisons in rule preview", async () => {
  await render();
  await click("新建规则");
  await select("条件比较", "以此结尾");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({ field: "subject", operator: "endsWith" }),
      ],
    }),
  });
  await select("条件字段", "邮件大小（KB）");
  expect(
    (document.querySelector('[aria-label="条件值"]') as HTMLInputElement).type,
  ).toBe("number");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({ field: "sizeKb", operator: "greaterThan" }),
      ],
    }),
  });
});
it("offers read and starred status values and a shadcn date picker", async () => {
  await render();
  await click("新建规则");
  await select("条件字段", "已读状态");
  expect(document.querySelector('input[aria-label="条件值"]')).toBeNull();
  await select("条件值", "未读");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({
          field: "read",
          operator: "equals",
          value: "false",
        }),
      ],
    }),
  });
  await select("条件字段", "星标状态");
  await select("条件值", "有星标");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({
          field: "starred",
          operator: "equals",
          value: "true",
        }),
      ],
    }),
  });
  await select("条件字段", "邮件日期");
  expect(document.querySelector('input[type="date"]')).toBeNull();
  expect(document.querySelector('[aria-label="条件日期"]')).not.toBeNull();
});

it("offers copied receivers, priority and received-day conditions", async () => {
  await render();
  await click("新建规则");
  await select("条件字段", "抄送");
  expect(
    (document.querySelector('[aria-label="条件值"]') as HTMLInputElement).type,
  ).toBe("text");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({ field: "cc", operator: "contains" }),
      ],
    }),
  });
  await select("条件字段", "收件人或抄送");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({
          field: "recipientsOrCc",
          operator: "contains",
        }),
      ],
    }),
  });
  await select("条件字段", "优先级");
  await select("条件值", "高");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({
          field: "priority",
          operator: "equals",
          value: "high",
        }),
      ],
    }),
  });
  await select("条件字段", "已接收天数");
  const days = document.querySelector(
    '[aria-label="条件值"]',
  ) as HTMLInputElement;
  expect(days.type).toBe("number");
  expect(days.placeholder).toBe("天数");
  await click("预览匹配，不执行动作");
  expect(api.call).toHaveBeenLastCalledWith("preview_rule", {
    rule: expect.objectContaining({
      conditions: [
        expect.objectContaining({
          field: "ageDays",
          operator: "greaterThan",
        }),
      ],
    }),
  });
});

it("saves legacy rules with a server action in the second step and requires every server target", async () => {
  const first = { action: "read", sourceFolder: "", destination: "" };
  const second = {
    action: "serverCopy",
    sourceFolder: "INBOX",
    destination: "",
  };
  const third = {
    action: "serverMove",
    sourceFolder: "Archive",
    destination: "INBOX",
  };
  const rule = {
    ...legacyServerRule("serverCopy"),
    ...first,
    accountId: account.id,
    conditions: [{ field: "subject", operator: "contains", value: "invoice" }],
    actions: [first, second, third],
  };
  await render([rule]);
  await openExistingRule();
  const submit = document.querySelector<HTMLButtonElement>(
    ".rule-form button[type=submit]",
  )!;
  expect(submit.disabled).toBe(true);
  const target = document.querySelectorAll('[aria-label="规则目标文件夹"]')[0];
  await act(async () =>
    target.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
    ),
  );
  const archive = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((option) => option.textContent === "归档")!;
  await act(async () => archive.click());
  expect(submit.disabled).toBe(false);
  await act(async () => submit.click());
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        action: "read",
        destination: "",
        actions: [first, { ...second, destination: "Archive" }, third],
      }),
    ],
  });
});

it("blocks both buttons and form submission for a date condition without a value", async () => {
  await render([
    {
      ...legacyServerRule("serverMove"),
      action: "read",
      actions: [{ action: "read", sourceFolder: "", destination: "" }],
      conditions: [{ field: "date", operator: "after", value: "" }],
    },
  ]);
  await openExistingRule();
  const submit = document.querySelector<HTMLButtonElement>(
    ".rule-form button[type=submit]",
  )!;
  expect(submit.disabled).toBe(true);
  await act(async () =>
    submit.form!.dispatchEvent(
      new Event("submit", { bubbles: true, cancelable: true }),
    ),
  );
  expect(api.call).not.toHaveBeenCalledWith("save_rules", expect.anything());
});

it("localizes rule values and singular preview counts in English", async () => {
  setInterfaceLanguage("en");
  try {
    vi.mocked(api.call).mockImplementation(
      async <T,>(command: string) =>
        (command === "preview_rule"
          ? ["Match", "Pending（等待完整邮件核对）"]
          : []) as T,
    );
    await render([
      {
        ...legacyServerRule("serverCopy"),
        action: "read",
        actions: [{ action: "read", sourceFolder: "", destination: "" }],
        conditions: [{ field: "read", operator: "equals", value: "false" }],
      },
    ]);
    expect(host.textContent).toContain("Read status Equals Unread");
    await act(async () =>
      document.querySelector<HTMLButtonElement>('[title="Edit rule"]')!.click(),
    );
    await click("Preview matches without running actions");
    expect(document.querySelector(".rule-preview")?.textContent).toContain(
      "This preview: 1 match.",
    );
    expect(document.querySelector(".rule-preview")?.textContent).toContain(
      "1 more message awaits complete-message verification.",
    );
    expect(document.querySelector(".rule-preview")?.textContent).toContain(
      "Pending (awaiting complete-message verification)",
    );
  } finally {
    setInterfaceLanguage("zh-CN");
  }
});

it("selects an existing tag when editing a rule whose tag was removed", async () => {
  const existingRule: Rule = {
    id: "tag-rule",
    name: "项目打标",
    accountId: "",
    enabled: true,
    mode: "all",
    conditions: [{ field: "subject", operator: "contains", value: "项目" }],
    action: "tag",
    destination: "旧标签",
    sourceFolder: "",
    actions: [{ action: "tag", destination: "旧标签", sourceFolder: "" }],
    stop: false,
  };
  await render([existingRule]);
  expect(host.textContent).toContain("添加标签「旧标签」");
  await openExistingRule();
  const tag = document.querySelector<HTMLButtonElement>("#rule-tag-0")!;
  const save = document.querySelector<HTMLButtonElement>(
    'button[type="submit"]',
  )!;
  expect(tag.textContent).toBe("标签不存在");
  expect(save.disabled).toBe(true);
  await select("标签", "跟进");
  expect(tag.textContent).toBe("跟进");
  expect(save.disabled).toBe(false);
  await act(async () => save.click());
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        action: "tag",
        destination: "跟进",
        actions: [{ action: "tag", destination: "跟进", sourceFolder: "" }],
      }),
    ],
  });
});

it("supports selecting a synced contact group in sender conditions", async () => {
  vi.mocked(api.call).mockImplementation(async <T,>(command: string) => {
    if (command === "list_contact_groups") {
      return [
        {
          id: "bulk:p-eu:g-pl",
          name: "波兰代理",
          members: ["a@pl.example", "b@pl.example"],
          source: "bulk",
          sourcePresetName: "欧洲代理",
          updatedAt: "2026-12-25T00:00:00Z",
        },
      ] as T;
    }
    return [] as T;
  });
  await render([
    {
      id: "group-rule",
      name: "波兰归类",
      accountId: "",
      enabled: true,
      mode: "all",
      conditions: [
        { field: "sender", operator: "contains", value: "old@pl.example" },
      ],
      action: "read",
      destination: "",
      sourceFolder: "",
      actions: [{ action: "read", destination: "", sourceFolder: "" }],
      stop: false,
    },
  ]);
  await openExistingRule();
  await select("条件比较", "属于通讯录分组");
  expect(document.querySelector(".rule-editor-summary")?.textContent).toContain(
    "「波兰代理」",
  );
  const save = document.querySelector<HTMLButtonElement>(
    'button[type="submit"]',
  )!;
  expect(save.disabled).toBe(false);
  await act(async () => save.click());
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        conditions: [
          {
            field: "sender",
            operator: "inGroup",
            value: "bulk:p-eu:g-pl",
          },
        ],
      }),
    ],
  });
});

it("allows selecting all folders as the source for remote move rules", async () => {
  vi.mocked(api.call).mockImplementation(async <T,>(command: string) => {
    if (command === "folder_settings") return settings as T;
    return [] as T;
  });
  await render([
    {
      ...legacyServerRule("serverMove"),
      accountId: account.id,
      conditions: [{ field: "subject", operator: "contains", value: "invoice" }],
      destination: "Archive",
      sourceFolder: "INBOX",
      actions: [
        { action: "serverMove", sourceFolder: "INBOX", destination: "Archive" },
      ],
    },
  ]);
  await openExistingRule();
  await select("规则来源文件夹", "全部文件夹");
  const save = document.querySelector<HTMLButtonElement>(
    'button[type="submit"]',
  )!;
  expect(save.disabled).toBe(false);
  await act(async () => save.click());
  expect(api.call).toHaveBeenCalledWith("save_rules", {
    rules: [
      expect.objectContaining({
        action: "serverMove",
        sourceFolder: "*",
        destination: "Archive",
        actions: [
          { action: "serverMove", sourceFolder: "*", destination: "Archive" },
        ],
      }),
    ],
  });
});

it("renders grouped blocking diagnostics, per-rule 24h health, inline topError, and recovery actions", async () => {
  const bodyRule: Rule = {
    id: "rule-body-direct",
    name: "Direct",
    accountId: account.id,
    enabled: true,
    mode: "all",
    conditions: [{ field: "body", operator: "contains", value: "Dear Russo" }],
    action: "serverMove",
    sourceFolder: "*",
    destination: "Direct",
    actions: [
      { action: "serverMove", sourceFolder: "*", destination: "Direct" },
    ],
    stop: true,
  };
  const laterRule: Rule = {
    id: "rule-later-jevon",
    name: "Jevon",
    accountId: account.id,
    enabled: true,
    mode: "any",
    conditions: [{ field: "subject", operator: "contains", value: "KTL" }],
    action: "serverMove",
    sourceFolder: "*",
    destination: "Archive",
    actions: [
      { action: "serverMove", sourceFolder: "*", destination: "Archive" },
    ],
    stop: false,
  };
  vi.spyOn(api, "call").mockImplementation(async <T,>(command: string) => {
    if (command === "folder_settings") return settings as T;
    if (command === "rule_history_summary")
      return [
        {
          ruleId: bodyRule.id,
          total: 240,
          completed: 239,
          completed24h: 12,
          pending: 0,
          attention: 1,
          lastAt: "2026-12-26T05:00:00Z",
          topError: "目标邮件编号已指向其他本地记录，请重新收取核对",
        },
      ] as T;
    if (command === "rule_diagnostics")
      return {
        runsQueued: 497,
        runsRunning: 1,
        runsPaused: 0,
        runsBlocked: 86,
        runsCompleted24h: 30,
        dirOpsQueued: 1,
        dirOpsBlocked: 2,
        dirOpsCompleted24h: 5,
        execBlocked: 0,
        activeRunStep: "Direct",
        activeRunFolder: "Jevon 组",
        blockedReasons: [
          {
            source: "rule_run",
            code: "content_changed",
            rawError: "规则原件内容已变化，未执行后续动作",
            count: 86,
            affectedRules: ["Direct"],
            sampleFolders: ["Jevon 组"],
            latestAt: "2026-12-26T05:25:00Z",
          },
          {
            source: "directory_operation",
            code: "target_conflict",
            rawError: "目标邮件编号已指向其他本地记录，请重新收取核对",
            count: 2,
            affectedRules: ["Direct"],
            sampleFolders: ["收件箱"],
            latestAt: "2026-12-26T05:20:00Z",
          },
        ],
        perRuleRuns: [
          {
            ruleId: bodyRule.id,
            ruleName: "Direct",
            queued: 497,
            blocked: 86,
          },
        ],
      } as T;
    if (command === "rule_runs") return [] as T;
    if (command === "rule_run_bulk_action") return 86 as T;
    if (command === "retry_blocked_directory_operations") return 2 as T;
    return undefined as T;
  });

  await act(async () =>
    root.render(
      <SidebarProvider>
        <RulesPanel
          data={{ ...data, rules: [bodyRule, laterRule] }}
          onChange={vi.fn()}
          onShowTasks={vi.fn()}
        />
      </SidebarProvider>,
    ),
  );

  expect(document.body.textContent).toContain("检测到 88 项阻塞");
  expect(document.body.textContent).toContain("在线邮件头格式与原件校验不一致");
  expect(document.body.textContent).toContain("规则原件内容已变化，未执行后续动作");
  expect(document.body.textContent).toContain("近24h完成 12 封");
  expect(document.body.textContent).toContain("排队核对 497 封");
  expect(document.body.textContent).toContain("核对阻塞 86 封");
  expect(document.body.textContent).toContain("正文+全部文件夹");
  expect(document.body.textContent).toContain("目标邮件编号已指向其他本地记录，请重新收取核对");

  await click("重试阻塞核对 (86)");
  expect(api.call).toHaveBeenCalledWith("rule_run_bulk_action", {
    action: "retry_blocked",
  });
  await click("重试服务器任务 (2)");
  expect(api.call).toHaveBeenCalledWith("retry_blocked_directory_operations");
});
