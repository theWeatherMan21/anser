# 雁信（Anser）· 项目驾驶舱

> 婉宜 2026-12-01 立。需求来源：爹地 11-30 14:22 → 12-01 17:43 在 Telegram「Mail」群 / local 会话中的 39 条原话。
> **本文件是唯一需求台账。任何需求以本表编号为准，改动后回来改进度列，不许只在聊天里说「做完了」。**

## 0 · 北极星

把开源邮件客户端 Anser（雁信）改成爹地自己天天用的主力邮箱：**Mail 的手感 + 全量本地收件 + 只翻当前这封的 AI 翻译**，在他自己这台 Mac 上点开就能用。

## 0.5 · 协作场所（2026-12-09 变更）

> 爹地 2026-12-09 16:3x 在 Hermes 桌面 bot_room「雁信」讨论串原话：**「把 Telegram 那边停掉，雁信的项目搬到这里来」**。

- 自 2026-12-09 起，雁信的沟通 / 验收 / 讨论 / 回执**全部在本讨论串**进行，不再回 Telegram。
- Telegram 通道停用：`platforms.telegram.enabled=false`（改动前备份 `~/.hermes/config.yaml.bak-telegram-off-20261209`）。
- Telegram Mail 群（`-5490110255`）挂的后台任务 `anser-r22-stats`（PID 63417/63439）已中止——跑 18 分钟零输出，prompt 保留在 `~/.hermes/cache/scratch/anser-r22-stats-prompt.md`，需要重跑时从卡 `t_be0316a7` 发起。
- cron「48h双群推进」(`ee91a387dec2`) 已 pause（它按 Telegram 群做 OWED 播报，通道停后无意义）。
- 看板卡不搬：`t_be0316a7`（在推·blocked）、`t_769123fe`（隔离验证·blocked）、`t_962778df`（知澜独立验收·todo）继续有效，只是讨论场所改为本讨论串。

## 1 · 事实基线（2026-12-07 18:1x 实读）

| 项 | 值 |
|---|---|
| 源码 | `~/dev/anser`（12-01 18:0x 从 `~/.hermes/cache/scratch/anser-audit/anser` 迁出） |
| 自有仓 | `https://github.com/theWeatherMan21/anser`（fork，origin） |
| 上游 | `https://github.com/ansermail/anser`（upstream，分叉点 `ed87ed2`） |
| 版本 | `0.1.55`（package.json / tauri.conf.json / Cargo.toml / Cask 四处一致；12-07 三批修复未升版本） |
| 已装 | `/Applications/雁信.app`，**12-14 16:11 重新装机**（HEAD `40a12d6`）：Info.plist 0.1.55，二进制 SHA-256 `2fcefbd0…e5ac46`，二进制 mtime Dec 14 16:09:25，`codesign --verify --deep --strict` 通过（ad-hoc）；旧包备份 `~/.hermes/backups/anser-20261214-161127`（SHA-256 `7477b157…2d582`）；装机时 App 未运行，未触碰用户实例。装机证据 `~/.hermes/evidence/anser-r22-install-2026-12-14/README.txt` |
| 数据库 | `~/Library/Application Support/dev.maildesk.desktop/mail.sqlite3`：372,316 条活动来源（12-11 12:39 实读；12-11 同步补回 7,470 封，见 R08） |
| 本地提交 | 12-07 分页 `b098e99`、同步 `69aad2b`、预览 `1dc3d9e`、证据/脚本 `77b0019`；均未 push |
| 技术栈 | React 19 + TS + shadcn/ui + Tauri 2 + Rust + SQLite |

## 2 · 需求台账

状态口径：✅ 代码落地且有证据 ／ ⚠️ 已实现待爹地真机验收 ／ 🔁 做过但爹地复测仍不过 ／ ❌ 未做

