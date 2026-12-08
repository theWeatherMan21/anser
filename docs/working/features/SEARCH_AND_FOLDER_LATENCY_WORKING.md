# 搜索与文件夹范围延迟修复工作点（2026-12-08）

## 背景

- 12-08 隐藏窗口实测（生产 WKWebView 引擎，`ANSER_HIDDEN_UI=1`）：3 字符搜索 8.8 秒（结果 0 行）、180k 封大夹首轮点击 13.7 秒。
- 卡面要求：不得用 SQL 指标冒充真机证据、不得改变匹配语义、修复前后都要 bench 对照（结果集一致性 + 耗时）。

## 根因（实读代码 + `EXPLAIN QUERY PLAN` + 计时）

1. **检索谓词从全库起步**（`src-tauri/src/search.rs` `predicate`）。旧写法
   `WHERE instr(lower(CASE …),lower(?))>0 AND rowid IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?10 …)`，
   执行计划是「从 `conversation_members` 全表驱动 → 逐行回表 `search_documents` → 对每一行算 `lower(全文)`」，
   33 万行全部过一遍。冷缓存 `bench_real_search` 的 `Nor` 6.7 秒；应用日志 12-02 17:36–17:45 记录 8.7–14.3 秒。
   `search_fts` 是 `tokenize='trigram'`，MATCH 本身是子串命中，但只被当成「候选加速器」，没有决定驱动顺序。
2. **夹内搜索还有第二段：覆盖率**（`paging.rs` `body_coverage`）。它描述「本范围里本机有没有正文」，
   不跟检索词走，于是 `?2=''` 时从账号下整张 `search_documents`（33 万行）起步，逐行展开
   `trusted_sources` 视图（内含 `NOT EXISTS(folder_health)`）。同机同库实测 **11.6 / 15.4 / 2.4 秒**（三次）。
   「3 字符搜索 8.8 秒」的主体就是这一段。
3. **跨夹次级集合逐行回表**（`paging.rs` `FOLDER_SECONDARY_SQL`）。旧写法
   `FROM sources s INDEXED BY sqlite_autoindex_sources_1 JOIN search_documents d … JOIN conversation_members cm …`，
   对 18 万封的夹（Jevon `180,273` 条来源）逐行回表，只为找出 **35 封**「主来源在别处、本夹有次级来源」的邮件。
   实测 0.85–2.6 秒（温）、冷缓存 13.7 秒。

## 本轮改动

| 位置 | 改动 |
| --- | --- |
| `search.rs` `predicate` | 索引分支改为 `listing.id IN (SELECT mail_id FROM search_documents JOIN (FTS 命中 rowid ∪ fts_safe=0) cand ON cand.rid=search_documents.rowid WHERE instr(lower(字段),lower(?))>0)`：FTS 只负责收窄候选，`instr` 仍逐行做最终判定，语义不变；短查询（<3 字符）与 NUL 输入仍走原来的全表判定。 |
| `paging.rs` `body_coverage` | 服务器文件夹范围改从 `(account_id,folder,active,mail_id)` 覆盖索引起步的本夹成员集合（`SELECT DISTINCT s.mail_id …`），并把已由成员集合表达的文件夹 `EXISTS` 换成 `1=1`；只在 `readable_all`（没有隔离源）时做，锚点不匹配就退回原 SQL。单夹只写 `s.folder=?9`（带 OR 前缀时规划器会退化成按 `active` 扫 36 万行）。 |
| `paging.rs` `FOLDER_SECONDARY_SQL` | 改为「本夹 sources 覆盖索引 ∖ 主来源=本夹」的纯索引差集，只对差集回表取 `instant`/`root`。 |
| `store.rs` `Store::new` | 缺 `sources_account_folder(account_id,folder,active,mail_id)` 时建一次（365k 行约 0.4 秒）；用 `pragma_index_list` 判断，不重跑整段 schema DDL。 |
| `paging.rs` `bench_real_search` | 新增 `ANSER_BENCH_VIEW`（默认 local，爹地实际搜索走 all）、`ANSER_BENCH_REMOTE_FOLDER`（侧栏服务器文件夹，`folder_scan_scope` 只认它）；打印 `folder_fast_path` 与 `matched`，避免拿本地文件夹冒充服务器夹。 |
| `paging.rs` 覆盖率单测 | `coverage_and_trusted_visibility_…` 增加「同一封邮件在同一文件夹有两条活跃来源」断言：覆盖率只算一次。 |

## 证据

### 1. SQL 级集合对照（真实库副本 `immutable=1`，330,707 行）

| 检索词 | 暴力 `instr` 行数 | 新谓词 vs 暴力 | 新 SQL 耗时 | 暴力耗时（首词含冷读） |
| --- | --- | --- | --- | --- |
| Nor | 5,718 | 全等（missing 0 / extra 0） | 0.013 s | 7.71 s |
| MERSIN | 29,660 | 全等 | 0.114 s | 0.51 s |
| terramar | 790 | 全等 | 0.016 s | 0.54 s |
| 26107505 | 74 | 全等 | 0.000 s | 0.46 s |
| the | 7,791 | 全等 | 0.006 s | 0.51 s |
| north | 206 | 全等 | 0.001 s | 0.52 s |
| invoice | 252 | 全等 | 0.000 s | 0.49 s |
| 船期（2 字符，走非索引分支） | 159 | 全等 | 分支未改 | 0.47 s |

### 2. release bench `mail_page`（view=all，`bench_real_search`）

| 词 | 修复前（冷/温） | 修复后（冷/温） |
| --- | --- | --- |
| Nor | 3.60 s / 180 ms | 0.62 s / 166 ms |
| 26107505 | 379 ms / 121 ms | 316 ms / 97 ms |
| terramar | 425 ms / 145 ms | 367 ms / 121 ms |

