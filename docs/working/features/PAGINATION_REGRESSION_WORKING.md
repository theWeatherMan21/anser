# 分页截断修复与红绿回归工作点（2026-12-07）

## 背景

对话列表在 `units_ex` 里有三条固定候选上限快路径：无筛选取 `conversation_counts ORDER BY last_instant DESC LIMIT 300`，切文件夹取 `conversation_folder_index … LIMIT 300`，选账号取 `conversation_folder_index … LIMIT 300`。超过 300 个对话后历史被截断、总数偏小，翻页到 `next_cursor` 之前就结束，属于静默错页。

## 本轮改动

| 位置 | 改动 |
| --- | --- |
| `src-tauri/src/paging.rs` `units_ex` | 删除三条 `LIMIT 300` 快路径，统一走 `eligible(MATERIALIZED) → grouped → ranked(ROW_NUMBER) → units` 全量分组，再按游标分页 |
| `src-tauri/src/paging.rs` `body_coverage` | 覆盖率从「只数当前页」改为按筛选范围统计，缓存键为范围指纹 + `query_revision`；正文缺失的邮件即使未命中正文检索也计入 `unknown` |
| `src-tauri/src/paging.rs` `mail_page_inner` | `snapshot_metadata(..., false)`：统计缓存只在 revision 未变时命中，不再用旧值冒充实时 |
| `src-tauri/src/paging.rs` 预热守卫 | 对话图重建的 90 秒预热窗口只对超过 5000 封的库生效；小库隔离/删除后立即重建 |
| `src-tauri/src/store.rs` `Store::new` | `message_listing` 完整性修复移出 `user_version` 门禁：每次打开做 `COUNT(*)` 对比，缺失才补 |
| `src-tauri/src/store.rs` `snapshot_metadata` | 全局未读数在存在隔离源时改用 `readable_listing`，在线-only 且被隔离的邮件不再计入侧栏未读 |
| `src-tauri/src/store.rs` `snapshot` | 远程文件夹过滤改回 `trusted_sources` 成员关系。`search_documents.source_folder` 在 messages 插入时计算、sources 之后才写入，新邮件恒为空串，照它过滤会静默漏掉整个文件夹（旧路径只用于预览） |

## 回归与证据

隔离 target（避免共享 `CARGO_TARGET_DIR` 复用其它源码树的旧产物）：

```sh
cd /Users/russospencer/dev/anser
CARGO_TARGET_DIR=~/.hermes/cache/scratch/anser-target-main \
  cargo test --manifest-path src-tauri/Cargo.toml --lib paging::tests -- --nocapture
```

- 结果：`22 passed; 0 failed; 3 ignored`，exit 0。
- 单条复跑：`cargo test --manifest-path src-tauri/Cargo.toml --lib every_scope_pages_the_complete_independent_projection -- --nocapture`
- 红灯基线：`git worktree add --detach <scratch>/anser-head HEAD`，仅插入同一条独立全集测试，运行 `paging::tests` → `6 passed; 12 failed`，exit 101；独立对照实际 300、期望 361、缺 61、多 0、重复 0。
- 完整 lib：`528 passed; 16 failed; 7 ignored`。16 项与 HEAD 基线失败集合一致（恢复/清理类，非本改动引入），单独复跑同为失败，未在本卡范围修复。
- 对照覆盖：全局、账号、本地文件夹、对话跨文件夹、两账号同名 INBOX、相同时间戳、空日期、未读/星标/附件筛选、游标与 revision 变化；`all()` 逐页调用 `mail_page` 直到 `next_cursor=None`，并断言 `list.len() == matched` 且无重复。

## 性能（release 构建，合成数据，非真实库）

| 规模 | 指标 | 结果 |
| --- | --- | --- |
| 50,000 封 | 消息首页（冷 / 热） | 367 ms / 48 ms |
| 50,000 封 | 对话首页（冷 / 热） | 220 ms / 193 ms |
| 50,000 封 | 既有性能门槛 `actual_store_...` | exit 0 |
| 260,000 封 | 消息首页 | 1090 ms |
| 260,000 封 | 对话首页 | 531 ms |
| 260,000 封 | 正文检索首页 / 第二页 | 381 ms / 422 ms |
| 260,000 封 | 统计按 revision 重算 ×3 | 962 / 981 / 1074 ms |
| 260,000 封 | 同 revision 统计命中 | < 0.2 ms |
| 260,000 封 | 旧预览快照远程文件夹过滤 | 2210 ms（仅预览路径） |