| # | 需求（爹地原话要点） | 提出 | 状态 | 证据 / 卡点 |
|---|---|---|---|---|
| R01 | 审 Anser 源码有没有后门/风险 | 11-30 14:22 | ✅ | 11-30 完成代码审计：无遥测上传、无外联后门；凭据走本地加密库 |
| R02 | fork 到自有 git，从源码着手 | 11-30 14:55 | ✅ | origin=theWeatherMan21/anser；8 个自有 commit |
| R03 | 提交脱敏（不带真实邮件数据/凭据） | 11-30 15:37 | ✅ | 全局 pre-commit hook 生效，提交里无真实单号/口令 |
| R04 | IMAP 登录不上 → 修复 | 11-30 14:49 | ✅ | `8143df1`/`b69b508` 接受 BODYSTRUCTURE 的 NIL 字段（企业邮箱） |
| R05 | 邮件签名从 Mail 搬过来，**图片要显示图片不显示路径** | 11-30 15:37 | ❌ | 应用内签名支持富文本 + 内嵌图片渲染；但**没有任何从 Mail 读取/导入签名的代码**（全仓 grep 不到 `mailsignature` / `~/Library/Mail`），迁移这一步没做 |
| R06 | 规则从 Mail 搬过来，**含生效顺序** | 11-30 15:37 | ❌ | 规则引擎有 priority / stop-on-match；同样**没有 Mail 规则导入器**（`SyncedRules.plist` 无读取代码），迁移没做 |
| R07 | 字体设置从 Mail 搬过来 | 11-30 15:37 | ✅ | `050f286` 正文默认 Helvetica Neue 14（对齐 Mail） |
| R08 | 全量同步：**所有文件夹，不是只有收件箱**，总数要对得上服务器 | 11-30 16:46 / 17:47 / 17:50 / 12-01 10:08 | ⚠️ 12-11 真实对账差集归零，待知澜独立复核 | 12-11 首次真实服务端对账（单连接只读 `LIST→EXAMINE→UID SEARCH`，13 夹）：**缺 7,459 / 本地多 6**。随后用现有同步路径静默跑 5 轮（`ANSER_HIDDEN_UI=1`，屏上窗口 0，未写服务器），复测 **仍缺 0 / 补回 7,459 / 新增缺 1（采样时间差）/ local_only 6→0**。逐文件夹对比在 `~/.hermes/evidence/anser-r08-20261211/r08-compare.json`。**过程缺陷**：前 3 轮各在一个文件夹 `Connection Lost` 提前结束（Jevon → 已发送 → Reports），靠「下一轮重连继续」才收敛——中断根因 12-14 已定位（卡 t_4d75277f）：脱敏协议取证（`ANSER_IMAP_TRACE=1`，隔离副本库 + 规则关闭）两次复现（14:28:06 / 14:45:09）同一形态——实时收件连接在回读已读/星标的 `UID FETCH <500 UID> (UID FLAGS)` 读取响应时收到**服务端 EOF（无 BYE、无 tagged 响应）**，连接才活了 0.8–1.2 秒；53 条连接里 51 条 sweep 连接全部正常 client-drop，只有实时连接被掐 + 1 条未归因的即连即断。修复方案见卡。另：12-11「未写服务器」表述不准确——规则引擎（serverMove）在同步中会对命中邮件执行服务器侧移动，与日常使用行为一致但非零写入 |
| R09 | 拉取失败自动重试：首次失败后 300ms 冷却，重试 10 次仍失败才通知 | 11-30 16:21 | ✅ | `8392a9d` |
| R10 | 同步速度提到 Mail 插件水平（稳定 ~5MB/s、峰值 20MB/s），考虑把插件逻辑内置进 App | 12-01 14:41 / 14:44 | ❌ | 未做。插件基准 `mail_style.py` 实测一次取 5 万封 UID+FLAGS 的速度可复现 |
| R11 | 同步进度条做成 Mail 式：**悬浮覆盖在雁信 logo 上**，显示总数，不许和新邮件按钮贴住 | 12-01 15:19 / 16:17 / 17:43 | ✅ | 0.1.54：`SyncProgress` 加 `round`，新一輪重建進度條並淡入、兩輪之間延遲 1.6s 才隱藏（不再閃跳）；下方新增「已收 X / 伺服器 Y」。待爹地解鎖後目視確認節奏。**12-14 修口径**：爹地截图「已收 373,536 / 服务器 373,527」差 9，根因是本地 `folder=Sent`（发送后落本地、服务器侧已发送叫 Sent Messages 之类）被计入「已收」。`count_local_mail` 改为只数 `server-total:*` 键里出现的服务器文件夹（首次启动无记录时退回全量）；本地「已发送」照常显示在邮件列表。真库快照复核：全量 373,986 − 服务器夹内 373,977 = 9，与差值逐条吻合；「本地和服务器各有一个已发送（同名）」用例 4 个单测全绿（`progress_count_tests`）。`fede9e4`，16:33 装机（SHA-256 `e01cced4…e32da7`，验签 PASS，备份 `anser-20261214-163337`）。**12-14 二次修（多账号边界，知澜 910 夹具复现）**：`server-total:<folder>` 键无账号维度，两账号同名夹互相覆盖（2/1）。键改 `server-total:<账号ID>:<文件夹>`，写侧逐夹退役旧键（防两代键重复求和），读侧兼容旧键（旧键=该夹名下所有账号）。`count_local_mail` 改「账号×文件夹」聚合。夹具 8/8 绿（含知澜 910 复现用例、账号隔离用例、旧键兼容用例）；全量 lib 571 过 / 13 红（与 12-07 基线同名）。注意：本地计数有 60s 缓存、服务器缓存逐夹更新，同步在途两侧数字可能瞬时不同，**不承诺服务器 ≥ 已收**。`c507380`，16:46 装机（SHA-256 `e6b165fe…15d5e`，验签 PASS，备份 `anser-20261214-164642`） |
| R12 | 能手动触发同步 | 12-01 15:48 | ✅ | 顶栏两个按钮：刷新（当前视图）+ 全部文件夹同步（`sync_mail`，所有账号所有文件夹）；账号右键「立即检查收件箱」 |
| R13 | 读信翻译只翻**当前窗口正在读的那一封**正文（占比最大/点过的那封），不翻整个对话 | 11-30 18:03 | ✅ | conversation-reader 只给 `mail.id === readingId` 挂翻译入口 |
| R14 | 写信翻译：正文写 A 语言，工具栏选源/目标语言 → 点翻译 → 正文直接换成目标语言，商务礼貌语气 | 11-30 18:03 | ⚠️ | compose-dialog.tsx:156 已实现；爹地 12-01 10:39 报「点击后没反应」，之后待真机复验 |
| R15 | 修读信翻译报错 | 12-01 10:39 | ⚠️ | translation.rs 有改动，未真机验 |
| R16 | 侧边栏改成 Mail 样子：发件人 / 主题 / 正文预览，行高可调，**最多 4 行正文** | 11-30 18:20 | ✅ | `c0e36b0`；12-01 20:4x 实测各文件夹前 100 行预览覆盖 INBOX 98% / Jevon 97% / Teemo 100% / Direct 100% / Marketing 100% / SOA 99% / Poland 100% |
| R17 | 点开邮件自动跳到**最新那封的最上方** | 11-30 18:20 | 🔁 | `c0e36b0`+`26985ae` 已改；爹地 16:52 仍报「显示的也不是最新的那封」。`b743456` 定位到根因：anchoring effect 拿**点开的那封**当锚点，把视图拉回旧邮件；改为锚定对话流最后一封，并把跳最新的一次性 rAF 重试从 1 帧扩到 20 帧（长对话首帧还没有该节点）。**待真机确认** |
| R18 | 右下角悬浮按钮：一键跳至最新那封回复（跳头部） | 11-30 16:43 | ✅ | `c0e36b0` |
| R19 | 悬浮按钮旁边再加「上一封 / 下一封」，三个都跳到对应邮件头部 | 11-30 18:20 | ✅ | `c0e36b0` |
| R20 | 修「点上一封有时候会弹回来」 | 12-01 09:26 | ✅ | `2084056` scrollIntoView + readingId 失配兜底 |
| R21 | 附件默认折叠，点箭头展开 | 11-30 16:43 | ✅ | `ac28c5e` |
| R22 | 修对话首次打开的渲染闪屏 | 11-30 16:43 | 🔁 12-14 三轮隐藏窗口复测全 PASS、已装机待真机目验 | 12-07 代码审查（未改代码）定位到两处：① `conversation-reader.tsx` 四处把 Radix `[data-slot="scroll-area"]` **Root** 当滚动节点（`.reader-scroll{overflow:hidden}`，真正可滚的是 Viewport），所以 `scrollTop/scrollHeight` 写入全是空操作，`alignNewest` 只能每帧 `scrollIntoView` 重试最多 600 帧；② `jumpTo` 在内容稳定前把 `anchoring` 置 false，`locating` 的正常解锁路径（150ms 稳定计时）走不到，只能等 3 秒兜底。**12-14**：`b595e1f` 修复在隐藏 WKWebView 三轮独立实例全 PASS（判据：揭盖后相邻帧 top/锚点偏差变化 ≤64px，三轮揭盖后 top 一帧未动；证据 `~/.hermes/evidence/anser-r22-20261214/`）；16:11 按 `40a12d6` 装机（`~/.hermes/evidence/anser-r22-install-2026-12-14/`）。剩余：真实库最长对话（2,760 封）经 probe 无法固定流程打开，真机目验靠爹地点开 |
| R23 | 修正文预览乱码 | 12-01 14:13 / 17:43 / **12-02 11:11** | ✅ | 两批：①0.1.54 三处写入口全过 `tidy_preview`（`apply_header_extra`、`!needs_header` 批量分支、header-only ingest），脏预览 0、`preview-sanitized-v7` 置位；②**12-02 另一类乱码**——`�` 满屏，根因是 charset：土耳其/欧洲信是 windows-1254 却按 UTF-8 解、中文正文 512 字节切片切在三字节汉字中间。现在按 Content-Type 的 charset 用 encoding_rs 解码、UTF-8 截断回退到最后一个完整字符、预览含 U+FFFD 一律丢弃；顺带修了「纯英文正文被误判成 base64 后整条丢弃」（判定加「无空格」条件）。实测全库 U+FFFD **0**、MIME 头脏 **0**；各文件夹前 100 行 INBOX 100% / Teemo 100% / Poland 99% / Jevon 97% / SOA 94% / Marketing 93% |
| R24 | 快捷回复默认「全部回复」 | 11-30 16:21 | ✅ | `8392a9d` |
| R25 | 快捷回复发信要带签名 | 12-01 15:19 | ⚠️ | 17:42 已改成走 `prepareCompose`；待真机发一封验 |
| R26 | 左侧邮箱文件夹可拖动重排 | 11-30 18:41 / 12-01 09:57 复报 | 🔁 | `f3ed215` 实现 + `d92872c` 修排序覆盖；爹地两次报「还是不能拖」。`b743456` 改两处：4px 阈值算平面距离（原来只看 clientY，斜向拖永远进不了拖拽态）+ `user-select:none`/`touch-action:none`（WebKit 把按住拖动当文本选择）。**待真机确认** |
| R27 | 正文在打开前预缓存/预读一部分（列表就能显示正文） | 12-01 10:40 | ⚠️ | 0.1.55 的 40 秒轮询已停用（不恢复旧空转任务）。12-07 改为受控补全：打开文件夹 `backfill_folder_previews(120)`；同步中 / 全量 sweep / 进程内 CAS / 文件夹闸门任一忙即返回 0（不碰 Keychain、不开连接）；新增 `preview_retry` 持久退避（无正文 5m→3d、未应答 1m→1d），`pending_previews` / `pending_recent_previews` / 同步 `preview_missing` 全过滤；补 CONTENT-TYPE/GB18030 解码。合成 IMAP 夹具 6/0 + 退避单测 1/0；真实库只读 330,707 封、空预览 133,061、脏预览 0、U+FFFD 0。**真实服务端补全与到期重取未验证** |
| R28 | 「全部都修」（指 10:38 那批：预览正文、翻译、同步） | 12-01 10:40 | 🔁 | 见 R08/R14/R23 |
| R29 | 同步逻辑参考自家 mail 同步插件（local-097a7157…） | 12-01 10:39 / 11:21 | ⚠️ | 已用其批量 FETCH 策略；未做逐项对照 |
| R30 | **别一直重构/装机重复：改完再构建** | 12-01 16:54 | ✅ | 已执行：本轮只攒改动一次构建一次装机 |

