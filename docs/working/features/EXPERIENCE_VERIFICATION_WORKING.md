# 隔离体验验证与构建证据（2026-12-07）

卡：`t_769123fe`（父卡 `t_be0316a7`）。本卡由 default（婉宜）作为唯一写手执行，严格静默隔离：未启动、未操作、未终止用户桌面实例；未写生产库；未访问真实 IMAP；未装机、未发布、未 push。

## 结论

- **自动项全绿**：分页 24/0、同步夹具 7/0、预览夹具 6/0、退避单测 1/0、网络 55/0；完整 lib 547/13/10 与基线 13 项逐项同名（新增 0）；前端 jsdom 590/2（1 个失败文件，新增失败文件 0）。
- **真实界面：未完成 / 阻塞**。严格隔离下没有无头运行生产 WKWebView 的通道；启动到真实列表绘制、搜索、切文件夹、三封对话完整打开、R22 连续五帧均**未执行**。SQL 计时、`boot.first-refresh`、jsdom 与 Chrome 预览都不能冒充 WKWebView 绘制或真机证据。
- **构建**：`pnpm build` 一次（含 `check:ui` / `check:i18n` / `tsc -b`），结果见「构建」节；未做 Tauri 打包、签名、装机。

## 环境与数据范围

| 项 | 值 |
| --- | --- |
| 机器 | macOS 27.3（26C5056a），arm64，10 逻辑核 |
| 工具链 | rustc / cargo 1.96.0，node 26.8.1，pnpm 10.28.0 |
| 源码 | `/Users/russospencer/dev/anser`，分支 `local/personal-build`，验证起点 HEAD `1dc3d9e`，证据/脚本提交 `77b0019`（未 push） |
| 已装 App | `/Applications/雁信.app` 0.1.55，`Contents/MacOS/anser` mtime 12-04 15:36:52、签名 15:39:13；**验证期间未运行**（`pgrep` 无进程、`lsappinfo` 无条目），本轮修复未装机 |
| 真实库 | `~/Library/Application Support/dev.maildesk.desktop/mail.sqlite3`，5.5 GB，mtime 12-04 15:47；只用 `file:…?immutable=1` 只读 |
| 库规模 | 330,707 封消息 / 364,838 条活动来源 / 46,220 个对话；空预览 133,061；MIME/边界脏预览 0；预览含 U+FFFD 0；旧版 App 库中 `preview_retry` 表不存在（新代码未运行） |

## 体验基线（红灯）与具体缺陷

### 生产日志里的真实基线（0.1.55，12-04，只读日志）

来源：`~/Library/Application Support/dev.maildesk.desktop/logs/anser.log`（最后一批启动 15:39:44，最后写入 15:47:15）。

| 阶段 | 实测 |
| --- | --- |
| `启动计时：打开数据库与建表` | 9–43 ms |
| `雁信 0.1.55 启动完成，主窗口已显示` | 开库后同秒 |
| `boot.first-refresh` | 104–176 ms（前端发起首刷，**不是**绘制完成证据） |
| 稳态 `mail_page.seg` 查询 | 106–477 ms（`mode=Conversations`，`cache=-1048576`，`temp_store=2`） |
| 异常写入停顿 | `邮件头批量收取完成：4 封，网络 87ms，解析写入 127988ms`（15:46:15），与预览补救/同步争用写锁一致 |

这不是新构建的 UI 证据，只用于记录「修复前用户实际看到的阶段数字」。

### 代码审查发现的体验缺陷（未改代码）