命令：

```sh
CARGO_TARGET_DIR=~/.hermes/cache/scratch/anser-target-release \
  cargo test --release --manifest-path src-tauri/Cargo.toml --lib \
  paging::tests::synthetic_260000_scale_timing -- --ignored --nocapture
```

## 真实库对照暴露的游标缺陷（已修）

真实副本翻到第 7 页（1,200 条）时报「分页位置无效」。逐个锚点核对后确认：

- 真实 `instant` 存在 `2461376.6283680555` 这类值；`serde_json` 默认的快速浮点解析在解码游标时差 1 ULP（`...055` vs `...0555`）。
- 游标锚点校验是 `instant IS ?` 的精确比较，差 1 ULP 就找不到锚点；合成时间戳都是整数/短小数，所以旧测试全绿，真实库才暴露。
- 修复：`src-tauri/Cargo.toml` 启用 `serde_json` 的 `float_roundtrip`，并新增 `cursor_instant_json_round_trips_without_losing_a_ulp` 与 `awkward_instants_page_across_cursor_boundaries` 两个回归。
- 该缺陷与 300 上限无关，但同样会造成「翻到中途直接报错/无法继续」，属于卡片要求排除的不可静默错页。

## 性能：真实库副本（release 构建）

卡面指定的 `anser-clean/mail.sqlite3` 不存在；改用真实库
`~/Library/Application Support/dev.maildesk.desktop/mail.sqlite3`（5.5G，mtime 2026-12-04 15:47）
的只读一致性副本：源用 `file:…?immutable=1` 打开，SQLite `.backup` 到 scratch（禁止 cp 在线库，未写生产库）。

- 副本规模：330,707 封、330,707 条索引、330,598 条对话成员、46,201 个对话；`user_version=20261204`（当前 schema）。
- 副本构建耗时 7.0 秒；`Store::new` 打开 461–483 ms（含启动完整性 COUNT 对比）。

| 指标 | 结果 |
| --- | --- |
| 消息模式首页（冷 / 第 2、3 次） | 5.9–6.2 s / 0.34–0.43 s |
| 对话模式首页（冷 / 第 2、3 次） | 1.7–2.0 s / 1.0–1.6 s |
| 对话第二页 | 0.96–1.27 s |
| 正文检索首页（`view=all`，含范围覆盖率） | 379 ms |
| 同一次检索的覆盖率 | 9 known / 330,698 unknown（真实库仅 9 封有本机完整正文） |
| 统计按 revision 重算 ×3 | 460 / 388 / 387 ms（第二次运行 472–575 ms） |
| 同 revision 统计命中 | 88–188 µs |
| 逐页全集对照（46,220 对话 / 232 页） | 328.7 s，missing 0 / extra 0，有序 ID 全等 |

对照前置：`materialize_graph` 把既有 221 个 revision 的滞后补齐，24.7 s；独立投影查询 2.0–2.5 s。随后实际调用 `Store::mail_page` 每页 200 条翻到 `next_cursor=None`，与独立全量投影逐项比较（`bench_real_full_projection`，exit 0）。

首屏与搜索门槛（≤3.0 s / ≤1.0 s）在真实副本上满足；消息模式首次冷扫描 6 秒是既有行为（该路径本轮未改），默认首屏是对话模式。对话图存在 221 个 revision 的既有滞后（`graph_rev=717881`、`projection_rev=717660`），预热窗口按设计未在首次打开时重建。

## 未验证 / 阻塞

- 真实库只用只读副本做了后端计时与一致性对照；未启动或操作用户 App / 桌面，真实 UI 绘制、滚动与交互未验证。
- 未装机、未发布、未 push；云端构建与正式发布未验证。
- 统计仍随列表同步重算（真实 330k 库约 0.4–0.6 秒/次 revision 变化）；如要改成异步刷新，需要前端明确标识「统计更新中/旧值」，另行开卡。

## 追加 · 文件夹专用分页路径（2026-12-08）