## 3 · 当前真正的缺口（按优先级）

1. **R22 对话打开滚动** — 12-14 隐藏窗口三轮复测全 PASS（`b595e1f` 快照、真实库只读副本 + 假 IMAP、AUTODEMO 合成 40 封长对话 36,929px；判据为揭盖后相邻帧 top 与锚点偏差变化 ≤64px，三轮揭盖后 top 一帧未动；证据 `~/.hermes/evidence/anser-r22-20261214/`）。12-14 16:11 已按 `40a12d6` 装机（证据 `~/.hermes/evidence/anser-r22-install-2026-12-14/`）。**剩余：真机目验**——复测用的是合成 40 封，真实库最长对话（2,760 封，Teemo 夹）无法经 probe 固定流程打开，真库长对话验证依赖爹地点开目验。
2. **真实服务端对账与预览补全** — 需要 Keychain 凭据登录 IMAP，会与用户 App 争用同账号连接；合成夹具已绿（同步 7/0、预览 6/0），但服务端 UID 集合与真实补全未验证。
3. **R27/R23 真机验收** — 预览管道与字符集修复已有合成证据和只读库证据；打开文件夹后列表是否即时出现可读正文、真实服务端退避到期重取，仍需真机。
4. **R26 文件夹拖动** — 真机复测；pointer 事件在 WebView 里是否被滚动容器吞掉，要用真实点击验证。
5. **R05/R06 Mail 签名与规则导入** — 数据已在库里，但没有 App 内「从 Mail 导入」入口，换账号/改签名还得找婉宜。
6. **R10 速度/内置插件** — 架构级，先出方案再动。

