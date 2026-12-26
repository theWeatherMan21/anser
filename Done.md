# Weather Observatory — Done

> 已完成并提交验证的里程碑汇总（按时间倒序）。
> 未完成项见 [ToDo.md](ToDo.md)；项目目标见 [Goal.md](Goal.md)。

## 2026-12-26 · v0.2.2-fix3（确保已存在数据库启动时自动重排误拦规则任务）

- **启动自动恢复补齐**（`src-tauri/src/rule_runs.rs`、`src-tauri/src/store.rs`）：实库在线验证发现 `Store::new` 在 `PRAGMA user_version == SCHEMA_VERSION` 时会跳过 `rule_runs::initialize` 而走 `recover_after_restart`。现已提取 `rule_runs::requeue_false_positive_content_changed(db)` 并在 `recover_after_restart` 中调用，确保重启即自动重排当前配置下 `cursor=0` 的 `规则原件内容已变化，未执行后续动作` 误拦任务。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.2-fix2 → 0.2.2-fix3`。

## 2026-12-26 · v0.2.2-fix2（根治多收件人规则误拦、INBOX 优先调度、重复记录自愈与规则健康诊断面板）

- **根治 `规则原件内容已变化，未执行后续动作` 误拦**（`src-tauri/src/archive.rs`、`src-tauri/src/rule_runs.rs`）：
  - 实库核查 94/94 阻塞项均为多收件人邮件在企业邮 `HEADER.FIELDS`（`\r\n\t`）与 `BODY.PEEK[]`（`\r\n `）间的折叠换行差异所致。
  - `archive::raw_matches_expected` 在在线纯头邮件（`!saved_locally`）下改为按 `Message-ID` 与规范化邮箱集合（大小写无关、排序去重）校验；启动 `rule_runs::initialize` 时自动将当前配置下 `cursor=0` 的此类误拦项重新入队。
- **修复规则步骤归因与 `INBOX` 队列饥饿**（`src-tauri/src/store.rs`、`src-tauri/src/rule_runs.rs`）：
  - `apply_configured_rules_with_groups` 改为传入首个实际待核对/命中的规则偏移，避免命中 `Direct` 却误显示为第 1 条 `SOA`。
  - `rule_runs::start` 改为优先消费 `INBOX` 及最新邮件；`RuleRunView` 增加解码后的 `sourceFolder`。
- **并发同步重复记录移动自愈与批量重试**（`src-tauri/src/directory_operations.rs`、`src-tauri/src/lib.rs`）：
  - `submit_move_cleanup` 与 `complete_copy` 在目标 UID 已关联另一本地记录时校验相同 `Message-ID`，一致则自动合并收尾；新增 `retry_blocked_directory_operations`。
- **规则健康与阻塞原因诊断面板**（`src-tauri/src/rule_operations.rs`、`src/components/rules-panel.tsx`、`src/components/rule-runs.tsx`、`src/locales/{zh-CN,en}.json`）：
  - 新增 `rule_diagnostics` 命令（按索引统计真实总数、近 24h 完成数、当前运行步骤与目录、按错误原因归类并附涉及规则/目录），以及每条规则的近 24h 完成数、排队/阻塞计数、最近命中时间、内联顶部错误与“正文+全部文件夹”性能提示。
  - `RuleRunsPanel` 显示真实待处理/阻塞总数（不再误显 `100` 上限）并支持来源目录与完整错误提示；顶部诊断卡提供一键重试阻塞核对、重试服务器任务与忽略阻塞记录。
- **恢复 3 项既有测试完整性**（`src-tauri/src/store.rs`、`src-tauri/src/network.rs`）：
  - 恢复命中/执行规则时对本地已存档原件的完整性校验（不影响纯在线账户性能），并更新 `online_content_identity_can_match_headers_without_matching_the_full_body` 反映 `header_fields_matches` 省略冗余 `BODY.PEEK[HEADER]` 请求。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.2-fix1 → 0.2.2-fix2`。

## 2026-12-25 · v0.2.2-fix1（全面优化邮件移动与规则执行性能：复用 IMAP 会话、批量入队与本地事务合并）

- **服务器文件夹移动/复制复用 IMAP 会话与批量执行**（`src-tauri/src/directory_operations.rs`、`src-tauri/src/network.rs`）：
  - 移除 `directory_operations::start` 每次只执行 1 封邮件即 `break` 并重新握手 TLS/IMAP 登录的限制，改为按账号复用单条持久化 `CopySession`（单次批处理上限由 20 提升至 100 并按 `(folder, target)` 排序）。
  - 会话内缓存 `CAPABILITY` 与目标目录 `UIDVALIDITY`；对已本地完整保存的邮件，移动前改用 `BODY.PEEK[HEADER.FIELDS (...)]`（约 400 字节）校验来源邮件，避免重复整封下载。
  - 将逐封触发的 `directory-operations-updated` / `mail-updated` 节流为每 1.5 秒及批末刷新一次，消除大量 UI 列表重查风暴。
- **手动拖动与批量操作单事务合并**（`src-tauri/src/directory_operations.rs`、`src-tauri/src/conversation.rs`、`src-tauri/src/lib.rs`、`src/App.tsx`）：
  - 新增 `queue_server_transfer_batch` 与 `update_mails_batch` 命令：批量拖动/右键移动到服务器文件夹、本地文件夹、废纸篓、标星或已读时，由原先 `N` 次串行 IPC + SQLite 事务合并为单次事务提交，并并行解析或直接复用当前服务器文件夹来源。
- **规则引擎热路径优化**（`src-tauri/src/rules.rs`、`src-tauri/src/store.rs`）：
  - 新增 `rules::uses_body`，仅当启用规则包含正文条件时才从磁盘读取原始邮件正文；`run_rules` / `run_single_rule` 预加载并复用 `ContactGroupMap`，减少重复查询与磁盘 I/O。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.2 → 0.2.2-fix1`。

## 2026-12-25 · v0.2.2（全面对齐 Apple Mail 交互细节：拖动邮件、直接多选、触控板滑动、右键移动/复制、键盘翻页与分栏复位）

- **邮件拖动到侧边栏（支持单封与多选批量）**（`src/lib/mail-drag.ts`、`src/App.tsx`、`src/components/mail-list-row.tsx`、`src/components/remote-folder-list.tsx`、`src/index.css`）：
  - 直接从邮件列表拖动单封或已多选邮件到侧边栏任意目标，带 macOS 毛玻璃悬浮预览胶囊与目标高亮框：
    - 拖到**同账号服务器文件夹**：默认移动（`queue_server_move`），拖动中按住 **`⌥ Option`** 实时切换为**复制**（绿色 `+` 提示、`queue_server_copy`）；跨账号或不可选目录自动拒绝。
    - 拖到**本地文件夹**（保存在这台设备）：直接本地归类；拖到**全部存档**：加入完整本地保存队列；拖到**星标邮件**：批量标星；拖到**废纸篓**：移入废纸篓；拖到**标签**：批量打标签。
    - 拖动悬停在已折叠的账号头或父文件夹上约 0.5 秒自动展开；按 `Esc` 可随时取消拖动。
- **Apple Mail 列表多选、双击与键盘交互**（`src/App.tsx`、`src/components/mail-list-row.tsx`、`src/components/shortcuts-dialog.tsx`）：
  - 支持 **`⌘+点击`** 点选/取消多选、**`⇧+点击`** 连续范围多选、**`⇧+↑ / ⇧+↓`** 键盘连续扩展多选、**`⌘A`** 全选当前列表（阅读区焦点仍保留正文全选）、**`Esc`** 一键取消多选。
  - 未选中邮件时按 `↓` 自动选中第一封，方向键切换自动将当前行滚动到视口内；阅读时支持 **`Space` / `⇧+Space`** 正文向下/向上翻页；**双击邮件行**快速切换专注全宽阅读。
- **macOS 触控板双指左右滑动快捷操作**（`src/components/mail-list-row.tsx`、`src/index.css`）：
  - 邮件行支持双指右滑切换已读/未读（蓝色提示）、双指左滑移到废纸篓/恢复（红色提示），带防误触与单次手势冷却保护。
- **右键菜单与分栏细节补齐**（`src/components/mail-list-row.tsx`、`src/components/resizable-layout.tsx`）：
  - 邮件右键菜单新增 **「移动到服务器文件夹 →」** 与 **「复制到服务器文件夹 →」** 子菜单；在多选行上右键自动对全部已选邮件生效并标注数量。
  - 双击侧边栏或列表分栏分隔线自动复位默认宽度。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh feature`：`0.2.1-fix4 → 0.2.2`。

## 2026-12-25 · v0.2.1-fix4（解决同目录重复 UID 误拦规则正文核对、清理陈旧阻塞任务与刷新风暴，并支持执行记录原地重试任务）

- **只读规则正文核对允许同目录多 UID**（`src-tauri/src/archive_jobs.rs`、`src-tauri/src/rule_runs.rs`）：
  - 根因：实库中存在 917 条因阿里云企业邮同目录重复 UID 导致的 `rule_runs` 阻塞（「来源文件夹包含多个邮件编号，需核对后再保存，不会猜测原件」）。仅读取 `BODY.PEEK[]` 进行规则条件匹配已有原件哈希校验，无需强制单 UID；严格单 UID 仅保留给真实归档与服务器移动。
  - 修复：拆分 `archive_jobs::proof_for_read` 供规则检查使用，`read_plan` 优先挑选单 UID 目录；同时 `rule_run_bulk_action("retry_blocked")` 自动清理旧配置遗留的阻塞项并唤醒后台 worker；后台 `rule_runs` 仅在确实应用了动作或出错时才发送 `mail-updated`，消除每 2 秒一次的无效列表刷新风暴。
- **执行记录支持原地「继续重试」阻塞服务器任务**（`src/components/rule-executions.tsx`、`src/components/rules-panel.tsx`、`src/locales/{zh-CN,en}.json`）：
  - 针对 TLS 瞬断导致的 `cleanup_blocked` / `cleanup_uncertain` / `confirmed` / `blocked` 任务，在规则执行记录行内直接提供 **「继续重试」**（自动调用 `retry` 或 `continue_move` / `verify`）。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.1-fix3 → 0.2.1-fix4`。

## 2026-12-25 · v0.2.1-fix3（修复会话列表正文预览不随最新一封回复自动刷新的问题）

- **后端会话列表统一取最新非草稿回信的预览**（`src-tauri/src/paging.rs`、`src-tauri/src/store.rs`、`src-tauri/src/lib.rs`）：
  - 根因：在按文件夹筛选（如 `INBOX`）或排除已发送时，会话代表行取自当前目录内的旧邮件；当同一会话在 `Jevon 组` / `Sent` 等目录已有更新回复时，列表虽显示最新总封数且点开直达最新回信，但左侧正文预览仍停留在旧邮件。
  - 修复：新增走 `cm_root_instant` 索引的 `apply_latest_conversation_previews`，在 `mail_page_conversations_fast` 与回退 `mail_page` 中统一用最新非草稿回信的可读预览回填；`mail-previews-updated` 事件附带 `conversationId` 与 `force: true`（仅当该邮件为所在会话最新非草稿回信时）。
- **前端预览热更新支持跨目录强制覆盖且按会话轮次区分缓存**（`src/App.tsx`、`src/components/conversation-reader.tsx`）：
  - `ConversationReader` 在 `mail_conversation`、`mail_details_batch` 与 `reloadTurn` 返回时，同步把最新一封回信的预览以 `force: true` 推回列表代表行（即使新回复比旧邮件更短，如 `"OK confirmed!"` 也能立即刷新）。
  - `recoveredPreviewsRef` 改为按 `${id}\0${conversationCount}` 键控，防止新回信到达后旧轮次缓存反向覆盖。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.1-fix2 → 0.2.1-fix3`。