问题：切到「本夹邮件整体很旧」的归档夹时，通用候选枚举从全库最新一封往下扫，要扫穿几十万行才凑够 200 个对话。隐藏窗口的生产 WKWebView 实测：候选枚举段 6.5 s / 7.9 s，扫描+解析段 12.0 s，点击→列表 2.5–14.4 s。

改法（`paging.rs`）：
- `folder_scan_scope`：只在对话模式、无搜索、无 tag/未读/星标/附件筛选、`view ∈ {all, remote, trash}`、非子树、有账号、无隔离源时放行；否则原样走通用路径。
- 候选：主来源 `search_acc_folder_time` 索引流 + `sources`（显式 `INDEXED BY sqlite_autoindex_sources_1`）取跨夹小集合；两路归并 `(instant DESC, mail_id ASC)` 后按 root 去重。跨夹集合按 revision+文件夹+trash+时间范围缓存，游标条件放 Rust 侧（SQL 里带游标会把首屏结果写进缓存，第二页原地打转——踩过）。
- 整段标记：`CROSS JOIN` 强制 `cm3` 先走 `cm_root_instant`，200 个 root 从 1.06 s 降到 0.02 s（不强制时规划器从 `search_acc_folder_time` 起扫整个文件夹）。
- 文件夹总数：`conversation_folder_index` 索引计数（180k 封的夹 40 ms）+ 跨夹补数；后台预热，计数线程判重按范围而不是 revision（同步期 revision 每秒变，会起一串全表计数线程）。

回归：`cargo test --manifest-path src-tauri/Cargo.toml --lib paging:: -- --test-threads=1` → 28 passed / 0 failed / 7 ignored。新增夹具覆盖 321 个对话（含 1 封跨夹）、时间范围叠加与多页游标。

实测（同一副本、同一隐藏窗口环境）：`mail_page.fast` total 0–3 ms / reps 3–65 ms / agg 17–84 ms / data 22–91 ms；点击→列表第二轮 0.46–1.68 s。遗留：180k 封大夹首轮 13.7 s（次级集合首次扫描），需要下沉到后台预热。

### 复跑体验取样（隐藏窗口，不碰桌面实例）

```sh
# 1) 换一份只读副本（禁止 cp 在线库）
sqlite3 "file:$HOME/Library/Application Support/dev.maildesk.desktop/mail.sqlite3?immutable=1" \
  ".backup /tmp/anser-switch/mail.sqlite3"
# 2) 副本账号指向本机假 IMAP（127.0.0.1:11430，SELECT 一律 NO，不真同步）
#    python3 ~/.hermes/cache/scratch/anser-probe-imap.py &
# 3) dev 包（探针入口只在 import.meta.env.DEV 存在）
pnpm exec vite build --mode development
pnpm exec tauri build --debug --config '{"build":{"beforeBuildCommand":""},"bundle":{"createUpdaterArtifacts":false}}'
# 4) 隐藏窗口取样（屏上窗口 0；凭据走 Rust cfg(debug_assertions) 注入，不读钥匙串）
ANSER_PROFILE_DIR=/tmp/anser-switch ANSER_HIDDEN_UI=1 \
ANSER_UI_PROBE=/tmp/anser-probe.log ANSER_PROBE_FOLDERS=1 ANSER_PROBE_TLS=1 \
ANSER_PROBE_TOKENS='["<有本地正文的搜索词>"]' ANSER_PROBE_CREDENTIAL='{"password":"probe","smtpPassword":"probe"}' \
  src-tauri/target/debug/bundle/macos/雁信.app/Contents/MacOS/anser
```

判据：`probe_ui` 行给出 `list_ready/expand_account/folder_switch(r1,r2)/search/nav_sent/open`；`thread+frames` 行给出 R22 帧序列（`t/top/h/op`），`op≥1` 之后 `top` 不得再变。后端分段看 `~/.hermes/cache/scratch/anser-probe` 对应 profile 的 `logs/anser.log` 里 `mail_page.fast path=folder total/reps/agg/data`。

同样四条命令在 12-08 跑出的结果见 `docs/DEVELOPMENT_STATUS.md` 顶部「文件夹专用分页路径与隐藏窗口 WKWebView 实测」。