已收口、不再列为缺口：R12 手动同步入口（顶栏刷新/全部文件夹同步已存在）、R11 进度条、R23 预览乱码（代码与只读库证据齐）。

### 同步吞吐的硬上限（12-02 三方实测，别再重复试）

同日三路独立测量（App 本体、Python 直连探针、插件脚本），结论一致：

| 操作 | 实测 |
|---|---|
| UID + FLAGS（索引） | 50000 封 0.5 秒 = 9.5 万封/秒 |
| 邮件头，首次访问（冷） | 500 封 44–47 秒 = 10–11 封/秒，约 94ms/封 |
| 邮件头，同一批第二次（热） | 500 封 8.6 秒 = 58 封/秒 |
| ENVELOPE（列表专用） | 阿里云不支持，500 封空转 45 秒 |
| 4 条连接并行取不同段 | 加速比 0.83x，服务器按账号串行 |

所以：**首次补历史只能是 ~10 封/秒，这是服务器冷存储的物理下限**，与客户端、批量大小、请求字段都无关（削请求实测 48617ms → 47753ms，无变化）。13 万封 ≈ 3.5 小时。

能优化的只有客户端侧，已做：
- 只处理差集 UID（原来遍历 17.8 万全量，465 秒只进 100 封）
- 补历史期间收件箱轮询 60s → 600s、预览补救暂停（一次目录检查 5–27 秒）
- 去掉循环里逐封 `format!` 建 remote_ids，挪到 reconcile 前一次性生成（解析写入 1913ms → 36ms）