## 2026-12-25 · v0.2.1-fix2（修复在线邮件头哈希误报「规则原件内容已变化」并补充规则任务批量操作）

- **兼容在线 `HEADER.FIELDS` 邮件头的原件校验**（`src-tauri/src/archive.rs`、`src-tauri/src/rule_runs.rs`、`src-tauri/src/archive_jobs.rs`、`src-tauri/src/network.rs`）：
  - 根因：仅收头在线邮件按 `HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)` 子集计算 `mail.hash`，后续规则检查与补存任务下载完整 RFC822 原件后仅比对完整原文与完整头哈希，导致包含 `Received:` / `DKIM-Signature:` 的邮件必然误报「规则原件内容已变化，未执行后续动作」。
  - 修复：新增共享校验 `archive::header_fields_matches` 与 `archive::raw_matches_expected`（支持完整原文、完整头、精确 `HEADER.FIELDS` 子集以及未本地保存邮件的核心信封一致性回退），本地已保存邮件仍严格要求完整 SHA-256 一致。
- **规则处理任务支持批量操作**（`src-tauri/src/rule_runs.rs`、`src-tauri/src/lib.rs`、`src/components/rule-runs.tsx`、`src/lib/api.ts`、`src/locales/{zh-CN,en}.json`）：
  - 新增 `rule_run_bulk_action`（`retry_blocked` / `cancel_all`），界面提供 **「重试全部阻塞」** 与带确认的 **「取消全部待处理」**。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.1-fix1 → 0.2.1-fix2`。

## 2026-12-25 · v0.2.1-fix1（修复老库升级后 `no such table: rule_local_history` 报错）

- **自动补齐规则本地执行记录表与索引**（`src-tauri/src/rule_operations.rs`、`src-tauri/src/store.rs`）：
  - 根因：`rule_operations::initialize` 仅在 `schema_version < SCHEMA_VERSION` 时运行；未升 `SCHEMA_VERSION` 导致已存在的老库缺少 `rule_local_history` 表与 `rule_execution_rule_recent` 索引。
  - 修复：新增幂等 `ensure_history_tables(db)`（启动快速校验 `sqlite_schema` 与 `pragma_index_list`，缺失即补齐），在 `Store::new` 启动路径、`rule_operations::initialize` 以及 `record_local_rule_execution_in` / `rule_history` / `rule_history_summary` 中调用，并补充重启自愈单元测试。
  - 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.1 → 0.2.1-fix1`。

## 2026-12-25 · v0.2.1（群发组同步至通讯录、规则支持分组条件与「全部文件夹」来源、执行记录操作优化）

- **群发收件组自动同步到通讯录并支持手动管理分组**（`src-tauri/src/models.rs`、`src-tauri/src/productivity.rs`、`src-tauri/src/lib.rs`、`src/components/contacts-panel.tsx`、`src/components/bulk-compose-panel.tsx`、`src/App.tsx`、`src/lib/api.ts`、`src/index.css`）：
  - 新增 `ContactGroup`（存储于现有 `preferences['contact-groups']`，不升 `SCHEMA_VERSION`），保存群发预设时自动将各收件组同步至通讯录（独立于全局抄送，按 `bulk:<presetId>:<groupId>` 去重；手动新建或编辑过的分组自动转为 `manual` 受保护不被覆盖）。
  - 群发邮件工具栏新增 **「同步到通讯录」**（可即时同步当前未保存的收件组）。
  - 通讯录新增 **「分组」** 标签页：支持同步群发组、新建/编辑/删除分组、搜索成员、以及一键 **「写信给该组」**。
- **过滤规则支持通讯录分组匹配与「全部文件夹」来源**（`src-tauri/src/rules.rs`、`src-tauri/src/rule_operations.rs`、`src-tauri/src/store.rs`、`src-tauri/src/rule_runs.rs`、`src/lib/rule-match.ts`、`src/components/rule-server-folders.tsx`、`src/components/rules-panel.tsx`）：
  - 发件人 / 收件人 / 抄送 / 收件人或抄送条件新增 **「属于通讯录分组」**（`inGroup`）与 **「不属于通讯录分组」**（`notInGroup`）；下拉框显示组名与人数，规则卡片与实时摘要直接展示分组名，缺失或空分组安全返回不匹配（避免误伤全部邮件）。
  - 服务器移动/复制规则的来源文件夹新增 **「全部文件夹」**（`*`）：自动匹配账号内所有非系统文件夹，排除目标文件夹及已发送/草稿/废纸篓/垃圾邮件；若同一封邮件同时存在于多个来源文件夹则安全阻塞等待核对。执行记录准确显示解析后的真实来源文件夹。
- **重构规则执行记录操作语义并补齐忽略/取消/打开邮件选项**（`src-tauri/src/rule_operations.rs`、`src-tauri/src/lib.rs`、`src/components/rule-executions.tsx`、`src/components/rules-panel.tsx`、`src/lib/api.ts`、`src/locales/{zh-CN,en}.json`）：
  - 原「重新检查并入队」改为直观的 **「重试执行」** 并补充悬停说明 Tooltip。
  - 新增 `dismiss_rule_execution` 与 `dismiss_blocked_rule_executions(rule_id?)` 后端命令：未入队的阻塞记录支持 **「忽略」** 与工具栏 **「忽略全部阻塞（N）」**（安全标记为 `cancelled` /「已手动忽略」，清除红色待处理徽标且后续扫描不再重复报错）。
  - 待提交的服务器任务新增 **「取消任务」**（调用 `directory_operation_action(..., "cancel")`）；阻塞记录也提供 **「查看任务」** 与 **「打开邮件」** 快捷入口。
  - 修复 `RuleExecutions` 中 `<Collapsible asChild>` 包裹多个子节点导致的 Slot 异常。
- 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh feature`：`0.2.0-fix2 → 0.2.1`。

## 2026-12-25 · v0.2.0-fix1（修复过滤规则编辑弹窗底部按钮被滚动区遮盖）

- **修复「编辑过滤规则」弹窗遮盖**（`src/components/rules-panel.tsx`、`src/index.css`）：
  - 根因：`<ScrollArea>` 缺少 `display: flex; flex-direction: column; overflow: hidden` 与视口 `flex: 1 1 auto; min-height: 0`，导致在 `max-h-[90vh]` 弹窗内 WKWebView 允许内容溢出并覆盖在 `<DialogFooter>` 上（同时 `.rule-form` 的 `gap: 15px` 额外挤占了底部间距）。
  - 修复：为 `<ScrollArea>` 增加 `.rule-form-scroll` 约束、`.rule-form` 设 `gap: 0`、`<DialogFooter>` 增加 `relative z-10 bg-card` 不透明固定置底，并适度收紧分组内边距。
  - 按全局 ONLYOFFICE 版本规范执行 `./scripts/bump-version.sh fix`：`0.2.0 → 0.2.0-fix1`。

## 2026-12-25 · v0.2.0（全局 ONLYOFFICE 版本号规范 + 过滤规则性能百倍提速与规则绑定执行流）

- **版本号规范升级为全局 Universal Rule 并同步 `0.2.0`**（`~/.gemini/config/rules/versioning.md`、`VERSION`、`scripts/bump-version.sh`、`AGENTS.md`、`package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`）：
  - 在全局规则目录 `~/.gemini/config/rules/versioning.md` 固化 ONLYOFFICE 十进制进位 + `-fixN` 版本推进规则（`feature`: `+0.0.1` 清空 `-fixN`；`fix`: 累加 `-fixN`）。
  - 本项目建立单一真源 `VERSION`（`0.2.0`）与 `scripts/bump-version.sh`（8/8 边界用例自测通过），一键同步 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`。
- **根治过滤规则保存/优先级调整/运行与任务查询 4 处全表扫描瓶颈**（`src-tauri/src/store.rs`、`src-tauri/src/rule_runs.rs`、`src-tauri/src/directory_operations.rs`，不升 `SCHEMA_VERSION`）：
  - `save_rules` 将 `status NOT IN ('completed','cancelled')` 改为 `IN ('queued','running','paused','blocked')` 命中 `rule_runs_pending` 索引（实库 **`9,038ms → 0.44ms`**，20,000× 提速），并跳过空 `cancel_in`。
  - `rule_runs()` 改为按 6 种状态 `UNION ALL` 分段命中 `rule_runs_pending` 索引（实库 **`11,341ms → 14.39ms`**，788× 提速）。
  - `rule_blocks_directory` 与 `directory_operations` 子查询补齐 `r.mail_id=?`，走唯一索引单行定位，消除 33.4 万行全扫。
  - 新增 `scoped_rule_candidates`（远端规则按 `sources_account_folder` 索引收敛，如 INBOX 从 355,633 封缩至 4,203 封；账号规则走 `search_documents`）并支持 `run_single_rule` 单条规则独立运行。
- **执行记录统一并直接绑定到每条规则卡片，明确每封邮件动向**（`src-tauri/src/rule_operations.rs`、`src-tauri/src/lib.rs`、`src/components/rule-executions.tsx`、`src/components/rules-panel.tsx`、`src/components/rule-runs.tsx`、`src/App.tsx`、`src/index.css`、`src/locales/{zh-CN,en}.json`）：
  - 新增 `rule_local_history` 表记录本地规则动作，`RuleExecution` 补齐 `ruleId`/`mailId`/`sender`；新增 `rule_history` 与 `rule_history_summary` 命令合并服务器与本地执行轨迹。
  - 每条规则卡片内直接显示命中统计徽标（如「命中 N 封 · M 完成」「K 需处理」），一键展开该规则专属执行时间线，清晰展示 `动作：来源目录 → 目标目录`、发件人、状态与失败原因，点击邮件主题直达阅读器。
  - 规则卡片新增「立即执行此规则」「复制规则」「移至顶部」及手柄拖拽排序；编辑弹窗新增实时自然语言摘要、快速模板、三段式分组、切服务器动作默认选中 `INBOX` 与单可用账号，预览上限从 3 条扩至 20 条。