| 编号 | 缺陷 | 证据 |
| --- | --- | --- |
| D6 | 对话滚动节点取错：`conversation-reader.tsx` 四处把 Radix `[data-slot="scroll-area"]` **Root** 当滚动节点（`:749` alignNewest、`:813` bottom、`:841` jumpTo、`:930` changed）。`.reader-scroll{overflow:hidden}`（`src/index.css:1243`），真正可滚的是 `[data-slot="scroll-area-viewport"]`（`src/components/ui/scroll-area.tsx` 把 `viewportRef` 交给 Radix Viewport；Radix Viewport 设 `overflow: scroll`）。因此这些 `scrollTop/scrollHeight` 写入都是空操作；`alignNewest` 只能每帧 `scrollIntoView` 重试最多 600 帧，符合「打开时跳几下」的复现描述 | `conversation-reader.tsx:748-766, 813-816, 839-843, 930-968` |
| D7 | `locating` 正常解锁路径走不到：打开对话 `setLocating(true)`（`:899`），只有 `changed()` 的 anchoring 分支（`:958-959`）或 3 秒兜底（`:901`）会清除；但 `jumpTo` 在内容稳定前已把 `anchoring` 置 false（`:839`）。若 ResizeObserver 在置 false 后触发，内容会隐藏到 3 秒兜底。需真机确认实际时序 | `conversation-reader.tsx:899-901, 839, 930-959` |
| D8 | 对话滚动 jsdom 回归在 HEAD 稳定红 2 项（`conversation-reader.test.tsx`）：① 41 封对话测试断言 `scrollTop===24`，实际 0（同 D6）；② 「上一封/最新/下一封」在 jsdom 里 `scrollIntoView is not a function`。两文件自 `c46ddf6` 起未改，非 12-07 三批引入；失败原因是测试没有为当前 `scrollIntoView` 实现提供布局/方法桩，且部分断言仍按旧实现写 | 单独执行 `npx vitest run src/components/conversation-reader.test.tsx` → 2 failed / 2 passed |
| D9 | 预览补救与同步并发抢写锁（生产日志 127,988 ms 停顿）。12-07 预览卡用「同步/全量 sweep/进程内 CAS/文件夹闸门任一忙即返回 0」修，但只在合成 IMAP 夹具验证 | `PREVIEW_BACKOFF_WORKING.md` |

**处置**：D6/D7 需要真实 WKWebView 五帧验收才能确认修法；本卡严格隔离，改 UI 无法验收，按「失败或缺项即未通过」**不盲改、不宣称修复**。R22 在 PROJECT.md 记为 🔁 并写明阻塞。

## 红 → 绿证据（子卡汇总）

| 项 | 基线红灯 | 修复后绿灯 | 数据范围 / 差集 | 日志 |
| --- | --- | --- | --- | --- |
| 分页 | HEAD 6 passed / 12 failed，exit 101；独立全集实际 300、期望 361，缺 61、多 0、重复 0 | 24 passed / 0 failed / 6 ignored，exit 0 | 合成 361/361 全等；真实库副本 46,220 对话 / 232 页，missing 0 / extra 0，有序 ID 全等；另修游标 `instant` serde_json 1 ULP | `~/.hermes/cache/scratch/anser-head-baseline.log`、`anser-preview/lib-full-final.log` |
| 全量同步 | 夹具 4 passed / 3 failed，exit 101：UID 2、9 被误停用；`EXISTS=3` + 空 SEARCH 返回 `Ok(0)` 并 `reconcile([])` | 夹具 7 passed / 0 failed，exit 0；`network::tests` 55/0，exit 0 | 按账号×文件夹 missing/extra 全 0；UIDVALIDITY 8 与 7 不混；删除/部分失败/push 中断/拒绝/空目录均有重试收敛 | `~/.hermes/cache/scratch/anser-sync/red-baseline-final.log`、`green3.log` |
| 预览 | 夹具 0 passed / 3 failed，exit 101：pending=1 filled=0；无 `preview_retry`；GB18030 无 charset 预览 None | 夹具 6 passed / 0 failed，exit 0；退避单测 1 passed / 0 failed，exit 0 | 新邮件 6/6；历史空预览 requested=6 filled=6；退避 `uid2 due_in=300s`、`uid3 due_in=60s`，第二轮 text-fetches=0；6 种 charset 全解出、无 U+FFFD/MIME/boundary 泄漏 | `~/.hermes/cache/scratch/anser-preview/red-baseline.log`、`green-final.log`、`backoff-unit.log` |
| 完整 lib | 13 项既有失败（恢复/清理类，与父卡基线逐项同名） | 547 passed / 13 failed / 10 ignored，exit 101；**新增 0**，失败集合与基线完全一致 | `comm` 差集：new 0 / baseline-now-green 0 | `~/.hermes/cache/scratch/anser-experience/lib-full.log` |
| 前端 jsdom | 与 cargo 并发跑时 574 passed / 18 failed（5 文件），其中 16 项是 5s/15s 超时 | 单独跑 590 passed / 2 failed（1 文件），exit 1；新增失败文件 0 | 2 项为 D8（R22 旧回归），16 项并发超时单独跑全过 | `~/.hermes/cache/scratch/anser-experience/frontend-alone.log`、`frontend-baseline.log` |
| 体验渲染 | 未执行 | **未执行（blocked）** | 无 | — |

> 前端套件当前仍非全绿：失败 2 项是既有 jsdom 回归，不能当 UI 证据，也不能算「体验通过」。脚本以 `known-frontend-failing-files.txt` 锁定失败文件集合，只保证「不新增失败文件」。

## 一条命令复跑