当前 8.3 封/秒 = 上限 10.6 的 78%，剩下是批间固定间隙。

### 回填脚本与 App 必须同清洗（12-02 踩过）

回填脚本直接写 `messages.data`，绕过了 App 的 `tidy_preview`，一晚上写出两批垃圾：4168 条 `This is a multi-part message…`、1264 条 `--_015_PR3PR…`（boundary 开头）。查脏数时口径也要一致——只查 `NextPart`/`multi-part message` 会漏掉 boundary 那批，正确判据是 `instr(data,'--_')>0`。

现在 `preview_extract.py` 的 `extract()` 在返回前三道闸：boundary 开头、MIME 头、U+FFFD，任一命中就返回 None；`fill_recent.py` 写完自查并打印脏计数。**以后任何写库脚本都要走这个函数，不许自己拼解析。**

- **2026-12-02 当日收盘状态**（婉宜记，供次日接手）
  - 已修并验证：R31 卡顿（主进程 83.8% → 4.8%，WebKit 93.7% → 0%，根因是 `syncProgress` 每 2 秒返回新对象导致顶层 setState + 200 行列表全量重算，改浅比较 + 5 秒轮询）；R34 切文件夹（5.4s → 19ms，`search_documents` 加 `source_folder` 冗余列 + `search_acc_folder_time` 复合索引，排序改用 `instant`，执行计划无 TEMP B-TREE）；R11 进度条（改成整库口径「已收 / 服务器总量」，服务器数按文件夹存 `server-total:<folder>` 再求和，本地加 `active=1`）；磁盘 IO（同步期 `wal_autocheckpoint=0`，收完 `checkpoint_wal()` TRUNCATE，344 MB/s → 21–113 MB/s）；重复请求（`refreshLive` 并入 `refresh` 队列）；收完主动 `materialize_graph` 防止用户首次点击承担重建。
  - **搜索已收尾**（18:07 装机）：热态 `terramar` 142ms / `Nor` 166ms / `MERSIN` 220ms，冷启动 2.2s。真凶有三层：① `snapshot_metadata` 的侧栏统计在同步每批改 revision 后必失效，每次搜索重算四个全表统计（13s）；② 侧栏文件夹未读那条 SQL 用 `trusted_sources` 视图 + 每行 substr/json_extract 做前缀归并（6.1s）；③ 同一句里从 35 万行 sources 出发去找 1,424 封未读。修法：统计恒用旧缓存（`allow_stale=true`）、归并挪 Rust 用 HashSet、未读从结果出发 join sources。无头验收工具：`ANSER_BENCH_DIR=<库副本> cargo test --release bench_real_search -- --ignored --nocapture`。
  - **12-03 补记**：切文件夹与搜索第二轮。真凶链：① `snapshot_metadata` 每次搜索重算四个全表统计（同步每批改 revision → 缓存必失效，13s）；② `trusted_sources`/`readable_listing` 视图逐行展开 NOT EXISTS（6.1s）；③ 侧栏未读从 35 万行 sources 出发找 1,424 封；④ `body_coverage` 用 `filtered(false)` 重扫 26 万行（15s）；⑤ 切文件夹把 26 万成员行全展开再 ROW_NUMBER（1.3s）；⑥ `wal_autocheckpoint` 是每连接 pragma，只在同步那条设 0，新连接仍 1000 → WAL 509MB、单次提交 16s；⑦ `backfill_rows` 每封一条 Store::log（采样 14s 全在这）+ 预览补救与同步并发；⑧ 快路径 LIMIT 800 翻到第 5 页就空。修法：统计恒用旧缓存、未读从结果出发 join、覆盖率只查本页 200 主键、`conversation_folder_index` 多对多表（修掉「一对话只能一个文件夹」导致 2,159 个跨文件夹对话消失）、db() 无条件关 autocheckpoint + 每 100MB PASSIVE、日志批量化、同步期跳过预览补救、上限 5000。bench 打印 path=fast/full、支持 ANSER_BENCH_ACCOUNT/FOLDER；副本必须 sqlite3 ".backup"（cp 丢 WAL，差 244 封）。
  - **12-04 冷启动专项**：实测「点开图标 → 邮件列表」原来 **47 秒**。拆开看：窗口 1.7 秒就出来了（`启动完成，主窗口已显示`），前端 **121ms** 就发 `boot.first-refresh`，剩下的全耗在①启动第 0 秒 `realtime::start` 挂 IDLE 立刻补查收件箱 + `sync_all` 同时开跑，两条后台和首屏抢同一条 IMAP 连接与写锁；②默认那一屏是「选中账号 + 全部邮件」，`narrow` 要求 `account_id` 为空、`folder_only` 要求 `folder` 非空，两条快路径都不满足 → 全量展开 26 万成员行（3.7s）。修：`realtime::start` 和 `sync_all` 各延后 25 秒、加 `account_only` 快路径（`cfi_account_time` 索引，3.7s→255ms）。诊断工具：`record_frontend_timing` 的 `boot.first-refresh`、`mail_page.seg` 里的 `folder=`/`mode=`。
  - **12-04 启动 13s→0.6s 收尾**：拆开后三段是「开库与建表 2680ms / 窗口 31ms / 列表 543ms」。真凶是 `Store::new` 每次启动把 20 多个 `initialize()` 的 `CREATE TABLE/INDEX IF NOT EXISTS` 在 5.5GB 库上过一遍——索引都在也要逐个读 schema 比对。改 `PRAGMA user_version` 门禁（`SCHEMA_VERSION=20261204`），版本没变整段跳过，maintenance 类照跑：**2680ms → 22ms**（120 倍）。首次启动仍会跑一遍 DDL 并写版本，属正常。三段计时落点：`启动计时：打开数据库与建表 Xms`、`启动完成，主窗口已显示`、`boot.first-refresh`。
  - **12-04 收尾：2MB 页缓存是查询慢的主根因（不是全部症状的唯一根因）**。`PRAGMA cache_size` 默认 -2000 = **2MB**，而库是 5.5GB——每次查询都得从磁盘把数据重读一遍，热数据一个页都留不住。同一台机器同一个库同一条查询只改参数：**2MB 5.56s / 256MB 1.62s / 1GB 1.65s / 1GB+mmap2GB 1.18s**。开库统一设 `cache_size=-1048576`、`mmap_size=2147483648`、`temp_store=2`（排序不落盘，单独一条也有 3.05s→0.69s）。修完实测：窗口 967ms、首屏列表 2.70s、首屏查询 501ms、稳态 **117–152ms**（连测十次无一次过 200ms）。另清掉 `snapshot_metadata` 里最后一条 `readable_listing` 视图（注释写着该改、代码没跟着改），`snapshot` 1618ms→659ms。教训：**「命令行快、App 里慢十倍」优先查连接 pragma，不是查 SQL**——bench 用的是自己 `Store::new` 建的连接，配置一样，所以 bench 也测不出 App 里的问题，必须看运行时打印的 `pragma_*` 值。**分页截断（三条 LIMIT 300）、启动 DDL 2680ms、同步不完整轮次 reconcile、游标 1 ULP 是各自独立的缺陷，12-07 分三卡修复；「唯一根因」的说法不成立。**
  - **12-08 搜索与夹内覆盖率（未装机、未 push）**：3 字符搜索 8.8 秒拆成三段。①检索谓词旧写法从 `conversation_members` 全表驱动、33 万行各回表 `search_documents` 再算 `lower(全文)`（冷 6.7 s）；改成先用 FTS 命中 rowid 收窄、`instr` 只对候选逐行判定——8 个词与暴力 `instr` 集合全等（missing 0/extra 0），release bench `Nor` 冷 3.60 s→0.62 s。②夹内搜索主体在 `body_coverage`：从账号下 33 万行起步逐行展开 `trusted_sources` 视图（11.6/15.4/2.4 s）；改成从本夹活跃来源覆盖索引起步、`EXISTS` 换 `1=1`（仅 `readable_all`，锚点不符退回原 SQL），同值 127,814、0.16–0.24 s。③180k 封夹的跨夹次级集合改为纯索引差集（差集只有 35 封），`reps` 4,017→964 ms、次级 SQL 0.85–2.6 s（冷 13.7 s）→0.065 s。**未验：真实 WKWebView 复测、R22、<3 字符检索、冷启动侧栏统计（snapshot 5.5–7.9 s）、装机。**
  - **12-08 文件夹切换专用分页路径（hidden WKWebView 实测）**：切到老归档夹时，通用路径从全库最新一封往下扫，要扫穿几十万行才凑够 200 个对话；无屏生产 WKWebView（隐藏窗口、屏上窗口 0）实测 `mail_page` 候选枚举段 **6.5 s / 7.9 s**、`rows`（扫描+解析）段 **12.0 s**，点击→列表 2.5–14.4 s。改为文件夹专用路径：主来源走 `search_acc_folder_time` 索引流（0.03–0.04 s）、跨夹（主来源在别处、本夹是次级来源）补一份小集合（一个夹 35–80 封，按 revision 缓存）、整段标记用 `CROSS JOIN` 强制从 `cm_root_instant` 起步（200 个 root 1.06 s → 0.02 s）。同环境复测：`mail_page.fast` total 0–3 ms / reps 3–65 ms / agg 17–84 ms / data 22–91 ms；点击→列表 0.46–2.76 s（六个夹第二轮），最大夹 180k 封首轮 13.7 s（冷读+首次次级集合扫描）仍需再压。语义用独立投影夹具锁死：321 个对话（含跨夹一封）+ 时间范围切片逐项相等；`paging::` 28 passed / 0 failed。生产前端 `dist` 里 `probe_ui`/`ui_probe`/`folder_switch`/`ANSER_PROBE` 命中 0；release 二进制里 5 个探针环境变量名全部为 0，只剩命令名 `ui_probe` 一处（Tauri `generate_handler!` 注册名，实现已是常量桩）。
  - **12-07 三批修复与隔离验收（未装机、未 push）**：①分页删除三条 `LIMIT 300` 候选上限，独立全集 361/361，真实库副本 46,220 对话 / 232 页 missing 0 / extra 0；另修游标 `instant` 的 serde_json 1 ULP 解码。②同步修复 flags/日期回读遇 push 只 break、FETCH 传输错误复用失步连接、`EXISTS>0` + 空 `SEARCH` 被 `reconcile([])` 三处，合成 UID 对账 7/0、network 55/0。③预览从硬编码停用改为受控补全 + `preview_retry` 持久退避 + CONTENT-TYPE/GB18030 兜底，夹具 6/0 + 退避单测 1/0。完整 lib 547/13/10（13 项与基线逐项同名、新增 0）；前端 jsdom 590/2（2 项为 R22 旧回归，非本轮引入）。侧栏未读：存在隔离源时 `snapshot_metadata` 改用 `readable_listing`（被隔离的在线-only 邮件不再计入），统计缓存只在 revision 未变时命中；真实副本重算 387–575ms、同 revision 命中 88–188µs。一条命令复跑 `scripts/verify-anser.sh`（自动项绿 / 新增失败 0；真实 UI 渲染明确 blocked）。**真实 WKWebView 界面、R22 五帧、真实服务端 UID 对账与预览补全、装机均未验证。**
  - **未解决**：R22 长对话打开闪几下（三次没修对，现有方案是 `locating` 状态隐藏后淡入，未真机验证）。