## 2026-12-25 · Batch 23（群发邮件工作台：Excel 多单元格分组识别、预设持久化与逐组发送）

- **Rust 预设持久化与静默批量发送通知**（`src-tauri/src/models.rs`、`src-tauri/src/productivity.rs`、`src-tauri/src/lib.rs`）：
  - 新增 `BulkRecipientGroup` / `BulkSendPreset` 结构与 `get_bulk_send_presets` / `save_bulk_send_presets` 命令，存入现有 `preferences` 表（`bulk-send-presets`，不升 `SCHEMA_VERSION`），校验非空 ID/名称并保证最多一个默认预设。
  - `send_mail` 新增可选 `suppress_notification: Option<bool>` 参数，群发时抑制每封独立系统通知，仅在整批结束时汇总提示。
- **Excel 多单元格解析引擎**（`src/lib/bulk-recipients.ts`）：
  - 优先解析剪贴板 HTML `<table>`（保留 `<br>`/`<p>`/`<div>` 换行），回退 RFC-4180 TSV（完整支持 Excel 双引号多行单元格与转义引号）。
  - 默认「每个含邮箱的单元格 = 一组收件人」，支持分号、中英文逗号、空格、斜杠及 `Name <email>` 混排并按邮箱去重；若检测到标准两列「组名 | 邮箱」，自动跳过表头并提取组名。
  - 支持全局抄送与本组抄送合并去重（自动剔除已在收件人中的地址）及可选 `{{组名}}` / `{{group}}` 占位符替换。
- **群发邮件工作台**（`src/components/bulk-compose-panel.tsx`、`src/App.tsx`、`src/index.css`、`src/locales/{zh-CN,en}.json`）：
  - 主导航新增「群发邮件」入口；左侧集中管理预设（选择、快速更新、另存为、设为默认自动加载、删除）、Excel 粘贴区（追加/替换/手动识别）及编号卡片式收件组列表（行内 `<RecipientInput />` 自动补全编辑、搜索筛选、新增/删除/清空、实时发送状态）。
  - 右侧共用完整邮件编辑区（发件人、可展开全局抄送、主题、`RichEditor` 富文本/纯文本/Markdown/HTML 源码、AI 正文翻译、附件、签名开关、发送间隔 `0.5s/1.5s/3s`）。
  - 逐组独立发送（独立 `id`）、实时进度条、支持「停止剩余」与一键「重发失败的 X 组」。

## 2026-12-25 · Batch 22.1（修复历史会话折叠按钮无响应与同步进度条右溢出）

- **历史会话展开按钮改为原生 `<details>`/`<summary>` 纯 CSS 切换**（`src/lib/mail-quote-fold.ts`、`src/components/mail-content.tsx`、`src/lib/mail-html.ts`、`src/lib/mail-translation.ts`）：
  - 根因：HTML 邮件正文运行在禁用脚本的 `<iframe sandbox="allow-same-origin allow-top-navigation-by-user-activation">` 内，macOS WKWebView 会静默拦截其中所有 JS DOM 事件监听（原 `<button>` 的 `click` 监听永远不会触发）；同时补充了对包裹孤立分隔线的向上提升及「末尾仅剩裸分隔线无实质历史正文」不渲染按钮的保护。
  - 修复：改为浏览器原生 `<details>`/`<summary>` + 纯 CSS `[open]` 状态切换与双语标签显隐（无需 iframe 内 JS 事件）；父窗口 `MutationObserver` 监听 `open` 属性变化并同步 `aria-expanded`/深色模式重绘/iframe 高度自适应；深色模式重写跳过折叠按钮，AI 翻译跳过按钮文案且在 `latestReplyOnly` 下跳过已折叠历史段。
- **修复同步进度条溢出卡片右圆角与扫描中提前满条**（`src/index.css`、`src/App.tsx`）：
  - `.sync-overlay` 补齐 `grid-template-columns: minmax(0, 1fr)` / `min-width: 0` / `overflow: hidden`，`.sync-overlay-track`、`.sync-overlay-text`、`.sync-overlay-title`、`.sync-overlay-totals`、`.sidebar-activity` 补齐收缩与裁剪约束。
  - 同步仍在进行中（`active=true`）且 `all_local_total >= all_server_total` 时改用文件夹进度并封顶 `99%`，全部完成后再显示 `100%`。

## 2026-12-25 · Batch 22（整账户同步进度统计、默认全账户搜索+点夹收窄、写信浮窗位置记忆、未读切换与全栈性能大优化）

- **同步提示窗显示整账户「已同步 / IMAP 服务器总量」且计数不换行**（`src-tauri/src/network.rs`、`src-tauri/src/store.rs`、`src-tauri/src/lib.rs`、`src/App.tsx`、`src/index.css`）：
  - 根因：空 IMAP 文件夹（如草稿箱/`Notes`）在 `EXISTS=0` 早退时未写入 `server-total:<acc>:<folder>=0`，导致 `totals_pending` 常驻为真，界面退回单文件夹数；且 `sync_progress_totals` 每 5 秒全扫 38.9 万行 `sources`（`318.8ms`）。
  - 修复：空夹写入 `server-total=0`；`SyncProgress` 携带 `account_id` 并按当前同步账号计算整账户总量（同时在 `increment_folder_local` 实时累加 `all_local_total`）；新增 `sync_totals_cache` 按 `(query_revision, account_id, server_totals_fp)` 缓存（**318.8ms → <0.01ms**），既有更新零滞后又免去重复扫描；`src/App.tsx` 优先显示整账户总量且保留顶部当前文件夹名，`.sync-overlay-text > span:last-child` 加 `white-space: nowrap` 避免 `12 / 13` 折行。
- **默认全账户搜索 + 输入后点击文件夹收窄为精准夹内搜索**（`src/App.tsx`）：
  - 输入新搜索词时自动切换至全账户范围（保留 `accountId`，清空原 `remoteFolder`/`folder`/`tag`/`unreadOnly`）；修改已有搜索词时保留当前范围。
  - 点击侧栏任意文件夹/视图时若搜索框非空，保留搜索词并携带至目标文件夹精准筛选。
- **写信浮窗记忆上次位置与尺寸**（`src/lib/compose-window.ts`、`src/components/compose-dialog.tsx`）：
  - `localStorage` 持久化字段扩展为 `{ width, height, x, y }`，移动与缩放结束均自动落盘，重新打开按视口限幅恢复上次位置与尺寸，不再重置居中。
- **未读切换 `10.7s → <5ms` 与全栈性能全面提速（不升 `SCHEMA_VERSION`）**（`src-tauri/src/search.rs`、`src-tauri/src/store.rs`、`src-tauri/src/local_folders.rs`、`src-tauri/src/paging.rs`）：
  - 新增轻量部分覆盖索引 `search_starred_active`（`WHERE starred=1 AND trashed=0`）与 `search_trashed_time`（`WHERE trashed=1`），并在启动延迟索引检测中补齐。
  - `local_folders::merged_names` 将 `!= '全部存档'` 改为 `< '全部存档' UNION > '全部存档'`，实库 **`550ms` → `0.06ms`（9,000× 提速）**。
  - 新增 `is_selective_filter_scope` 与 `conv_filtered_reps_and_total`：未读/星标/废纸篓/本地存档/已发送视图直接走部分索引（跳过 35.8 万行 `message_listing` 关联与 `CASE ?4` 全扫）并在 `<= 20,000` 候选时一次遍历同步算出精确总数（实库未读 847 行 **`10,749ms → 3.4ms`**）；`conv_aggregate` 与 `compute_conv_total` 同步去除无标签时的 `message_listing` 关联。
  - `body_coverage` 新增 `all - sent` 减法快路径（`exclude_sent=true` 实库 **`391–2,113ms → 21.1ms`**），并使用 `IN (...)` 避免触发 SQLite 500 项 `UNION` 上限。
  - `search_units_ex` 新增自适应夹优先检索（`<= 25,000` 封的文件夹先取夹内成员再与 FTS 交集，实库 `The Great Baltic` 搜 `booking` **`480ms → 17.8ms`**、搜 `winpax` **`1,946ms → 216.7ms`**）。
- **验证通过（零警告、零失败）**：
  - Rust：`cargo check --all-targets` **0 警告**；`paging::tests` **38/38**（7 ignored，含筛选视图、减法覆盖率与夹优先搜索新测试）、`store::progress_count_tests` **22/22**（含单账户缓存新测试）、`mcp_stdio` **1/1**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,417 键）、`tsc -b` 0 错误；`compose-dialog.test.tsx` **20/20**（含位置与尺寸记忆）、`preview-backfill.test.tsx` **1/1**、`App.test.tsx` **105/105**（含全账户搜索与点夹收窄）。

## 2026-12-25 · Batch 21.4（Apple Mail 紧凑写信头部与单行可折叠格式工具栏）

- **对标 Apple Mail 紧凑重构收/发/抄写信头部**（`src/components/compose-dialog.tsx`、`src/components/recipient-input.tsx`、`src/index.css`）：
  - 修复窄窗下 `.recipient-token-input` 的 `min-width: 72px` 强制换行到胶囊下方形成空白第二行的问题（新增 `has-chips`/`has-draft` 类，失焦无草稿时收拢输入框，单行高度从 ~65px 降至 ~31px）。
  - 将原耦合的 `extra` 拆分为独立的 `showCc` / `showBcc`，全部回复含抄送但无密送时不再强行撑开空白「密送」行。
  - 行序调整为 Apple Mail 同款：**收件人 → 抄送 → (密送) → 主题 → 发件人**，并全面收紧 `.compose-row` / 标题栏 / 底部按钮区间距（`padding: 4px 16px`、字号 `13px`、胶囊高 `21px`）。
- **富文本格式工具栏改为单行紧凑 + 可折叠副栏**（`src/components/rich-toolbar.tsx`、`src/components/rich-editor.tsx`、`src/components/compose-dialog.tsx`、`src/locales/{zh-CN,en}.json`、`src/index.css`）：
  - 主工具栏（`.format-toolbar-primary`）严格单行 `34px`（原 7 行 ~220px），常驻高频项：**字体、字号(-/+)、B/I/U/S、文字颜色**，右侧紧跟显式的 **展开/收起按钮（`▾`/`▴`，记忆状态至 `localStorage`）** 与紧凑功能区。
  - 将原横向占用 ~230px 的 `简体中文 → English` 两个下拉框收进小巧语言徽标 Popover（如 `简→EN`），保留一键翻译按钮与全部语种选择。
  - 段落类型、高亮、对齐、列表、缩进、引用、链接、表格、图片、分割线、清除格式、撤销/重做、更多、查找等低频项收纳在 `.format-toolbar-secondary`，在 `ComposeDialog` 中默认折叠，一键展开/收起。
