# 列表预览生成与失败退避（2026-12-07）

## 结论

预览补全从「整条停用」改为**受控补全**：一次补全只开一条 IMAP 连接、拿文件夹闸门（`try_lock`，同步持锁时直接返回 0）、按 512/4096 两批 FETCH 取正文，取不到正文的邮件写入 `preview_retry` 持久退避账本（无正文 5 分钟→3 天，未应答 1 分钟→1 天），退避期内 `pending_previews` / `pending_recent_previews` / 同步 sweep 的 `preview_missing` 都不会再为它发 FETCH。字符集解码补上「CONTENT-TYPE 头作为 charset 线索」和「无 charset 头的 GB18030 / GBK 8bit 正文」两条路径。

## 基线红灯（修复前）

命令与证据（完整日志 `~/.hermes/cache/scratch/anser-preview/red-baseline.log`）：

```text
cargo test --manifest-path src-tauri/Cargo.toml --lib preview_fixture -- --nocapture --test-threads=1
exit 101 · 0 passed / 3 failed
[preview-red-a] pending=1 filled=0 preview=""      # backfill_previews 直接 return Ok(0)
[preview-red-b] preview_retry table exists=false    # 没有失败账本
[preview-red-c] gb18030 preview=None                # 无 charset 头的 GB18030 正文整条丢弃
```

夹具账号 `preview-red-a` / `preview-red-b`，文件夹 `INBOX`，1 封合成邮件；不含真实邮件或凭据。

## 具体缺陷

| 编号 | 缺陷 | 证据 |
| --- | --- | --- |
| D1 | `backfill_previews` 被硬编码为 `return Ok(0)`，历史空预览永远不会补上 | 红灯 A：pending=1、filled=0、preview="" |
| D2 | 预览失败没有持久账本，取不到正文的邮件每 40 秒被重取一次并逐封记日志（`PROJECT.md` 记录 300 行日志里 256 行同一条） | 红灯 B：无 `preview_retry` 表 |
| D3 | `backfill_rows` 批答后再逐封重问、末尾再扫一遍 leftovers：25 封的批次最多 75 次 FETCH，实测「请求 20 封／应答 80 条／0 封补上」 | 修复前代码逐封 `uid_fetch` + leftovers 循环 |
| D4 | `backfill_recent_previews` 不检查同步状态、不拿文件夹闸门，每封/每个文件夹各开连接抢写锁，列表查询 0.3s→3–12s | 旧实现 `backfill_rows` 每次调用 `credentials + imap_session` |
| D5 | 纯 8bit 中文正文（GB18030/GBK，正文切片不带 charset 头）被 UTF-8 解成替换字符后整条丢弃 | 红灯 C：preview=None |

## 修复

- 新增 `src-tauri/src/preview_backoff.rs`：`preview_retry` 表（账号/文件夹/来源主键，attempts、next_attempt_at、last_kind），退避阶梯 `empty = 5/30/120/360/1440/4320 分钟`、`error = 1/5/15/60/240/1440 分钟`，成功后删除记录；`SCHEMA_VERSION` 20261204 → 20261207。
- `store.rs`：`pending_previews` / `pending_recent_previews` 过滤 `next_attempt_at > now`；`set_preview_in` 成功即清退避；所有写入仍走 `tidy_preview`。
- `network.rs`：
  - `backfill_previews`：`sync_progress().active` / `sync_cancelled()` 直接返回 0；进程内 `PREVIEW_BUSY` CAS 只允许一个补全；`folder_gate.try_lock()` 失败立即返回 0（不碰 Keychain、不开连接）；成功路径为「一次 EXAMINE + 最多两批 FETCH + 一个 IMMEDIATE 事务」。
  - `backfill_pending_with_session`（夹具入口）：批答里「答了正文但没有可读内容」= `empty` 退避；「没答正文属性」才逐封重问一次（上限 8 封），仍没有则 `error` 退避；日志只汇总一行。
  - `backfill_recent_previews`：同样的同步/并发闸门，连接按需打开（所有文件夹都被同步占着时一条连接都不开），跨文件夹复用同一会话。
  - `sync_header_batch`：新邮件/升级邮件生成预览时带 CONTENT-TYPE 字符集线索；无正文记 `empty` 退避，有正文清退避；已入库缺预览的分支同样带线索并按退避过滤。
  - `snippet_text_with`：分批解码时优先用切片内的 `charset=`，其次用同批 FETCH 的 CONTENT-TYPE 头；两者都没有且不是合法 UTF-8 时按 GB18030/GBK 解一次（替换字符回退 UTF-8 截断）。`snippet_from_response` 同样从 `BODY[HEADER]` 取字符集线索。
