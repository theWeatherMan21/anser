# Weather Observatory — Done

> 已完成并提交验证的里程碑汇总（按时间倒序）。
> 未完成项见 [ToDo.md](ToDo.md)；项目目标见 [Goal.md](Goal.md)。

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