### 3. 夹内搜索（Teemo 夹 129,581 条来源，同一副本）

- 覆盖率 SQL：账号全扫 + 视图 **11.6 / 15.4 / 2.4 秒** → 成员集合 **0.16 / 0.22 / 0.24 秒**；返回值同为 `127,814`。
- 端到端 `mail_page`（含检索谓词）：修复前 17.6 s 冷 / 443 ms 温（分段 query 5.3 s + rows 11.2 s）；
  修复后 8.8 s 冷 / 0.29–1.7 s 温（本轮测量时机器 load average 4.6–7.6，波动大，取 SQL 级数据为准）。

### 4. 文件夹路径（Jevon 夹 180,273 条来源，`mail_page.fast path=folder`）

| 指标 | 旧 SQL | 新 SQL |
| --- | --- | --- |
| reps（候选枚举，含次级集合） | 4,017 ms | 964 ms |
| agg / data | 4,282 / 4,299 ms | 1,677 / 1,696 ms |
| 次级集合 SQL（单独计时） | 0.85–2.6 s（冷 13.7 s） | 0.063–0.076 s |

> 同一进程首轮 `snapshot` 段 7.2–7.9 秒是冷启动侧栏统计（四个全表统计，与文件夹无关），单列为未完成项。

### 5. 套件

```sh
cd /Users/russospencer/dev/anser
CARGO_TARGET_DIR=~/.hermes/cache/scratch/anser-target-idx \
  cargo test --release --manifest-path src-tauri/Cargo.toml --lib paging:: -- --test-threads=1
CARGO_TARGET_DIR=~/.hermes/cache/scratch/anser-target-idx \
  cargo test --release --manifest-path src-tauri/Cargo.toml --lib search::
ANSER_VERIFY_TARGET=~/.hermes/cache/scratch/anser-target-idx scripts/verify-anser.sh --skip-full
```

- `paging::` 28 passed / 0 failed / 7 ignored（exit 0，含新增重复来源覆盖率断言）。
- `search::` 5 passed / 0 failed（exit 0，含 `nor` / `NOR` / `north` / `rth` 子串用例，逐项与旧 `instr` 语义对照）。
- `verify-anser.sh --skip-full`：paging / sync / preview / preview_backoff / network 全 exit 0；前端 raw exit 1 但 3 个已知失败文件、新增 0；`result=INCOMPLETE（真实 UI 渲染 blocked）`，退出码 2（脚本设计如此）。

### 6. 复跑命令

```sh
# 全局搜索（爹地实际口径）
ANSER_BENCH_DIR=~/.hermes/cache/scratch/anser-bench ANSER_BENCH_VIEW=all \
ANSER_BENCH_WORDS='Nor,26107505,terramar' \
CARGO_TARGET_DIR=~/.hermes/cache/scratch/anser-target-idx \
  cargo test --release --manifest-path src-tauri/Cargo.toml --lib bench_real_search -- --ignored --nocapture

# 夹内搜索 + 侧栏服务器文件夹
ANSER_BENCH_DIR=~/.hermes/cache/scratch/anser-bench ANSER_BENCH_VIEW=all \
ANSER_BENCH_REMOTE_FOLDER='Teemo &fsQ-' ANSER_BENCH_ACCOUNT=<账号 id> \
ANSER_BENCH_WORDS='nor,terramar' …（同上）

# 文件夹专用路径（folder_fast_path=true 才算测到）
ANSER_BENCH_DIR=… ANSER_BENCH_FOLDER='<夹>' ANSER_BENCH_REMOTE_FOLDER='<同一个夹>' \
ANSER_BENCH_ACCOUNT=<账号 id> ANSER_BENCH_WORDS='' …（同上）
```

## 部署（2026-12-08 17:20）

- 构建：`pnpm tauri build --bundles app`（exit 0），HEAD `7fb7e47`、工作树干净。
- 备份：`~/.hermes/backups/anser-20261208-172008`（替换前的 0.1.55 包）。
- 装机：`/Applications/雁信.app`，二进制 `12-08 17:20:08`、39,600,416 B；`codesign --verify --deep --strict` 通过。
- 隐藏冒烟：新 profile 启动 25 秒，屏上窗口 `ONSCREEN=0`、进程存活；未开 probe 环境变量故 probe 文件为空（预期）。
- 装机前确认：`pgrep /Applications/雁信.app/Contents/MacOS/anser` 为空，未停止或操作任何他正在使用的实例。
- 二进制内已核实含新 SQL（`cand.rid=…`、`sources_account_folder` 各命中 1 处）。
- 首次启动会为老库补建 `sources_account_folder` 索引（365k 行约 0.4 秒，一次性）。

## 未完成 / 未验证

- **真实 WKWebView 复测未做**：本轮没有重建 dev 包与探针，`clickToRowsMs`/搜索耗时仍只有 bench 与 SQL 级证据；R22 五帧未重采。
- **R22 长对话位移未修**：12-08 探针帧证据显示 36 轮对话 `top 0→253→0`、内容高度 `21,865→851`（渐进塌缩），改法要动 `conversation-reader.tsx` 的滚动节点与内容塌缩时序，需爹地过目后才动。
- **<3 字符检索**仍走逐行 `instr`（trigram 索引下限 3 字符），未优化。
- **冷启动侧栏统计**（`snapshot` 段 5.5–7.9 秒，四个全表统计）未处理；它只影响每次启动后的第一屏，与搜索/切夹无关。
- 装机、push、云端构建未执行。