- `remote.rs`：`preview_missing` 先查退避，未到期直接返回 false，同步 sweep 不再重取。
- `App.tsx`：40 秒轮询保持停用（不恢复旧空转任务），打开文件夹的 `backfill_folder_previews` 使用新的受控补全。

## 夹具回归（一条命令复跑）

```text
cargo test --manifest-path src-tauri/Cargo.toml --lib preview_fixture -- --nocapture --test-threads=1
cargo test --manifest-path src-tauri/Cargo.toml --lib preview_backoff -- --test-threads=1
```

修复后（日志 `~/.hermes/cache/scratch/anser-preview/green-final.log`）：

```text
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 564 filtered out; finished in 0.64s
EXIT=0
test result: ok. 1 passed; 0 failed; ... (preview_backoff 阶梯与封顶)
```

完整 lib（`~/.hermes/cache/scratch/anser-preview/lib-full-final.log`）：`547 passed / 13 failed / 10 ignored`（exit 101）。13 项失败与父卡基线（`anser-sync/lib-full-final.log`）逐项同名，新增失败 0；`preview_fixture` 6 项与 `preview_backoff` 1 项全部通过。

场景与实测输出（全部隔离临时库 + 进程内合成 IMAP4rev1 服务器）：

| 场景 | 断言与实测 |
| --- | --- |
| 新邮件（header-only 同步入库） | 6 封全部入库；预览分别解出 `Please quote 2x20GP IZMIT.` / `请查收报关单，船期已确认。` / `Merhaba, Çağla AKSU.` / `您好，附件是报关单和箱单。` / `中文附件已核对` / `装箱单与发票已附上，请核对。`；无写命令（STORE/EXPUNGE/COPY/MOVE/APPEND） |
| 历史空预览 | `requested=6 filled=6 unreadable=0 unanswered=0`，仅 1 次 UID FETCH（512/4096 两批中的第一批已带回全部正文，第二批自动跳过） |
| 失败退避 | 首轮 `filled=1 unreadable=1 unanswered=1`、共 3 次 FETCH（2 批 + 1 次单封重问）；`uid2 attempts=1 due_in=300s`、`uid3 attempts=1 due_in=60s`；`pending_now=0`；真实 sweep 第二轮 `text-fetches=0`（只剩 `UID FETCH 1,2,3 (UID FLAGS)`）；把 `next_attempt_at` 拨回过去后 `pending=2` 恢复重试 |
| 中文与多 charset | utf-8 / gb18030 / windows-1254 / base64 UTF-8 / quoted-printable / gb2312 multipart 六种均解出预期正文；每个预览断言无 U+FFFD、无 `Content-Type:`/`Content-Transfer`/`boundary=`/`NextPart`/`multipart`/`SGVsbG8`、不以 `--` 开头 |
| 同步并发 | 同步持锁时 `backfill_previews` / `backfill_recent_previews` 均 `Ok(0)`，IMAP 连接计数 0；真实 `sync_imap_scope` 跑到 EXAMINE 时主线程 `gate.try_lock()` 失败、补全返回 0；同步结束后同一批历史空预览正常补上 |

## 真实库只读范围（未写入）

`sqlite3 -readonly "file:…/dev.maildesk.desktop/mail.sqlite3?immutable=1"`（5.5G）：

- 330,707 封消息 / 364,838 条活动来源；空预览 133,061 封（按文件夹：Jevon 72,595、Teemo 49,732、Direct 22,257、Marketing 6,725、SOA 4,364、Poland 1,578、INBOX 22、`&XfJT0ZAB-` 5、Sent 1；同一封可能被多个来源计数）。
- 含 MIME 结构/边界的脏预览 0；预览含 U+FFFD 0；`preview_retry` 表尚不存在（旧版 App 未运行新代码）。
- 未打开、未启动、未操作用户 App；未写生产库；未登录真实 IMAP、未发真实邮件。

## 未验证 / 边界

- 真实 IMAP 服务端（腾讯企业邮/QQ 邮箱）上的预览补全与退避到期重试未执行：需要 Keychain 凭据并会与用户正在运行的 App 争用账号连接，按卡面列为阻塞；本卡只证明协议与落库行为。
- 原生 UI / 装机 / push / 云端构建未验证。
- `cargo fmt` 顺带格式化了 HEAD 中既有的 4 个无关文件（conversation/paging/sync_failures/translation，纯换行，无语义变化），使 `cargo fmt --check` 恢复通过。

## 复跑与日志位置

- 夹具红灯：`~/.hermes/cache/scratch/anser-preview/red-baseline.log`
- 夹具绿灯：`~/.hermes/cache/scratch/anser-preview/green-final.log`
- 退避单测：`~/.hermes/cache/scratch/anser-preview/backoff-unit.log`
- 全量 lib：`~/.hermes/cache/scratch/anser-preview/lib-full-final.log`