- **验证通过**：`check-ui.mjs`、`check-i18n.mjs`（2,417 对双语 key）、`tsc -b` 0 错误；`compose-dialog.test.tsx` **19/19**、`rich-toolbar.test.tsx` **4/4**、`recipient-input.test.tsx` **4/4**、`batch3-actions.test.tsx` **3/3**。

## 2026-12-25 · Batch 21.3（根治远端目录重命名导致 `EXAMINE failed` + 修复搜索/全局列表 `474ms` `outbox` 慢查询）

- **根治打开在线邮件报 `No Response: EXAMINE failed`**（`src-tauri/src/remote.rs`、`src-tauri/src/network.rs`、`src-tauri/src/lib.rs`）：
  - **实库根因**：服务端将文件夹 `Poland` 重命名为 `The Great Baltic` 后，`save_remote_folders` 移除了 `remote_folders` 中的 `Poland`，但 `sources` 中仍残留 **3,698 条 `active=1` 的旧 `Poland` 来源**（全部能在 `The Great Baltic` 精确匹配到相同 `remote_id` `108:xxxx` 与 `messageId`，其中 0 条为 `saved_locally=1` 归档）。搜索 `B26420` 命中旧 `Poland` 记录后，读信直接发 `EXAMINE "Poland"` 失败。
  - **多源优先级与自动兜底**：新增 `Store::sources_for_mail`（优先当前仍存在于 `remote_folders` 的活目录、再优先真实 `UIDVALIDITY:UID` 来源、最后 `INBOX`）与 `Store::fallback_remote_sources`（按同账号 `remote_id` 及 `messageId` 查找活目录候选）；`network::read_remote` 自动依次尝试所有直连与兜底来源（仍严格校验 `header_message_id` 防错信），失败时给出清晰中文提示。
  - **已移除远端目录安全清理（不升 `SCHEMA_VERSION`，绝不删本地归档）**：`save_remote_folders` 仅在非空目录清单下自动调用 `cleanup_removed_folder_sources` 停用被移除目录的旧来源（复用 `reconcile_folder`，仅清理无其他活跃来源且 `saved_locally=0` 的孤立元数据）；新增一次性后台启动任务 `cleanup_stale_unlisted_sources_once` 自动愈合历史残留（如 3,698 条 `Poland` 过期记录）。
- **修复 `outbox` 查询退化为全扫 39.3 万行 `sources_active`（`474ms` → `5.9ms`）**（`src-tauri/src/paging.rs`）：
  - 新增 `outbox_sent_mail_ids`：改由 `sources(account_id, folder, remote_id)` 主键逐条精准查找已发 `outbox` 记录并关联 `message_listing` 校验 `$.sourceFolder='Sent'`（兼容新建入库触发器时序与 `sent_mail_predicate` 口径），在 `resolve_role_predicates` 与 `try_simple_global_conv_flags` 中同时启用。
- **验证通过（零警告、零失败）**：
  - Rust：`cargo check --all-targets` **0 警告**；`paging::tests` **36/36 通过（7 ignored）**；`remote::folder_tests` **7/7 通过**（含多源排序、重命名兜底、空目录不误删与启动清理 3 项新测试）；`mcp_stdio` **1/1 通过**。
  - 实库复测：`outbox` 已发查询 **474.12ms → 5.90ms**（**80× 提速**）。

## 2026-12-25 · Batch 21.2（根治写信浮窗无法缩放、`Alt+W`/`Cmd+W` 关整窗、以及搜索与切夹秒级卡顿）

- **根治写信浮窗无法拖拉缩放与 iframe 吞事件**（`src/components/ui/dialog.tsx`、`src/components/compose-dialog.tsx`、`src/lib/compose-window.ts`、`src/index.css`）：
  - `DialogContent` 新增 `floating` 模式：浮窗态彻底移除居中模态类（`top-[50%] left-[50%] translate-x-[-50%] translate-y-[-50%] max-w-[calc(100%-2rem)] sm:max-w-lg zoom-in-98`），避免 Tailwind v4 / LightningCSS 剥离 `translate: none !important` 后覆盖浮窗坐标或宽度；`.compose-workspace` 的 `top`/`height` 仅作用于非浮窗态。
  - 新增 `beginWindowDrag`：`setPointerCapture` + `body.compose-window-dragging` 临时禁用所有 `<iframe>` 指针事件 + 全屏透明 `.compose-drag-shield`，彻底防止后方邮件正文 iframe 或内嵌引用 iframe 抢走 `pointermove`/`pointerup`；拖动手柄扩大至边 `10px` / 角 `18px×18px` 并补齐右下角握柄提示与 `pointercancel`/`blur` 清理。
  - 修复 `resizeComposeRect` 右/下边拖到视口边缘时反向推走左上角坐标的问题；新增 `resizeCursor` 保持拖动期光标稳定。
- **根治 `Alt+W` / `Cmd+W` 关闭整个 App 窗口**（`src-tauri/src/lib.rs`、`src/lib/mail-shortcuts.ts`、`src/components/compose-dialog.tsx`）：
  - macOS 原先使用 `Menu::default`，内置 `PredefinedMenuItem::close_window`（`Cmd+W`）会在 WebView JS 之前直接走 AppKit `performClose:` 隐藏主窗口（外接键盘/键位映射下物理 `Alt+W` 亦常触发 `Cmd+W`）。
  - 改为自定义 macOS 菜单栏（移除 `PredefinedMenuItem::close_window`，保留标准 App/文件/编辑/显示/窗口菜单项），新增 `AppState.compose_open` 状态、`set_compose_open` 命令与 `menu-close-window` 分发：写信浮窗打开时只向前端发送 `compose-close-requested`（弹出保存草稿询问/直接关闭浮窗），外部独立窗口聚焦时只关闭该独立窗口，其余情况保持隐藏主窗口原行为。
  - `composeShortcut` 同步支持 `Alt+W` 与 `Cmd+W`/`Ctrl+W`，并在 capture 阶段监听拦截（防止浮窗关闭快捷键冒泡或穿透至窗口层）。
- **搜索与切夹性能 55×–5,000× 提速（不升 `SCHEMA_VERSION`）**（`src-tauri/src/paging.rs`）：
  - 实库（358,586 封邮件、1 条置顶）与 `logs/anser.log` 定位到三大元凶：
    1. `apply_pin_order_for_conversations` / `apply_pin_order_for_messages` 在每次切夹与搜索时都调用全库 `units_ex`（`searching=false`），无谓地对 35.8 万行做 `ROW_NUMBER()`（单次 **4,524ms–10,740ms**，且搜词时错误置顶了不匹配邮件）。改为在 CTE 内直接限定 `cm.root IN (...)` / `d.mail_id IN (...)` 并遵守当前搜索词，实库降至 **0.90ms（5,000× 提速）**。
    2. `body_coverage` 每次搜索都关联 6 GB `message_listing` 做逐行 `json_extract`（**1,785ms**），且缓存键含 `search` 导致换词必穿透。改为直扫 `search_documents` 覆盖索引 `search_listing_meta`（实库降至 **32ms**，**55× 提速**），并用剔除 `search`/`search_field` 的 `coverage_scope` 作为缓存键（同范围换词命中缓存 **<0.01ms**）。
    3. 新增 `resolve_role_predicates` 在 Rust 侧预解析 `sent`/`drafts` 文件夹与少量 `outbox`/回退邮件 ID（超 500 或存在隔离夹时自动回退 CTE），避免 broad 搜索（如 `booking`、`winpax`）逐行执行 `json_each` 与 `outbox` 关联；提取 `append_scalar_filter_conds` 统一筛选口径。
- **验证通过（零警告、零失败）**：
  - Rust：`cargo check --all-targets` **0 警告**；`cargo test --lib` **654/654 通过（0 失败，12 ignored）**（含新增 `pinned_items_promote_only_when_matching_active_search` 与 `body_coverage_matches_scopes_and_reuses_cache_across_keywords`）；`mcp_stdio` **1/1 通过**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,414 对双语 key）、`tsc -b` 0 错误；`compose-dialog.test.tsx` **18/18**、`mail-shortcuts.test.ts` **3/3**、`App.test.tsx` **104/104**。
  - 实库只读复测：`pin_order` **4,523.8ms → 0.90ms**、`body_coverage` **1,785.8ms → 32.0ms**、`search 'WPSE26124353'` **17,468ms → 25.9ms**、`search 'Dominika'` **5.2ms**、`search 'booking'` **875ms → 599.5ms**。

## 2026-12-25 · Batch 21.1（修复写信浮窗偏移出屏、无法横向缩放、重复公司名胶囊与未编辑草稿提示）

- **修复写信浮窗偏移到左上角屏幕外及无法横向拖拉缩放**（`src/components/compose-dialog.tsx`、`src/index.css`、`src/lib/compose-window.ts`）：
  - 根因一：Tailwind v4 的 `translate-x-[-50%] translate-y-[-50%]` 编译为独立 CSS 属性 `translate: -50% -50%`，仅设置 `transform: none` 无法覆盖，导致按 `(x, y)` 定位的浮窗又被向左上方多偏移半个宽高，顶部与左侧被裁出屏幕。现为浮窗态增加 `.compose-floating` 并显式设置 `translate: none !important; transform: none !important;`，且 `MIN_TOP = 40px` 避免触碰 macOS 红绿灯标题栏。
  - 根因二：旧 `.compose-workspace` 的 `width: calc(100vw - 64px) !important` 优先级高于内联 `style.width`，导致默认宽度拉满整屏且左右边框拖动缩放失效。现限定仅非浮窗态生效，浮窗态可自由 8 向调整尺寸并持久化。
- **修复同公司多名收件人显示名重复与多行溢出**（`src/components/recipient-input.tsx`、`src/index.css`）：
  - 同一栏内多个收件人显示名完全相同时（如多位同事头里都写 `WINPAX GLOBAL LOGISTICS CO. LTD`），自动改以各自邮箱展示（悬停仍显示完整姓名与邮箱）；`.recipient-input` 增加 `max-height: 92px; overflow-y: auto` 防止全部回复大量收件人挤占正文编辑区。
- **修复未编辑回信窗口底部常驻「正在保存草稿…」**（`src/components/compose-dialog.tsx`）：仅在真正触发自动保存时展示保存中状态。
- **验证通过**：`check-ui.mjs`、`check-i18n.mjs`、`tsc -b`、`compose-dialog.test.tsx` **17/17**、`compose-forward-files.test.tsx` **6/6**、`recipient-input.test.tsx` **4/4**。

## 2026-12-24 · Batch 21（Apple Mail 地址胶囊、自由缩放无遮罩写信窗口与 `Alt+W` 草稿询问、单封历史折叠、35.8 万封搜索提速与往来通讯录自动收录）