```sh
cd /Users/russospencer/dev/anser
scripts/verify-anser.sh                    # 自动项全跑；UI 渲染 blocked → 退出 2
scripts/verify-anser.sh --automated-only   # 只按自动项判定；全绿退出 0
scripts/verify-anser.sh --skip-full        # 跳过完整 lib（约 2.5 分钟）
scripts/verify-anser.sh --build            # 自动项通过后构建一次（pnpm build）
scripts/verify-anser.sh --data             # 额外只读统计真实库（immutable=1，约 20s）
```

- 日志目录：`~/.hermes/cache/scratch/anser-verify/<时间戳>/`（`summary.txt`、每步 `.log`、`exit-codes.txt`、`lib-failures-{actual,new,gone}.txt`、`frontend-failing-*.txt`）。
- 退出码：`0` 自动项全绿；`1` 有红/新增失败；`2` 自动项全绿但真实 UI 渲染 blocked（本卡当前状态）。
- 基线清单：`scripts/verify/known-lib-failures.txt`（13 项）、`scripts/verify/known-frontend-failing-files.txt`（1 个文件）。
- 脚本只接受「新增失败为 0」；任何缺项、命令失败或基线清单缺失都会判红。

本次实跑（HEAD `1dc3d9e`，日志目录 `~/.hermes/cache/scratch/anser-verify/20261207-final/`）：

```
[verify] paging exit=0 pass            24 passed / 0 failed / 6 ignored
[verify] sync exit=0 pass              7 passed / 0 failed
[verify] preview exit=0 pass           6 passed / 0 failed
[verify] preview_backoff exit=0 pass   1 passed / 0 failed
[verify] network exit=0 pass           55 passed / 0 failed
[verify] lib_full exit=0 pass          raw_exit=101 known_failures=13 new=0
[verify] frontend exit=0 pass          raw_exit=1 known_failing_files=1 new=0（590 passed / 2 failed）
[verify] ui_render=blocked
[verify] real_data: messages=330707 sources_active=364838 empty_preview=133061
[verify] build exit=0 pass             ✓ built in 2.60s
[verify] result=PASS（automated-only；真实 UI 渲染仍为 blocked）  SCRIPT_EXIT=0
```

不加 `--automated-only` 时同一份证据以退出码 `2` 结束（自动项绿、真实 UI 渲染 blocked），见「退出码」说明；本卡不以 `2` 冒充通过。

## 构建（只构建一次）

`scripts/verify-anser.sh --build` 在自动项全绿后执行一次 `pnpm build`（`check:ui` → `check:i18n` → `tsc -b` → `vite build`）：

- 退出码 **0**；`vite` 输出 `✓ built in 2.60s`；`dist/index.html` mtime `2026-12-07 18:17:43`。
- 构建日志：`~/.hermes/cache/scratch/anser-verify/20261207-final/build.log`。
- 未运行 `tauri build`、未签名、未装机；构建产物未替换 `/Applications/雁信.app`。

## 真实库只读统计（`--data`）

```
db=~/Library/Application Support/dev.maildesk.desktop/mail.sqlite3 mode=immutable
messages=330707
sources_active=364838
empty_preview=133061
```

命令只对 `file:…?immutable=1` 执行 `COUNT(*)`，不写库、不取写锁；空预览口径为 `coalesce(json_extract(data,'$.preview'),'')=''`。

## 脱敏与只读

- 真实库：`sqlite3 "file:…?immutable=1"`，不取写锁、不改库；只输出计数与脱敏分布。
- 夹具：进程内合成 IMAP4rev1 服务器，账号 `uid-fixture-*` / `preview-*`，文件夹 INBOX/Archive，邮件正文为合成字符串；无真实地址、主题、凭据、令牌。
- 日志：只保留 UID、文件夹名、计数、测试名；不写入密码、OAuth、真实邮件内容。
- 未读取 Keychain，未登录真实 IMAP，未发信。

## 阻塞 / 未验证（不作通过结论）

1. **真实界面体验**：启动到真实列表绘制、搜索、切文件夹、三封对话完整打开、R22 连续五帧——全部未执行。原因：本机没有无头运行生产 WKWebView 的通道；唯一真实通道是启动 GUI App，会出现在用户桌面，违反本卡「严格静默隔离、禁止启动/操作用户桌面实例」；改签名/改标识另建隐藏实例也不满足「固定签名、生产 WKWebView、真实界面」条件。
2. **真实服务端 UID 对账与预览补全**：需要 Keychain 凭据并会与用户 App 争用同账号连接；未执行。
3. **装机 / 发布 / push / 云端构建**：未执行；按卡面需另行确认、审批与备份。
4. **D6/D7 未修**：需先建立可验收的真实 UI 通道，再做修改与五帧验证。