- **R32 发信后整屏跳到发信队列**：`App.tsx` 的 `onQueued={() => setPage("outbox")}` 应拿掉，发完留在原地、只弹一句提示。（12-02 记录，未改）
- **R22 长对话打开时会闪几下**：两次修都没对——第一次是 ResizeObserver 每帧对齐，第二次用 6 个 setTimeout 分拍滚到底，反而 2.4 秒内跳 6 次还把「持续对齐」开关打掉导致翻不动。已在 `2441a5a` 回滚到 14:08 版本。下次的思路：打开时一次 `scrollTop = scrollHeight`，之后的增量靠同帧 `root.scrollTop = root.scrollHeight` 贴底，**不要定时器**。
- 签名与规则**数据已在库里**（`preferences` 的 `signature:<账号>`、`rules` 表 9 条），但没有从 Mail 导入的 App 内入口——那些数据是一次性脚本灌进去的。爹地换账号或改签名时还得找婉宜，需要一个「从 Mail 导入签名 / 规则」的设置项。

### 已知问题（未修，等验收后一批做）

- **预览补救日志刷屏**：`backfill_rows` 末尾的补救 sweep 对「服务端确实给不出可读正文」的邮件（纯图片/日历邀请/超长样式表打头）每 40 秒重试一次并逐封记日志，实测 300 行里 256 行是同一条「预览补救：uid N …」。修法已想好（进程内 give-up 集合 + 失败合并成一行汇总），代码改到一半发现编译不过就地回滚了，工作区停在 `b743456` 干净状态，等爹地验收完这一版再动。
- **R10 速度** 未动，属架构级，先出方案。

## 4 · 施工铁律

1. **改完再构建、构建完再装机**，不许改一处就 build/install 一次（爹地 12-01 16:54 原话）。
2. 每次交付给爹地的必须是 `/Applications/雁信.app` 里能点开的版本，且 Info.plist 版本 / 构建 mtime 与实际一致。
3. UI 改动做完先自己截图看，再给他看。
4. 本地提交前跑 `pnpm test:rust` 与相关前端测试；失败项要区分「本次引入」与「既有」。
5. 需求落地后回本表改状态，不靠聊天记录。

## 5 · 交接知澜

- 本表 30 条即爹地全部需求，逐条核对以「状态列 + 证据」为准，不要另起清单。
- 她核对时若发现状态与代码不符，指出来我改；她不动代码。
- 每轮推进节奏：我改 → 构建 → 装机 → 截图 → 她在群里逐条勾。