- **收件人 / 抄送 / 密送 Apple Mail 式蓝底地址胶囊**（`src/components/recipient-input.tsx`、`src/index.css`、`src/components/recipient-input.test.tsx`）：
  - 输入、粘贴或选择邮箱后自动识别并渲染为 Apple Mail 同款浅蓝胶囊（`Name ⌄` / `email ⌄`，自动补全已知联系人姓名），支持点击选中（蓝底白字）、双击行内编辑、两次 `Backspace` 选中并删除、`⌘C` 复制、以及跨收件人/抄送/密送拖拽移动。
  - 点击胶囊下拉箭头 `⌄` 或右键弹出操作菜单：显示完整姓名与邮箱、复制地址、编辑地址、添加到通讯录、移至收件人/抄送/密送、移除地址。
- **Apple Mail 式无遮罩可自定义缩放写信窗口与 `Alt+W` 关闭询问**（`src/components/compose-dialog.tsx`、`src/lib/compose-window.ts`、`src/components/ui/dialog.tsx`、`src/lib/mail-shortcuts.ts`、`src/components/shortcuts-dialog.tsx`）：
  - 移除暗色模态遮罩（`modal={false}` + `showOverlay={false}`），不再高亮/压暗后方阅读窗口；点击回复「完整编辑」或写信后浮层窗口可拖动标题栏移动、可通过四边与四角 8 向边框自定义调整窗口尺寸并持久化记忆。
  - 新增 `Alt+W`（`⌥W`）关闭写信窗口快捷键：未修改内容时直接关闭且不生成多余草稿；存在未保存修改时（`Alt+W` 或点击关闭按钮）弹出 Apple Mail 同款三选一询问框「是否将此邮件保存为草稿？」（**保存草稿** / **不保存** / **取消**），选择「不保存」会自动清理新建草稿或回滚已有草稿至打开前状态。
- **单封邮件内嵌历史会话自动折叠与展开**（`src/lib/mail-quote-fold.ts`、`src/components/mail-content.tsx`、`src/components/translatable-mail-body.tsx`、`src/lib/mail-quote-fold.test.ts`）：
  - 点开 HTML 或纯文本邮件时自动检测单封正文内携带的历史引用（Outlook `border-top` 头部 / `#divRplyFwdMsg`、Gmail `.gmail_quote`、Apple Mail `<blockquote type="cite">`、Foxmail `原始邮件`、Coremail `---- Replied Message ----`、`On ... wrote:`、`From:/Sent:/Subject:` 连续头、纯文本 `>` 引用），在存在前置回复正文时自动折叠并展示 `••• 显示历史会话` 胶囊按钮，点击即可原地展开/收起并自动调整 iframe 高度；纯转发邮件无前置正文时保持展开不误折叠。
- **35.8 万封大库邮件搜索性能优化**（`src-tauri/src/search.rs`、`src-tauri/src/paging.rs`、`src/App.tsx`）：
  - 新增 `fts_trigram_is_exact` 与静态列选择 `field_column`：当默认全字段搜索命中 FTS5 trigram 且不含非 ASCII 大小写变体字母时（实库 35.8 万行验证 `diff=0`），跳过对全量命中行再读 `all_text` 执行 `LIKE` 的 16–25× 开销（如 `booking` 14k 命中从 382ms → 15ms、`winpax` 35.7 万命中从 1,702ms → 179ms）。
  - 新增直驱 FTS 的 `search_units_ex` 路径：去除 `IN (SELECT ... FROM search_documents)` 二次自扫描与无标签筛选时的 `message_listing` 全量关联，预先 `MATERIALIZED` 化 `sent_folders` / `draft_folders`（避免 35 万次 `json_each`），并将前端搜索防抖收紧至 `140ms`。
- **通讯录自动收录历史与实时往来邮箱及姓名**（`src-tauri/src/productivity.rs`、`src-tauri/src/store.rs`、`src-tauri/src/models.rs`、`src-tauri/src/lib.rs`、`src/components/contacts-panel.tsx`）：
  - 新增轻量本地表 `auto_contacts`（不升 `SCHEMA_VERSION`）：大库启动后后台异步一次性扫描全库 35.8 万封邮件的 `sender`/`recipients`（实测 ~280ms），并在后续每次收信入库时增量捕获最新姓名与往来频次，自动过滤自身账号与 `mailer-daemon`/`postmaster`。
  - 手动保存/编辑的联系人永久优先生效并可将自动收录升级为手动联系人；删除的自动联系人标记持久化不再复现；`contact_suggestions` 直读 `contacts` + `auto_contacts`（覆盖全历史 35.8 万封且 `<2ms`）。
  - `ContactsPanel` 新增「全部 / 已保存 / 往来收录」筛选、「同步往来联系人」按钮、「往来」标签及 200 条首屏渲染上限（搜索即时全量匹配）。
- **全量验证通过（零警告、零失败）**：
  - Rust：`cargo check --all-targets` **0 警告**；`cargo test --lib` **652/652 通过（0 失败，12 ignored）**；`mcp_stdio` **1/1 通过**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,414 对双语 key）、`tsc -b` 0 错误；全量 Vitest **101/101 文件、733/733 用例全部通过（0 失败，0 跳过）**（含 `App.test.tsx` **104/104**、`compose-dialog.test.tsx` **17/17**、`recipient-input.test.tsx` **3/3**、`mail-quote-fold.test.ts` **3/3**）。

## 2026-12-24 · Batch 20（预览热加载与 Base64/英文误判根治 + 全量代码审阅与全套测试清零）

- **根治列表预览热加载、英文正文被误杀与 Base64 截断泄漏**：
  - `src-tauri/src/store.rs`：
    - 修复 `preview_is_dirty` 旧逻辑因去空格后检测 `>96%` ASCII+`+/=_-` 而误杀约 40% 正常英文航运/商务邮件预览、`starts_with("--")` 误杀 `--> Dear...`、以及 `len > 24` 漏放 12–24 字符短 Base64（如 `RGVhciBDbGllbnQNCg0`）的缺陷。
    - 新增 `Store::should_upgrade_preview(current, candidate)`，点开邮件（含 `detail_cache` 命中与冷解析）及 `fill_message_preview_by_id` 时不仅补空/清脏预览，还会把被截断的短预览（如 `Dear Jared,` 11 字）自动升级为完整 140 字摘要并落库持久化，且绝不降级。
    - `sanitize_previews_once` 升级至 `preview-sanitized-v8`（不升 `SCHEMA_VERSION`）：用修复后的 Rust 判脏逻辑清理残留短 Base64 脏预览，并清除历史被误判写入的 `preview_retry WHERE last_kind='empty'` 死锁记录（实库释放 3,690 封被误封邮件）。
  - `src-tauri/src/network.rs` \u0026 `src-tauri/src/lib.rs`：
    - 将 IMAP 轻量预览拉取切片从 `512/4096` 字节提升至 `2048/8192` 字节（单封回退 `<0.2048>`），避免深层 MIME 头部吃光切片只剩下 19 字节 Base64。
    - 重构 `extract_first_mime_part` 返回 `MimeExtractOutcome`（`Found` / `EncodedUnreadable` / `NotMultipart`），显式 `Content-Transfer-Encoding: base64` 段落支持最短 12 字节解码（正确解出 `RGVhciBDbGllbnQNCg0` → `Dear Client`），且无法解码时严禁回退为原始密文落库。
    - `backfill_folder_previews`、`backfill_recent_previews` 与 `prefetch_mail_details` 每次补全或升级预览后立即通过 `mail-previews-updated` 事件推送 `(id, preview)` 到前端，实现 0ms 列表热更新。
  - `src/lib/mail-preview.ts`、`src/App.tsx`、`src/components/conversation-reader.tsx`：
    - 抽离前后端同口径的共享预览工具 `src/lib/mail-preview.ts`（`previewFromBody`、`isDirtyPreview`、`chooseBestPreview`、`shouldReplacePreview`、`needsPreviewBackfill`）。
    - 修复 `App.tsx` 中 `patchMailPreviews`、`mail_detail`、`conversation-reader` 回调及 `refresh()` 合并 `recoveredPreviewsRef` 时仅判断 `!preview.trim()` 导致截断预览/脏预览不升级或刷新回退的问题；账号级/全部邮件视图同时预热 `INBOX` 及当前前 40 封中仍缺预览的最多 2 个非收件箱子夹；页面隐藏（`document.hidden`）时跳过 20s 轮询刷新。
- **全量代码审阅与潜在隐患清零**：
  - `src/components/rich-table-controls.tsx` \u0026 `src/components/rich-toolbar.tsx`：修复工具栏下拉菜单（如表格插入后立刻重开菜单编辑行）被 Tiptap `editor.commands.focus()` 延迟 `requestAnimationFrame` 抢焦并瞬间关闭菜单的真实竞态（改为 `onCloseAutoFocus` 同步条件调用 `editor.view.focus()`，消除 `rich-toolbar.test.tsx` 失败）。
  - `src/components/translatable-mail-body.tsx`：加密邮件读信头部隐藏目标语言下拉框（修复 `openpgp.test.tsx` 断言并保持界面简洁）。
  - `src/lib/mail-translation.ts`：补充 Coremail/Foxmail 常见回复分割线 `---- Replied Message ----` / `回复邮件` 识别，单封 AI 翻译自动截断其下历史引用。
  - `src-tauri/src/translation.rs` \u0026 `src-tauri/src/remote.rs`：清理全量审阅中发现的 3 处冗余 `.unwrap()`；全仓库 `TODO/FIXME/HACK` 为 0。
- **全量验证通过（零警告、零失败）**：
  - Rust：`cargo check --all-targets` **0 警告**；`cargo test --lib` **651/651 通过（0 失败，12 ignored）**；`mcp_stdio` **1/1 通过**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,391 对双语 key）、`tsc -b` 0 错误；全量 Vitest **100/100 文件、728/728 用例全部通过（0 失败，0 跳过）**（含 `App.test.tsx` **104/104** 与新增 `mail-preview.test.ts`）。

## 2026-12-24 · Batch 19（单封邮件上方 AI 翻译、目标语言快捷选择与仅翻译最新回复）

- **每封邮件上方新增独立 AI 翻译与目标语言选择**：
  - `src/components/conversation-reader.tsx`、`src/components/translatable-mail-body.tsx`、`src/index.css`、`src/locales/{zh-CN,en}.json`：在会话内每一封邮件头部（`.turn-byline` 时间左侧）嵌入目标语言下拉框（简体中文 / 繁體中文 / English / 日本語）与翻译按钮；顶部标题栏（`.message-title-row`）同样新增目标语言下拉选择。已显示译文时切换目标语言自动按新语言重译。
