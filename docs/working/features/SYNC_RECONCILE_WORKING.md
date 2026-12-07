# SYNC-RECONCILE 工作点：全量同步与中断恢复（2026-12-07）

卡：`t_198b85fc`（父卡 `t_be0316a7`，分页子卡 `t_1f252c58` 已交付）。分支 `local/personal-build`，基线 `b098e99`。

判据不是"总数相等"，而是**按账号 × 文件夹对照服务端 UID 集合与本地活动来源 UID 集合**；任何不完整轮次不得产出"完整 reconcile"结论。全部实验只读写临时目录的隔离库；未登录真实服务端、未写生产库、未启动或操作用户 App。

## 合成 IMAP 协议夹具（一条命令复跑）

新增 `src-tauri/src/sync_uid_fixture.rs`：进程内 TCP IMAP4rev1 子集服务器，按命令形状应答（不依赖固定 transcript），支持两账号、多文件夹、UIDVALIDITY、服务端删除、单封/标记回读拒绝、空 SEARCH 与 push 中断。每个场景打印一行：

```
[uid-reconcile] <stage> account=<id> folder=<name> validity=<n> server=<n> local=<n> missing=<n> extra=<n>
```

命令：

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib sync_uid_fixture -- --test-threads=1 --nocapture
```

输出只含夹具账号 id、文件夹名（INBOX/Archive）和 UID 数字，无业务邮件、地址或凭据。

## 基线红灯（修复前，`HEAD` 源码 + 新夹具）

- 命令：同上。
- 退出码 **101**，`4 passed / 3 failed`。日志 `~/.hermes/cache/scratch/anser-sync/red-baseline-final.log`。
- `partial_failure_never_vouches_for_a_complete_reconcile`：旧实现标记回读被服务器拒绝后只 `break`，仍用过期快照 reconcile；本地 `[1,2,3]` 变为 **`[1,3,4]`**（UID 2 被误停用）。
- `push_interrupt_never_reconciles_the_stale_snapshot_then_retry_converges`：旧实现 flags 回读遇到 push 只 `break`，未置 partial；本地 `[9,12,13]` 变为 **`[12,13]`**（UID 9 被误停用）。
- `empty_search_with_messages_never_erases_the_folder_sources`：`EXISTS=3` 而 `UID SEARCH ALL` 为空时，旧实现返回 **`Ok(0)`** 并 `reconcile([])`，会把该文件夹全部来源停用。
- 同轮 `network::tests` 另有 3 项既有红（`a_push_between_body_downloads...`、`explicit_full_scope...`、`recovered_directory...`），与父卡基线一致；不算本夹具引入。

## 修复内容

1. `src-tauri/src/network.rs` 旧邮件状态回读：
   - `should_yield()` 命中时置 `partial = true` 并记录日志，不再只用过期快照 reconcile。
   - flags / 日期 FETCH 失败：`is_transport_failure` → 返回错误结束本轮（失步连接不得再发命令）；协议层拒绝/解析失败 → `partial = true`，跳过本文件夹剩余回读且不 reconcile。
   - 批量 flags 回读的 yield / 时间预算让出改为 `any_partial = true` + `sync-backlog=1`（不再声称本轮完整）。
2. `src-tauri/src/network.rs` 空目录分支：新增 `EMPTY_SEARCH_WITH_MESSAGES`，`EXISTS > 0 && UID SEARCH 为空` 视为目录矛盾，隔离文件夹、保留全部来源，绝不 `reconcile([])`。
3. `src-tauri/src/store.rs::folder_uids`：隔离中的文件夹返回空可用集，与 `source_available` 口径一致；恢复时必须重新下载、重新核对身份后才 `restore_folder_trust`（修 `recovered_directory_refetches_identity_before_resuming_current_intents`）。
4. 测试：`explicit_full_scope_includes_junk_and_online_scope_uses_headers_only` 接受批量 header 抓取（`BODY.PEEK[HEADER.FIELDS ...]`，实现已批量化性能优化），并给关键断言补命令日志，失败时可直接看实际 IMAP 命令。

## 修复后绿灯

- 夹具：退出码 **0**，`7 passed / 0 failed`，日志 `~/.hermes/cache/scratch/anser-sync/green3.log`。差集输出（节选，每行 missing/extra 必须为 0）：
  - `baseline uid-fixture-a INBOX validity=7 server=4 local=4 missing=0 extra=0`
  - `baseline uid-fixture-a Archive validity=3 server=2 local=2 missing=0 extra=0`
  - `baseline uid-fixture-b INBOX validity=7 server=1 local=1 missing=0 extra=0`
  - `baseline uid-fixture-b Archive validity=3 server=3 local=3 missing=0 extra=0`
  - `uidvalidity uid-fixture-rollover INBOX validity=8 server=4 local=4 missing=0 extra=0`（validity 7 集合为空，未混入）
  - `deletion uid-fixture-delete INBOX validity=7 server=2 local=2 missing=0 extra=0`（UID 2 来源失效，原始 MIME 字节保留）
  - `partial-incomplete local=[1,2,3,4]`；`partial-retry server=3 local=3 missing=0 extra=0`
  - `push-interrupted local=[9,12,13]`；`push-retry server=3 local=3 missing=0 extra=0`
  - `empty-search active_sources=3 quarantined=true`；`empty-search-retry server=3 local=3 missing=0 extra=0`
  - `rejected-fetch local=[1]`（本轮报错、不写服务器）；`rejected-retry server=2 local=2 missing=0 extra=0`
- 定向回归：`cargo test --manifest-path src-tauri/Cargo.toml --lib -- sync_uid_fixture network::tests:: --test-threads=1` → 退出码 **0**，`62 passed / 0 failed`（network 55 + 夹具 7）。
- 全量 lib：`cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1` → 退出码 101，`540 passed / 13 failed / 10 ignored`，日志 `~/.hermes/cache/scratch/anser-sync/lib-full-final.log`。与父卡基线（530/16/10）相比：**新增失败 0**，3 项 network 由红转绿，剩余 13 项失败集合与基线完全一致（恢复/清理类，归其他子卡）。

## 真实库只读数据范围（不等同于服务端对账）

`sqlite3 "file:$HOME/Library/Application Support/dev.maildesk.desktop/mail.sqlite3?immutable=1"` 只读，5.5G，不取锁、不写库：

- 账号 1 个；文件夹 12 个；`sources` 365,025 行；`folder_health` 0 行、`sync_failures` 0 行。
- 脱敏分布（系统文件夹留名，自定义文件夹编号）：

| folder | validity | sources | active | max_active_uid |
| --- | --- | --- | --- | --- |
| INBOX | 2 | 3908 | 3725 | 172425 |
| custom#12 | 102 | 129581 | 129581 | 206084 |
| custom#6 | 103 | 180273 | 180269 | 230741 |
| custom#4 | 113 | 32171 | 32171 | 85762 |
| custom#7 | 105 | 7800 | 7800 | 11363 |
| custom#10 | 110 | 6075 | 6075 | 9681 |
| custom#8 | 108 | 3542 | 3542 | 17066 |
| custom#3 | 1 | 1523 | 1523 | 2239 |
| custom#9 | 107 | 129 | 129 | 252 |
| custom#1 | 3 | 3 | 3 | 74 |
| custom#2 | 6 | 11 | 11 | 68358 |
| Sent | other | 9 | 9 | — |

观察项（未判定为缺陷）：`Sent` 的 9 个 `remote_id` 不是 `validity:uid` 形态（历史/派生来源）；INBOX 有 183 个来源已失效（3,725/3,908），属正常删除历史。二者都没有产生隔离或待处理同步失败。

## 阻塞（不作通过结论）

- **真实服务端 UID 集合同步对账未执行**：需要读取 Keychain `anser-credentials-key-v2` 并登录真实 IMAP 只读会话；该会话会与用户正在运行的雁信 App 争用同一账号连接（服务商并发/IDLE 限制），无法证明"不影响用户"，因此按卡面列为阻塞，不以本地库统计冒充服务端一致。
- 真实 UI、装机、发布、push、云端构建均未验证；本卡只做本地代码与合成协议回归。