- **单封邮件翻译默认仅翻译最新回复，自动排除历史引用**：
  - `src/lib/mail-translation.ts`：`planMailTranslation` 新增 `latestReplyOnly` 选项，覆盖 Outlook（`border-top` 头部 / `#appendonsend` / `#divRplyFwdMsg`）、Gmail（`.gmail_quote`）、Apple Mail（`<blockquote type="cite">`）、Foxmail/QQ 邮箱（`------------------ 原始邮件 ------------------` / `发件人:` 块）、多语言 `On ... wrote:` / `在 ... 写道：` 与纯文本 `>` 引用行；单封按钮默认开启，彻底避免一封回信拉出数百段历史邮件一起翻译；纯转发无前置正文时自动兜底翻译转发正文。
- **后端支持按请求覆盖目标语言并分语种缓存**：
  - `src-tauri/src/translation.rs`：`translate_mail_parts` 新增可选 `target_language` 参数（严格白名单校验 `zh-CN` / `zh-TW` / `en` / `ja`），覆盖本次请求 Prompt 并自动纳入 `cache_key` 独立缓存（不改表结构）。
- **验证通过**：
  - Rust：`cargo check --all-targets` **0 警告**，`translation::tests` **24/24** 通过（含 `target_language` 覆盖与分语种缓存新用例）。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,391 对双语 key）、`tsc -b`、`mail-translation.test.ts` **22/22**、`translatable-mail-body.test.tsx` **12/12**、`mail-translation-settings.test.tsx` **7/7**、`conversation-reader.test.tsx` **11/11**、`batch3-actions.test.tsx` **3/3**、`App.test.tsx`（`title translation action` **2/2**）。

## 2026-12-24 · Batch 18.1（侧边栏 Apple Mail 舒展行距与账号分组标题防截断）

- **对标 macOS Mail 侧边栏视觉节奏**：
  - `src/index.css`：将主导航（`.mail-sidebar .nav-item`）、远程账号文件夹（`.account-nav-flat .remote-folder-row .folder-item`）、本地存档与标签（`.mail-sidebar .sidebar-folder-nav` / `.folder-item`）及底部功能入口统一调整为 `32px` 行高、`4px` 纵向行距（底部 `3px`）、`10px` 图标与文字间距、`13.5px` 字号与 `8px` 选中胶囊圆角；分组间距提升至 `16px`，小屏（`max-height: 780px`）自动收至 `30px` 行高 + `3px` 间距。
  - 修复账号分组标题（如 `Network Management`）在非悬停态被隐藏操作按钮占位截断为 `Network Managem...` 的问题：`.account-section-actions` 默认收起宽度，悬停/聚焦/加载中时平滑展开。
- **验证通过**：`check-ui.mjs`、`check-i18n.mjs`（2,389 对双语 key）、`tsc -b`。

## 2026-12-24 · Batch 18（过滤规则调整毫秒化、全局聚合覆盖索引修复与 iCloud 账号认证兼容）

- **过滤规则调整从 `1.5–3s` 降至 `<5ms`（瞬时响应）**：
  - `src/components/rules-panel.tsx` & `src/App.tsx`：定位到每次点击上移/下移/启用开关/保存/删除规则后，`onChange()` 都会触发一次全量 `mail_page` SQL 查询（耗时 1–3 秒）才更新界面里的 `data.rules`。改为乐观本地状态 + 串行保存队列 + `onRulesSaved` 直接同步 `data.rules` 与 `pageCacheRef`，连续快速点上移/下移 0ms 即时响应，失败自动回滚并提示。
- **修复「全部邮件」全局聚合放弃 `search_listing_meta` 覆盖索引的隐患**：
  - `src-tauri/src/paging.rs`：`EXPLAIN QUERY PLAN` 实测发现 `try_simple_global_conv_flags` 中 `d3.source_folder='Sent'` 迫使 SQLite 对 15,533 条成员回表读 6 GB `search_documents` 主表（仅为了排除 9 封邮件）。改为预先通过 `search_acc_folder_time` 索引查出少量回退 `Sent` ID（`<0.1ms`）并入 `NOT IN (...)`，使 `d3` 稳定命中 `COVERING INDEX search_listing_meta`。
- **修复 iCloud 账号即使使用 App 专用密码仍报 `[AUTHENTICATIONFAILED]` 的兼容问题**：
  - `src-tauri/src/lib.rs` & `src-tauri/src/network.rs`：前端按旧习惯将 `@icloud.com`/`@me.com`/`@mac.com` 默认剥离为前缀用户名，但许多现代 Apple 账户要求 IMAP 使用完整邮箱地址（且复制 App 专用密码易带首尾空格）。新增 iCloud 专用密码首尾空白自动清理、IMAP/SMTP 认证失败时在「前缀用户名 ↔ 完整邮箱地址」间自动无感重试并保存有效用户名，同时在认证仍失败时给出可操作的中文排查提示。
- **验证通过**：
  - Rust：`cargo check --all-targets` **0 警告**；`paging::tests` **34/34**（7 ignored）、`icloud_auth_tests` **1/1**、`rules::` **10/10**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,389 对双语 key）、`tsc -b`、`account-dialog.test.tsx` **8/8**、`rules-panel.test.tsx` **15/15**。

## 2026-12-24 · Batch 17（根治设置/规则保存长时间卡顿、1.9 GB WAL 膨胀、全局列表 `3.8s` 回退与规则报错定位）

- **实库与 `logs/anser.log` 根因定位**：
  1. **35.7 万行全表对话图反复重建（写锁持锁 20–30 秒 + 单次写入 600 MB WAL）**：`ingest_prepared_into` 已通过 `link_message_live_in` 实时增量维护好 `conversation_members`/`conversation_counts`/`conversation_folder_index`（实库 `missing=0, extra=0`），但未推进 `graph_projection.revision`，导致每次同步收尾与启动 90 秒后触发 `materialize_graph()` 全表 `DELETE + INSERT`；且 `lib.rs` 先做 `checkpoint_wal()` 再跑 `materialize_graph()`，让 600 MB 脏页滞留在 WAL 里。
  2. **WAL 膨胀至 `1.9 GB` 且阻塞写入**：所有连接关闭了 `wal_autocheckpoint=0`，加上 `checkpoint_wal()` 无超时跑 `TRUNCATE` 以及托盘线程每 5 秒跑一遍无索引的 `readable_listing JOIN search_documents`（持续 3–5 秒锁住 WAL 读水位），导致 WAL 滚雪球到 `1.9 GB`，任何设置/规则保存（`BEGIN IMMEDIATE`）被迫排队数十秒。
  3. **`path=global`（全部邮件）退回 `3.8s` 慢路径**：实库 `outbox` 中有 9 条 `status='sent'` 记录，导致 `try_simple_global_conv_flags` 每次直接放弃快路径。
  4. **修改字号等常规设置每次同步跑 `read_cache::prune`**：未改动缓存上限/天数时也在保存路径上扫缓存表。
- **修复落地（未升 `SCHEMA_VERSION`）**：
  - `src-tauri/src/conversation.rs`、`src-tauri/src/store.rs`、`src-tauri/src/paging.rs`：新增 `remove_message_live_in` 与 `sync_graph_projection_if_was_current`；大库入库与移入回收站时同步推进 `graph_projection`；`materialize_graph()` 增加零写锁早退及大库 `<=2000` 差异行毫秒级增量追赶，彻底消除 25 秒全表重建。
  - `src-tauri/src/store.rs` & `src-tauri/src/lib.rs`：恢复 `wal_autocheckpoint = 4000`（~16 MB 非阻塞 PASSIVE 自动写回）；调整同步收尾顺序为「先增量对话图，再非阻塞 WAL checkpoint」；`checkpoint_wal()` 改用 `PASSIVE` + 仅 WAL `>=64MB` 时以 `250ms` 短超时尝试 `TRUNCATE`（绝不阻塞用户写入）；启动检测到遗留超大 WAL 时后台自动清理。
  - `src-tauri/src/productivity.rs` & `src-tauri/src/store.rs`：托盘每 5 秒未读统计改为优先命中 `counters_cache`（0.001ms），未命中时走 `search_unread_active`/`search_summary` 快路径（`<1ms`）；`update_preferences` 仅在缓存保留天数/上限变化时才执行 `read_cache::prune`。
  - `src-tauri/src/paging.rs`：`try_simple_global_conv_flags` 通过 `outbox JOIN sources JOIN message_listing` 精准排除少量已发 `outbox` 邮件（`<=500` 封），全部邮件恢复走 `search_listing_meta` 覆盖索引快路径。
  - `src-tauri/src/store.rs`、`src/components/rules-panel.tsx`、`src/locales/{zh-CN,en}.json`：规则校验错误带上具体规则名（`规则「name」：...`），编辑器禁止保存同目录服务器规则，列表卡片对异常规则标红提示「目标目录冲突」。
- **验证通过**：
  - Rust：`cargo check --all-targets` **0 警告**；`paging::tests` **34/34**（7 ignored，含 `outbox` 已发快路径/增量移除/规则名报错新用例）、`store::progress_count_tests` **21/21**、`conversation::tests` **3/3**、`tests::preferences` **1/1**、`read_cache::tests` **3/3**、`rules::` **10/10**。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,389 对双语 key）、`tsc -b`、`rules-panel`/`compose-defaults-settings`/`reading-cache-settings`/`storage-tools` 共 4 文件 **26/26** 通过。

## 2026-12-24 · Batch 16（切夹元数据 `<2ms` 化、13 项历史 Rust 失败清零、预览日志去重与零警告）

- **`snapshot_metadata` 与文件夹分页再提速（未升 `SCHEMA_VERSION`）**：
  - `src-tauri/src/search.rs` & `src-tauri/src/store.rs`：新增轻量部分覆盖索引 `search_unread_active ON search_documents(mail_id,account_id,starred,source_folder) WHERE is_read=0 AND trashed=0`（仅索引未读行，实库约 4 KB，后台延迟 1.5s 一次性补建）。无隔离文件夹时，将原两次带 20+ 相关子查询的未读/星标未读 SQL（实测 `200–277ms`）合并为一次 `search_documents LEFT JOIN sources` + Rust 等价 `sent`/`drafts` 过滤，同时产出 `stats.unread`、`remote_folder_unread` 与 `account_starred_unread`（`<2ms`）。
  - `src-tauri/src/paging.rs`：新增按 `conversation_revision` 键控的 32 槽 `folder_cfi_count_cache`（读信/星标/预览更新不再重扫 2.2 万行 `conversation_folder_index`，`total` 降至 `0–1ms`）；将 `mail_page_conversations_fast` 中 200 次逐条 `SELECT data FROM message_listing` 合并为单次 `IN (...)` 批量查询。
- **清零 13 项历史 Rust 失败用例与修复两个真实底层隐患**：
  - `src-tauri/src/store.rs` & `src-tauri/src/remote.rs`：在 `SCHEMA_VERSION` 已最新时仍执行 `<1ms` 的轻量崩溃恢复 `recover_after_restart`（覆盖 `outbox`、`server_operations`、`archive_jobs`、`directory_operations`、`eml_import_jobs`、`rule_runs`、`sent_uploads`、`compose_sessions`、`work_items`）及仅在内容变化时才落盘的零写 `migrate_folder_roles`；清空 `scripts/verify/known-lib-failures.txt`。
  - 修复 `fss_*` 触发器在 `ON CONFLICT` / 多 `sources` 副本下可能触发 `UNIQUE constraint failed` 的隐患（`SELECT DISTINCT` + `NOT EXISTS` + `fss-triggers-v2` 一次性重建）。
  - 修复 `Store::new()` 及后台建索引 DDL 后连接池残留旧 schema 缓存导致首次 `INSERT INTO messages` 偶发 `no such table: messages` 的隐患（提前释放初始化连接并在 DDL 后调用 `close_idle_connections()`）。
- **预览补救日志去重与零编译警告**：
  - `src-tauri/src/network.rs`：新增 `should_emit_preview_outcome_log`（10 分钟窗口内相同 0 补全空结果自动静默合并计数，到期或补出新预览时一次汇总落盘）并补齐单测。
  - 在 `src-tauri/src/lib.rs` 的 `on_window_event` 接通 `startup_window::focus_changed`，并清理全仓库 34 条 Rust 编译期 `unused` / `dead_code` 警告（`cargo check --all-targets` 与 Release 构建均达 **0 警告**）。
- **验证通过**：
  - Rust 全量库测试 **`647/647` 通过（0 失败，12 ignored）** + `mcp_stdio` **1/1 通过**（原 13 项历史失败全部转绿）。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,388 对双语 key）、`tsc -b` 全绿。

## 2026-12-24 · Batch 15（6 GB / 35.7 万封实库性能剖析与切文件夹极速化）

- **实库与 `logs/anser.log` 剖析定位**：
  1. `folder_conv_aggregate` / `conv_aggregate` 占切换耗时 75%–95%（181–2,986ms）：老库未升 `SCHEMA_VERSION` 导致 `search_listing_meta` 覆盖索引从未创建、`trusted_sources` 视图逐行展开 `folder_health` 子查询、全局 `全部邮件` 逐行扫 `message_listing` 与 `json_each`。
  2. `FOLDER_SECONDARY_SQL` 对 193k+193k 行执行 `EXCEPT` 耗时 284–2,800ms，只为找出全库仅 **466 行**跨夹副本（`Jevon &fsQ-` 42 行、`Teemo &fsQ-` 16 行）。
  3. `conv_total()` 每次切夹冷跑 `COUNT(*) FROM search_documents`（87–115ms）；`snapshot_metadata()` 在每次 `query_revision` 变化时重扫 35.7 万行 `search_summary` 并扫两遍未读表。
  4. 前端 `sync`/`syncAccount`/`syncAll` 清空 `pageCacheRef` 丢掉 0ms 缓存，且切换文件夹同步挂载 200 个列表行与 Radix 右键菜单阻塞首帧绘制。
- **优化落地（未升 `SCHEMA_VERSION`）**：
  - `src-tauri/src/store.rs`：新增轻量 `folder_secondary_sources` `WITHOUT ROWID` 小表与 4 个增量触发器；启动后延迟 1.5s 在后台一次性补建 `search_listing_meta` 覆盖索引与 `folder_secondary_sources`（小库同步 <5ms）；`totals_cache` 按 `conversation_revision` 缓存总量/已保存/体积；无隔离夹时用 `LEFT JOIN sources` 单次查询合并全局未读与各夹未读。
  - `src-tauri/src/paging.rs`：文件夹快路径直连 `sources` 省去视图展开；启用 `FOLDER_SECONDARY_FAST_SQL` 与同步 `<1ms` 的 `folder_conv_total`；`conv_total()` 缓存 `large_library`（`LIMIT 1 OFFSET 20000`）；新增 `try_simple_global_conv_flags` 让 `all` 视图（含 `exclude_sent` 无 `outbox` 场景）走覆盖索引快路径。
  - `src/App.tsx`：移除同步收尾对 `pageCacheRef` 的全量清空；新增同版无变化跳过 `setData`（含 `stats` 与 `logs` 校验）；切夹时首帧先挂前 40 行，下一帧（`requestAnimationFrame`）补齐其余行。
- **验证通过**：
  - Rust：`paging::tests` **33/33**（7 ignored，含新增跨夹副本与 `exclude_sent` 快路径一致性用例）、`search::tests` **5/5**（1 ignored）、`store::progress_count_tests` **21/21**（含合并未读与总量缓存用例）。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,388 对双语 key）、`tsc -b`、`preview-backfill.test.tsx` **1/1**、`sync-all-folders.test.tsx` **5/5**、`App.test.tsx` **104/104**（补齐 `logs` 比较后复跑 `recent activity` 2/2 通过）。

## 2026-12-24 · Batch 14.1（正文预览热更新、回填持久化与 Foxmail 嵌套分部解码修复）

- **根因定位（结合截图 `winpax-Jerry` `EMC 以色列价格`、`Winpax-Echo` 与本机只读库核查）**：
  1. `Store::detail()` 解析完整正文或命中 `reading_cache` 后丢弃了 `parsed.preview`，未回写 SQLite `messages`、未清理 `preview_retry`，也未缓存在 `CachedDetailPayload` 中。
  2. 前端 `mail_detail` / `mail_details_batch` / `prefetch_mail_details` 完成后未热更新左侧列表 `data.messages` 与 `pageCacheRef`，且后台预热未发事件通知；同时发现并发 `refresh()` 返回旧快照会覆写已热更新的预览。
  3. Foxmail 嵌套 `multipart/related` → `multipart/alternative`（`text/plain` `GB2312` base64 + `text/html` quoted-printable）在 `512` 字节切片处因 GBK 尾部半字 `\u{FFFD}` 被整段拒绝，在 `4096` 字节切片处被整块做 QP 解码且混判 base64 与 HTML 导致预览被清空（近 500 封中 95 封为空）。
  4. 转发正文中夹带的 RFC 2047 编码词（`=?UTF-8?B?...?=`）原样泄漏到预览里。
- **修复内容**：
  - `src-tauri/src/store.rs`：`CachedDetailPayload` 新增 `preview`，`Store::fill_message_preview_by_id` 与 `Store::detail()` 在冷解析和缓存命中时回填 `$.preview` 并清理 `preview_retry`（未升 `SCHEMA_VERSION`）。
  - `src-tauri/src/lib.rs`：`prefetch_mail_details` 候选上限提升至 6，补出预览后发射 `mail-previews-updated` 事件。
  - `src-tauri/src/network.rs` & `src-tauri/src/archive.rs`：`decode_bytes` 仅裁掉尾部截断产生的 `\u{FFFD}`；新增 `extract_first_mime_part` 在整块 QP 解码前按 boundary 单独解码首个叶子正文分部；新增 `decode_rfc2047_words` 并在 `render_preview` 与 `archive.rs` 中复用。
  - `src/App.tsx` & `src/components/conversation-reader.tsx`：新增 `previewFromBody`、`patchMailPreviews`、512 槽 LRU `recoveredPreviewsRef`（防止并发 `refresh()` 快照覆盖为 `""`）、`mail-previews-updated` 监听、视口空预览预热候选以及 `ConversationReader` 的 `onPreviewsLoaded` 回调。
- **验证通过**：
  - Rust：`snippet` **12/12**、`preview` **16/16**（含 `detail_recovers_persists_preview_and_clears_retry_including_cache_hit`）、`paging::tests` **31/31**（7 ignored）。
  - 前端：`check-ui.mjs`、`check-i18n.mjs`（2,388 对双语 key）、`tsc -b`、`preview-backfill.test.tsx` **1/1**、`conversation-reader.test.tsx` **11/11**、`App.test.tsx`（含新增热更新用例 `hot-updates a blank list preview immediately when mail_detail resolves`）。

## 2026-12-24 · Batch 14（移植上游雁信 `v0.1.57`–`v0.1.62` 全部 7 项精选功能）

- **`634f73c` · Wave 1：运行性能与防白屏（`v0.1.58` + `v0.1.59`）**
  - macOS 启动防白屏：`startup_window.rs` + `main_window_ready`，主界面挂载完成后再显示原生窗口。
  - 后台队列事件唤醒（`WakeSignal` / `WakeHub` + `close_idle_connections`）：将 `archive_jobs`、`directory_operations`、`eml_imports`、`operations`、`rule_runs`、`sent_uploads` 与定时发送从 0.5–2s 轮询改为 30s 事件唤醒等待；新增 `folder_sync_failure_keys` 早退与 `search_listing_meta` 覆盖索引（未升 `SCHEMA_VERSION`）。
- **`803fa42` · Wave 2：邮件活动欢迎页与本机 MCP 服务（`v0.1.57` + `v0.1.58/62`）**
  - 空阅读区新增年度收发热力图与最常往来联系人统计面板（`mail_activity.rs`、`mail-activity.tsx`、`reader-welcome.tsx`），支持按日期筛选且与草稿排除口径一致。
  - 新增零外部依赖本机 stdio MCP 服务（`--mcp` / `--mcp-write` / `--mcp-account`），移除 WASM 插件依赖，适配 `Weather Observatory` 路径配置与欢迎页接入弹窗（含 `send_draft`）。
- **`261aede` · Wave 3：可选邮件标签页与窄窗口自适应（`v0.1.60` + `v0.1.61`）**
  - 新增默认关闭的可选多邮件标签页（`mail_tabs_enabled`、`mail-reader-tabs.tsx`、`mail-tab-settings.tsx`），支持右键批量关闭标签。
  - 最小窗口下调至 `680×650`，支持三栏→两栏→单栏自适应切换（`reader-subject.tsx`、`resizable-layout.tsx`、`use-mobile.ts`、`settings-layout.tsx`）。
- **`d057686` · Wave 4：RFC 2369/8058 一键退订与第 26 项 MCP 工具（`v0.1.62`）**
  - 新增 `unsubscribe.rs`、`mail-unsubscribe.tsx`、`network::unsubscribe_with` 与 `get_unsubscribe_info`/`unsubscribe_mail` 命令：仅在 `List-Unsubscribe=One-Click` 时发起无凭据、不跟随重定向的 HTTPS POST；确认弹窗仅显示目标主机，日志不落完整 URL。
  - MCP 服务新增 `unsubscribe_mail`（累计 18 基础工具 / 26 总工具，写入门控 + destructive 标注 + 账号作用域校验），同时修复非字符串 `mcp_executable_path` 边界防护。
- **不变量核验**：`productName="Weather Observatory"`、`identifier="dev.maildesk.desktop"`、`SCHEMA_VERSION = 20261207`、`minWidth=680`/`minHeight=650`、`"visible": false`、零 `tauri-plugin-updater` / `updater:allow-` 残留。
- **验证通过**：
  - `check-ui.mjs`、`check-i18n.mjs`（2,388 对双语 key）、`tsc -b`。
  - Rust **72/72**（`unsubscribe` 19、`mcp::tests` 15、`mail_activity` 3、`paging::tests` 31/7 ignored、`startup_window::tests` 2、`tests::preferences` 1、`mcp_stdio` 1）。
  - Vitest **99/99 文件（723/723）**（非 App 98 文件 620/620；修复 `mcp_executable_path` 守卫后复跑 `mail-unsubscribe`/`translation-activity`/`preview-backfill` 3 文件 11/11；`App.test.tsx` 103/103）。

## 2026-12-24 · Batch 13.2（移除上游雁信更新组件 & 上游版本评估）

- **彻底移除上游雁信自动更新组件与插件**：
  - 前端删除 `app-updates.tsx`、`app-updates.test.tsx`、`release-history.ts` 与 `package.json` 中的 `@tauri-apps/plugin-updater`（保留 `release-notes.ts` 供工作台 Markdown 渲染复用）。
  - 后端删除 `update_history.rs`、`restart_for_update`、`tauri_plugin_updater` 依赖与注册、`tauri.conf.json` 中的 `plugins.updater` 公钥与 GitHub endpoints，以及 `capabilities/main.json` 中的 3 项 `updater:allow-*` 权限。
  - 「设置 → 关于」简化为仅展示 `Weather Observatory`、当前版本号 `v0.1.55`、后台同步说明与本地诊断日志卡片，彻底杜绝上游 `v0.1.63` 更新弹窗与误覆盖风险。
- **上游 `ansermail/anser`（`v0.1.56`–`v0.1.63`）功能盘点**：已将可移植项按优先级整理至 [ToDo.md](ToDo.md)。
- **验证通过**：`check-ui.mjs`、`check-i18n.mjs`、`tsc -b`、`cargo check`、`workbench.test.tsx`（31/31）、`App.test.tsx`（103/103）。

## 2026-12-24 · Batch 13.1（`0faf19c`）

- **修复截图中的两项显示问题**：
  - 修复 `.folder-item > span { flex: 1 }` 将 `.account-dot-inline` 6px 圆点拉伸为长椭圆的问题（并移除账号列表圆点，与 Apple Mail 保持一致；同时为防御性规则加上 `flex: 0 0 6px !important`）。
  - 移除每行重复的 `Network Management - ` 前缀，恢复完整文件夹名显示。
- **1:1 对齐 macOS Apple Mail 侧栏**：
  - 取消外层「我的账号」折叠层，各账号名直接作为柔和灰粗体分区标题（`Network Management`），支持右键管理账号、悬停显示 `+` 与折叠箭头、拖拽排序。
  - 下方文件夹与顶部 Favorites 左对齐，图标统一为 Apple Mail 蓝色（浅色 `#007aff` / 深色 `#0a84ff`），选中行呈圆角浅灰胶囊加粗文字，右侧等宽灰色未读数字；单账号不再重复渲染虚拟星标行。
- **验证通过**：`check-ui.mjs`、`check-i18n.mjs`、`tsc -b`、`remote-folder-list.test.tsx`（9/9）、`sync-all-folders.test.tsx`（5/5）、`App.test.tsx`（103/103）。

## 2026-12-24 · Batch 13（`98bfdc2`）

- **项目文档重组**：新建 [Goal.md](Goal.md)、[ToDo.md](ToDo.md)、[Done.md](Done.md) 三文件统一管理目标、待办与进展。
- **侧栏扁平化与去冗余线条**：
  - 取消「我的账号」两级折叠，直接平铺显示 `账号名 - 邮箱文件夹名`（启动自动拉取各账号文件夹，账号管理菜单收入右键子菜单）。
  - 消除 `--workspace-inset: 8px`、多余 `border-right` 和 `padding-left`，侧边栏与邮件列表之间、列表与阅读区之间均仅保留一条干净的 `1px` 分隔线。
- **Apple Mail 邮件栏对齐**：
  - 多回合对话行填充浅蓝底色（浅色 `#e5f1fc` / 深色 `rgb(10 132 255 / 14%)`），蓝色数字+箭头徽章（`3 ❯` / `38 ❯`），选中态统一为实色 Apple Mail 蓝底白字。
  - 支持在设置中配置固定正文预览行数（`0`–`5` 行）。
- **设置 → 阅读与写信 新增正文编辑默认项**：
  - 新增 `ComposeDefaultsSettings` 卡片：列表预览行数、默认写信字体（含 `苹方`/`Helvetica Neue`）、默认字号（`10–24 pt`）、默认正文颜色色板、默认行距（紧凑 `1.4` / 标准 `1.65` / 宽松 `1.85`）、实时预览与一键恢复默认。
  - 默认值同时作用于 `RichEditor` 实时画布与 `prepareCompose` 发出 HTML。
- **Foxmail 式邮件置顶**：
  - 新增轻量 `pinned_mails` 表与 `Mail.pinned` 字段；右键菜单首项及阅读更多菜单提供 **置顶邮件 / 取消置顶**。
  - 分页与会话/逐封查询均在首页置顶并跨页去重，同步更新自动保留置顶态。
- **长时间使用性能优化**：
  - 后端：`folder_candidates_cache` 升级为 32 槽 LRU、`conv_total_cache` 升级为 64 槽 LRU、SQLite 连接池收紧为 6×64 MB + `PRAGMA optimize` + 60s 节流 `PASSIVE` WAL 检查点、去逐请求 PRAGMA 与热路径日志 IO。
  - 前端：新增 16 槽文件夹页面 LRU 缓存（切夹瞬显 + 后台静默对账）、32 条/12 MB 邮件详情 LRU 缓存（0ms 重开已读正文）、列表已有 metadata 时跳过冗余 `mail_metadata` IPC、分离 `iframe` 时清空 `srcdoc` 释放 WKWebView DOM 与位图内存、上限化 `previewFilled`。
- **代码审查与全量验证**：
  - 审查并修复 3 项真实缺陷：① `apply_pin_order_for_conversations` / `apply_pin_order_for_messages` 在置顶数 `>=` 分页上限时漏丢未置顶首页行；② `src/index.css` 尾段旧规则覆盖 `--mail-preview-lines` 与 Apple Mail 会话底色/分割线；③ 扁平侧栏移除折叠容器时遗失 `.remote-folder-list` 外壳导致原有样式失效。
  - 清理 `src/App.tsx` 死状态 `expandedAccounts`，在 `mutate`/撤销时同步清理 `detailCacheRef`，在 `sync`/`syncAccount`/`syncAll` 后清理 `pageCacheRef`，并在 `.flat-account-fallback` 补齐侧栏账号拖拽入口。
  - 验证通过：`check-ui.mjs`、`check-i18n.mjs`（2,306 对双语 key）、`tsc -b`、Rust `paging::tests` **31/31**（含新增置顶分页/LRU 缓存/重同步保置顶测试）与 `preferences_compose_defaults_backward_compatible_and_round_trip` **1/1**、Vitest 非 App 组件套件 **96/96（625/625）** 与 `App.test.tsx` **103/103**（101 项整跑通过 + 2 项多账号断言收敛后复跑 2/2 通过）。

## 2026-12-24 · Batch 12.1（`57874d5`）

- 修复对话内「完整编辑器」与草稿箱回复草稿沿用纯文本模式的问题，自动无损升级为富文本并展示格式栏。
- 新增 `ParagraphIndent` TipTap 扩展（段落/列表多级缩进 `⌘[`/`⌘]`）。
- 升级 `RichToolbar` 为自动换行全功能 Apple Mail 工具栏：字体、字号+`A-`/`A+`（补齐 `13 pt`）、段落/标题、B/I/U/S、18 色文字色板、12 色高亮色板、4 向对齐、无序/有序/任务列表、缩进/引用、链接、表格、图片、分割线、清除格式、撤销/重做。

## 2026-12-23 · Batch 12（`c142cb2`）

- 参照 Apple Mail 完成三栏通栏 UI 重设计、52px 统一顶栏、经典蓝配色与紧凑源列表。
- 对齐全部 Apple Mail 快捷键（兼容 macOS Option 键 `event.code`），新增 `⌘/` 快捷键速查弹窗（`ShortcutsDialog`）。
- 软件更名为 **Weather Observatory**（保留 `dev.maildesk.desktop` 标识与全部本地数据/凭据）。

## 2026-12-23 · Batches 4–11（性能、会话归并与图片兜底）

- **Batch 11（`f8833a6`）**：`cid:`/`Content-Location`/魔数嗅探内嵌图解析，代理 3 次退避重试 + 24 MB 缓存，前端静默自动重载与 `_r` 强制真重载。
- **Batch 10（`2efc1b1`）**：O(1) 实时会话增量归并（`link_message_live_in`）、50 跳 `References` 保留、遗留孤立单封自动自愈。
- **Batch 9（`f22ab4e`）**：常驻 IMAP 阅读连接池（`READER_SESSION_POOL`）、在线相邻预热、统一会话卡片排版、懒加载观察器延后挂载。
- **Batch 8（`3b21371`）**：消除长邮件/长会话打开时 37 万行图重建、零分配附件长度计算、两遍深色适配、24 封窗口懒加载、加固最新回信开头锚定。
- **Batch 7（`2e6bee7`）**：入库实时会话投影、INBOX 与小夹优先、UTF-7 文件夹名解码。
- **Batch 6（`9d388c4`）**：打开即同步、自适应多连接并行 IMAP 同步池（完整正文 8 路 / 头部 6 路）、多账号并行、深历史纯头部快路径。
- **Batch 5（`d0ded0f`）**：批量 `BODY.PEEK[]`、RFC 3501 区间压缩、`HIGHESTMODSEQ` 被动快跳、无变更零写事务。
- **Batch 4**：SQLite RAII 连接池、详情内存 LRU 缓存、并行 `mail_details_batch`、`React.memo(MailListRow)`。

## 早期已交付项（R01–R30 核心）

- **R01–R04**：源码安全审计、私有 fork、提交脱敏、企业邮箱 `BODYSTRUCTURE NIL` 兼容。
- **R05–R07**：Apple Mail 签名与规则只读导入预览、默认 Helvetica Neue 14。
- **R08 / R09 / R12**：全夹统一同步命令 `sync_all_folders`、失败 10 次退避重试、手动/托盘/单夹同步入口分离。
- **R16 / R21 / R23**：Mail 式列表、附件默认折叠、charset 字符集与预览乱码根治（全库 U+FFFD 0、MIME 脏预览 0）。
- **12-04–12-08 底层性能**：`PRAGMA user_version` 跳过启动 DDL（2680ms→22ms）、1 GB 页缓存+2 GB mmap、文件夹专用分页索引路径、`conversation_folder_index`、搜索 FTS 候选收窄。
