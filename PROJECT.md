# 雁信（Anser）· 项目驾驶舱（历史归档）

> **最新项目文档已按三文件整理：** [Goal.md](Goal.md)（目标与架构） · [ToDo.md](ToDo.md)（待办与验收） · [Done.md](Done.md)（已完成里程碑）。
> 本文件保留作为 2026-12 历史记录台账。

> 婉宜 2026-12-01 立。需求来源：爹地 11-30 14:22 → 12-01 17:43 在 Telegram「Mail」群 / local 会话中的 39 条原话。
> **本文件是唯一需求台账。任何需求以本表编号为准，改动后回来改进度列，不许只在聊天里说「做完了」。**

## 0 · 北极星

把开源邮件客户端 Anser（雁信）改成爹地自己天天用的主力邮箱：**Mail 的手感 + 全量本地收件 + 只翻当前这封的 AI 翻译**，在他自己这台 Mac 上点开就能用。

## 0.5 · 协作场所（2026-12-09 变更）

> 爹地 2026-12-09 16:3x 在 Hermes 桌面 bot_room「雁信」讨论串原话：**「把 Telegram 那边停掉，雁信的项目搬到这里来」**。

- 当前协作入口为 Hermes Desktop Discussion **「Mail」**。雁信的沟通、验收和交付回执在这里继续；需求与证据仍落本正本及原看板卡，不另开一套台账，不回 Telegram。
- 性能专项见 [性能优化与验收 v1.3](.hermes/plans/performance-v1.md)。20 倍以上先验超长单封与长会话的端到端延迟（`t_5e0b8a6c`），同步中交互与阿里云完整正文入库吞吐沿 `t_10460c3e` 分开对照；断连续传原卡独立收尾。后端已定位连接初始化，复用收益与端到端改前改后均未验收。
- 本次续接以同步断连原卡 `t_4d75277f` 为主：婉宜核对现有工作区和夹具结果、沿原卡回传；知澜分开复验断点续传与真实邮箱单轮稳定性。已观测到读流 EOF，不据此认定上游限流或推定历史几次中断同因；隔离夹具通过不替代真实邮箱复测。
- R08 同轮恢复复验（原卡评论 951）：`e3c155f` 离线夹具 12 过，覆盖收取中断后同轮补回、重试耗尽报未完成。单账号隔离实测确认断线后同轮继续扫完；草稿与 Notes 当次为空且有扫描日志。130 封在断线前已落库，重连后保留，不能算作断点后补入。三轮所对账范围的 UID 差集为 0/0、1/0、0/0，中间一封不能仅凭轮后探针判为轮后新到。交付前由婉宜修正本轮新增数仅取末次尝试及重试时误报结束的问题；全量验收、装机未签。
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
| R05 | 邮件签名从 Mail 搬过来，**图片要显示图片不显示路径** | 11-30 15:37 | ⚠️ 代码与合成测试落地，待真机验收 | `f5c04e9` 新增只读解析器 `src-tauri/src/apple_mail_import.rs`（解析 `.mailsignature` 与 `AllSignatures.plist`，将 `cid:` 内嵌图片转为 `data:image/*;base64,...` 并在 `MailSignatures` 设置卡片提供「从 Apple Mail 导入」预览弹窗，确认后再保存）；合成单测与前端测试通过，**真实 `~/Library/Mail` 与装机未验** |
| R06 | 规则从 Mail 搬过来，**含生效顺序** | 11-30 15:37 | ⚠️ 代码与合成测试落地，待真机验收 | `f5c04e9` 新增只读规则解析与预览导入（`SyncedRules.plist` / `RulesActiveState.plist`，保留原优先级顺序与 `StopEvaluatingRules`，重复导入自动去重，移动动作默认安全映射为本地归类不触发服务器移动；入口在规则页「从 Apple Mail 导入」）；合成单测与前端测试通过，**真实 `~/Library/Mail` 与装机未验** |
| R07 | 字体设置从 Mail 搬过来 | 11-30 15:37 | ✅ | `050f286` 正文默认 Helvetica Neue 14（对齐 Mail） |
| R08 | 全量同步：**所有文件夹，不是只有收件箱**，总数要对得上服务器 | 11-30 16:46 / 17:47 / 17:50 / 12-01 10:08 | ⚠️ 顶栏全夹入口已修并过合成验收，待真机/实连复核 | 12-19 隔离只读三轮（`4e17895`）39/39 组 UID 差集为 0。**12-23 修复顶栏路径不一致（`59943da`）**：此前顶栏按钮循环调 `sync_mail`（只扫 `INBOX`），现改走独立后端命令 `sync_all_folders`（统一循环、互斥 `gate`、取消与 `completed/cancelled/incomplete/totalsPending` 结构化结果，保留 `sync_mail` 仅查收件箱语义，并在手动全夹时协调被 IDLE 监听的 `INBOX`）。多账号同名夹合成 IMAP 回归 14/14 过，前端 5/5 过；**真实邮箱与装机未验**，历史断连根因仍待独立取证 |
| R09 | 拉取失败自动重试：首次失败后 300ms 冷却，重试 10 次仍失败才通知 | 11-30 16:21 | ✅ | `8392a9d` |
| R10 | 同步速度提到 Mail 插件水平（稳定 ~5MB/s、峰值 20MB/s），考虑把插件逻辑内置进 App | 12-01 14:41 / 14:44 | ⚠️ 多连接并行流水线与即时启动已落地，待真机实连验收 | Batch 6 内置自适应多连接并行拉取引擎（完整正文 8 路并发、邮件头 6 路并发、多账号并行、事务外多核解析/落盘 + 单写者流水线提交、每夹超 250 封历史走纯 `HEADER.FIELDS` 去冷存储正文切片、打开 0 秒即同步并实时推进度条）；合成 release 基准 120 封完整正文 671ms、320 封头部 146ms，真机阿里云全量从 0 同步耗时待实测 |
| R11 | 同步进度条做成 Mail 式：**悬浮覆盖在雁信 logo 上**，显示总数，不许和新邮件按钮贴住 | 12-01 15:19 / 16:17 / 17:43 | ⚠️ 边界修补完成（18/18 过），待装机目验 | `59943da` 补齐 `sync_progress_totals` 三态判定（启用账号从未 LIST 判待更新、成功 LIST 但无可选夹不阻塞、排除停用账号与移出范围旧键），`mark_reconnect_pending` 改 `Immediate` 事务仅条件替换断线/传输错误并由 `realtime.rs` 发 `mail-updated`。`progress_count_tests` 18/18 绿；**装机真机未验** |
| R12 | 能手动触发同步 | 12-01 15:48 | ⚠️ 入口与语义已分离，待真机验收 | `59943da` 顶栏「全部文件夹同步」改为单次调用 `sync_all_folders`（不再套前端 500 轮循环，取消/未完成/待更新不误报成功）；收件箱检查与托盘仍走 `sync_mail`，右键单账号检查走 `sync_remote_folder("INBOX")`。前端 5/5 绿；**装机未验** |
| R13 | 读信翻译只翻**当前窗口正在读的那一封**正文（占比最大/点过的那封），不翻整个对话 | 11-30 18:03 | ⚠️ 代码与合成测试通过，待真机验收 | `e30826e` 修复 `Turn` 非选中封未绑定顶栏 `translationActions` 导致切换 `readingId` 后顶栏翻译按钮消失的问题，并解耦点击切封与 `IntersectionObserver`；多封合成会话测试通过；**真实模型与装机未验** |
| R14 | 写信翻译：正文写 A 语言，工具栏选源/目标语言 → 点翻译 → 正文直接换成目标语言，商务礼貌语气 | 11-30 18:03 | ⚠️ 代码与合成测试通过，待真机验收 | `e30826e` 补齐空正文可见 toast 提示、异步草稿 ID 防串写保护，以及 Markdown/HTML 模式的 `source`/`html` 同步更新；纯文本/报错保原文/保留签名与附件合成测试通过；**真实模型与装机未验** |
| R15 | 修读信翻译报错 | 12-01 10:39 | ⚠️ | `translation.rs` 与前端报错胶囊已核；**真实模型与装机未验** |
| R16 | 侧边栏改成 Mail 样子：发件人 / 主题 / 正文预览，行高可调，**最多 4 行正文** | 11-30 18:20 | ✅ | `c0e36b0`；12-01 20:4x 实测各文件夹前 100 行预览覆盖 INBOX 98% / Jevon 97% / Teemo 100% / Direct 100% / Marketing 100% / SOA 99% / Poland 100% |
| R17 | 点开邮件自动跳到**最新那封的最上方** | 11-30 18:20 | ⚠️ 根因已修（jsdom 过），待真机 WKWebView 确认 | `5f6a329` 修复揭盖与 3 秒兜底误将 `scrollTop` 砸到 `scrollHeight`（旧版 `a = -221px` 顶出邮件头的根因），统一 `alignHeader` 精确对齐邮件头并夹紧至最大可滚范围；**真机 WKWebView 与装机未验** |
| R18 | 右下角悬浮按钮：一键跳至最新那封回复（跳头部） | 11-30 16:43 | ⚠️ | `c0e36b0` + `5f6a329` 统一走 `jumpTo` 对齐头部；**装机未验** |
| R19 | 悬浮按钮旁边再加「上一封 / 下一封」，三个都跳到对应邮件头部 | 11-30 18:20 | ⚠️ | `c0e36b0` + `5f6a329` 统一走 `jumpTo` 对齐头部；**装机未验** |
| R20 | 修「点上一封有时候会弹回来」 | 12-01 09:26 | ⚠️ 代码与合成测试通过，待真机验收 | `5f6a329` 用 `anchorId` 在点击上一封/下一封后持续锚定目标邮件头，前面正文异步撑高自动补偿偏移，用户手动滚动后立即释放；合成测试通过；**装机未验** |
| R21 | 附件默认折叠，点箭头展开 | 11-30 16:43 | ✅ | `ac28c5e` |
| R22 | 修对话首次打开的渲染闪屏 | 11-30 16:43 | ⚠️ 根因已修（jsdom 9/9 过），待真机 WKWebView 五帧与最长对话验收 | `5f6a329` 移除揭盖/兜底瞬间的 `scrollTop = scrollHeight` 跳变，消除短邮件 600 帧 rAF 空转，请求失败立即揭盖不卡 3 秒白屏，DEV 探针揭盖后采满 ≥5 帧；`conversation-reader.test.tsx` + `conversation-reader-locating.test.tsx` 9/9 过。**仍待真机 WKWebView ≥5 连续可见帧、真实库最长会话与装机验收** |
| R23 | 修正文预览乱码 | 12-01 14:13 / 17:43 / **12-02 11:11** | ✅ | 两批：①0.1.54 三处写入口全过 `tidy_preview`（`apply_header_extra`、`!needs_header` 批量分支、header-only ingest），脏预览 0、`preview-sanitized-v7` 置位；②**12-02 另一类乱码**——`�` 满屏，根因是 charset：土耳其/欧洲信是 windows-1254 却按 UTF-8 解、中文正文 512 字节切片切在三字节汉字中间。现在按 Content-Type 的 charset 用 encoding_rs 解码、UTF-8 截断回退到最后一个完整字符、预览含 U+FFFD 一律丢弃；顺带修了「纯英文正文被误判成 base64 后整条丢弃」（判定加「无空格」条件）。实测全库 U+FFFD **0**、MIME 头脏 **0**；各文件夹前 100 行 INBOX 100% / Teemo 100% / Poland 99% / Jevon 97% / SOA 94% / Marketing 93% |
| R24 | 快捷回复默认「全部回复」 | 11-30 16:21 | ⚠️ | `8392a9d` + `e30826e` `replyRecipients` 增加 `mail.cc` 回退并经合成回归校验去重与排除自身；**装机未验** |
| R25 | 快捷回复发信要带签名 | 12-01 15:19 | ⚠️ 代码与合成测试通过，待真机验 | `e30826e` 修复连续发送第二封快捷回复时重置草稿丢签名，以及旧草稿缺签名字段时补齐账号签名；合成回归验证两次连续发送签名均只出现一次；**真机实发未验** |
| R26 | 左侧邮箱文件夹可拖动重排 | 11-30 18:41 / 12-01 09:57 复报 | ⚠️ 嵌套子树拖动与持久化已修，待真机验 | `e30826e` 修复 `moveFolderInOrder` 仅移动父名不带子夹导致嵌套目录拖动后回弹的问题，跳过虚拟星标行、禁止原生 `dragstart` 劫持、串行化偏好保存队列；合成测试 8/8 过；**真机 WKWebView 手感未验** |
| R27 | 正文在打开前预缓存/预读一部分（列表就能显示正文） | 12-01 10:40 | ⚠️ 忙跳过锁死已修，待真机服务端验收 | `5f6a329` 后端 `backfill_previews_detailed` 显式区分 `filled/no_pending/no_readable/unanswered/busy_skipped/disabled`，前端不再把 `busy_skipped`/异常永久锁进 `previewFilled`（设短冷却并在同步结束时自动放开重试）；Rust `preview_fixture` 7/7 + 前端测试通过；**真实服务端补全与装机未验** |
| R28 | 「全部都修」（指 10:38 那批：预览正文、翻译、同步） | 12-01 10:40 | 🔁 | 见 R08/R14/R23 |
| R29 | 同步逻辑参考自家 mail 同步插件（local-097a7157…） | 12-01 10:39 / 11:21 | ⚠️ | 已用其批量 FETCH 策略；未做逐项对照 |
| R30 | **别一直重构/装机重复：改完再构建** | 12-01 16:54 | ✅ | 已执行：本轮只攒改动一次构建一次装机 |

## 3 · 当前真正的缺口（按优先级）

1. **R22 对话打开滚动（未通过，知澜 12-23 复核）** — 12-14 隐藏窗口三轮 verdict 记 PASS，但重数原始帧每轮 17 帧、`loc=0` 揭盖后只剩 4 帧（t=4016/4925/5975/6939，1s 间隔）→ 不满足「至少五帧」，不能签通过；揭盖后 top 恒 36218、a 恒 -221（最新那封的头在视口顶上方 221 px，贴底非头对齐）；揭盖瞬间 35,997→36,218（+221）发生在 `loc=1` 隐藏期，不算可见跳变；只测合成 39 轮（36,929 px），真实库最长（约 2,760 封）未验；安装版 SHA `4a5622ac…ffab2`（12-14 17:42）未做过 R22 验收且 ≠ 当前 HEAD `4e17895`。**缺三样**：揭盖后 ≥5 帧 + 真实库最长对话 + 安装版真实 UI —— 等爹地定路线（他本人打开安装版三封含最长那封，或明确授权一次隔离隐藏实例验收，授权前须先把采样窗口延到揭盖后拿满五帧）。证据 `~/.hermes/evidence/anser-r22-20261214/`、装机 `~/.hermes/evidence/anser-r22-install-2026-12-14/`。
   - **同卡体验验收（t_769123fe）整卡未通过**：① 启动→真实列表绘制：仅 12-08 隐藏隔离一次实测（2.7/3.6/4.0/5.3/6.3 s、rows=200、on-screen 0；原始探针日志已清，仅存文档/卡面摘要），12-14 的 `bootToListMs=150` 不是这条口径；② 搜索未通过（12-08 3 字 8.8 s / 0 行未修；12-14 `no-token`）；③ 切文件夹未通过（12-08 六夹二轮 0.46–1.68 s、首轮 1.5–13.7 s；12-14 多组 `clickToRowsMs:null` / ~30 s / rows=0，不能当通过样本）；④ 三封对话完整打开：12-08 隐藏隔离已测 1.93/2.03/2.03 s（5/5/36 轮），安装版与真实长对话未验；⑤ R22 五帧未通过（如上）；⑥ 静默/记录/一条命令/装机部分成立（12-14 仅 run3 单列 on-screen=0；`verify-anser.sh` 自动项绿、UI INCOMPLETE exit 2；装机 SHA ≠ HEAD）。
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
  - **12-23 Batch 12.1 修复完整编辑器沿用纯文本问题 + 补全 Apple Mail 排版工具栏（代码落地 + 自动化回归验收）**：针对真机截图反馈「回复邮件弹窗没有字体字号调整」，定位根因是 `ConversationReader` 内联快捷回复以 `format: "plain"` 初始化，点「完整编辑器」及从草稿箱打开旧快捷回复时未升级为 `"rich"`，导致富文本格式栏整体隐藏。修复：① 点击「完整编辑器」或从草稿箱打开回复草稿时自动无损升级为富文本（保留全部原正文），纯文本模式下显式提供「切换富文本格式」醒目按钮；② 新增 TipTap `ParagraphIndent` 扩展（支持段落与列表多级缩进/减少缩进 `⌘]`/`⌘[`）；③ `RichToolbar` 改为自动换行布局不再横向截断隐藏控件，并直接呈现字体下拉、字号下拉+`A-`/`A+` 步进（补齐 `13 pt`）、段落/标题样式下拉、加粗/斜体/下划线/删除线、18 色 Apple Mail 文字色板弹窗、12 色高亮色板弹窗、左/中/右/两端对齐、无序/有序/任务列表、减少/增加缩进、引用级别、链接、表格、插入图片、分割线、清除格式、撤销/重做，低频格式（行内代码/代码块/上标/下标）留在 `···` 菜单。
  - **12-23 Batch 12 Apple Mail 界面重设计 + 全套快捷键对齐 + 写信格式工具栏升级 + 更名 Weather Observatory（代码落地 + 自动化回归验收）**：按用户要求参照 macOS Apple Mail 完成整体重设计与更名：① **更名 `Weather Observatory`**：更新 `tauri.conf.json`、`Info.plist`、`index.html`、`src/lib/i18n.ts`、`src-tauri/src/{lib,auth,credentials,archive_tier}.rs` 及中英文 locale 全部用户可见品牌文案，保留 `identifier = dev.maildesk.desktop` 与钥匙串/本地库目录完全不变，无缝继承原有 5.5 GB 存档、账号、规则与凭据；② **Apple Mail 3 栏桌面 UI**：无边框通栏分栏与 `1px` 精细分隔线、52px 统一工具栏（列表顶栏集成圆形未读筛选按钮/收取/写信，阅读顶栏集成上一封/下一封/删除/未读/星标/回复/全部回复/转发/移动/打印/更多/展开）、Apple Mail 蓝（`#007aff` / `#0a84ff`）选中行与内缩分隔线、紧凑侧栏源列表及彩色图标、同步进度卡片移至侧栏底部；③ **Apple Mail 全套快捷键对齐**：`src/lib/mail-shortcuts.ts` 完整覆盖导航/视图（`⌘N`/`⇧⌘N`/`⌘L`/`⌥⌘F`/`⌥⌘S`/`⌘,`/`⌘1`–`⌘6`/`⌘/`）、邮件操作（`↑`/`↓`/`⌘R`/`⇧⌘R`/`⇧⌘F`/`⇧⌘U`/`⇧⌘L`/`⌫`/`⌃⌘A`/`⌃⌘M`/`⌘P`）、写信（`⇧⌘D`/`⌘Enter`/`⌘S`/`⇧⌘A`/`⇧⌘T`/`⌥⌘B`）及正文排版（`⌘B`/`⌘I`/`⌘U`/`⇧⌘X`/`⌘+`/`⌘-`/`⌘K`/`⌘{`/`⌘|`/`⌘}`/`⌘'`/`⌥⌘'`/`⌘[`/`⌘]`/`⌘F`），兼容 macOS Option 键 `event.code` 并修复 `ArrowDown` 误触发下拉菜单按钮的问题，新增 `⌘/` 快捷键速查弹窗（`ShortcutsDialog`）；④ **写信富文本格式栏升级**：默认展开 Apple Mail 风格格式栏（顶栏提供 `格式` `Aa` 显隐开关），直接展示字体下拉（新增 `Helvetica Neue` 与 `苹方 PingFang SC` 并实时预览字体）、字号下拉及 `A-`/`A+` 步进、加粗/斜体/下划线/删除线、字体颜色与高亮、左/中/右对齐、有序/无序列表、引用、链接、表格、图片、清除格式及撤销/重做，低频格式（标题/上标/下标/代码等）保留在 `···` 更多菜单。自动化回归：`check-ui`、`check-i18n`（2264 键）、`tsc -b`、`cargo check`、`interface_language`、Vitest 94/94 文件及 `App.test.tsx > mail action shortcuts` 全绿。
  - **12-23 Batch 11 正文图片解析兜底 + 代理自动重试缓存 + 前端静默重载与真重载修复（代码落地 + 自动化回归验收）**：针对真机反馈「经常出现正文图片未加载、点重新加载没反应、且上来就拍提示到脸上」根治三层原因：① `archive.rs` 内嵌图片解析补齐 `Content-ID` 前后空白与大小写/`%40` 百分号编码匹配、`image/jpg`/`pjpeg`/`x-png`/`bmp`/`svg`/`ico`/`avif` 及 `application/octet-stream` 魔数嗅探、以及 `Content-Location` 匹配，避免 Outlook/Exchange 签名内嵌图遗漏为裸 `cid:`；② `mail_images.rs` 补齐标准浏览器 `Accept`/`User-Agent` 头（避免 CDN/WAF 直接 403/406）、内置瞬时错误/408/429/5xx 3 次退避自动重试、并发信号量由 6 提至 16、新增 24 MB / 128 张 10 分钟内存字节缓存（40 封会话重复 Logo 0ms 复用），并允许代理本地 `_r` 参数（绝不透传上游、自动绕过缓存）；③ `mail-images.ts` 与 `mail-content.tsx` 原生阅读器开启 2 轮后台静默自动重载（配合后端 3 次重试 = 最多 9 次兜底，兜底期间不弹错误横幅），手动点击「重新加载图片」推进代理 `_r` 令牌强制 WKWebView 发起真实重拉（彻底修掉原先同 `src` 同步重设被 WKWebView 合并吞掉无反应的 bug），且对发件人未附带 MIME 部件的不可恢复 `cid:` 图片静默占位不再弹出无效的重载提示。自动化回归：前端 4 组 76/76、UI/i18n/`tsc`/Vite 构建全绿；Rust `mail_images` 5/5、`archive` 2/2 全绿。
  - **12-23 Batch 10 实时会话增量归并 + 长线程 References 保留 + 遗留孤立单封自动自愈（代码落地 + 自动化回归验收）**：针对真机截图反馈「同封 40 轮会话在别的客户端完整显示、雁信只显示 1 封」定位并根治三层原因：① `store.rs::ingest_prepared_into` 此前在同步/预热期把新入库回信硬编码写成 `root = mail_id, count = 1` 孤立单封，改为调用 O(1) 索引增量归并器 `conversation::link_message_live_in`（尊重 `readable_listing`，走 `listing_message_id`/`listing_server_message_id` 即刻并入已有会话根、跨碎片合并并重算 `conversation_counts` 与 `conversation_folder_index`）；② `conversation.rs::index` 此前把 `references.len() > 3` 截断成仅保留 `references.last()`，导致 40 封长业务会话中间缺封或网关改写单条 ID 时最新回信断链成单封，现改为 `<=50` 保留全部 `References`、`>50` 保留最近 12 个祖先，同时对 RFC 5322 Message-ID 域名做小写归一化，`archive.rs` 合并全部 `In-Reply-To`/`References` 头；③ `conversation::heal_recent_unlinked_singletons`（列表按修订号去重自愈最近 120 封 `count=1` 回信）与 `heal_live_thread_for`（点击会话亚毫秒自愈）自动修复旧版已落库的孤立单封，无需等待 37 万行全库重建。自动化回归：`conversation` 3/3、`paging::tests` 28/28、`folder_health`、`archive`、`sync_uid_fixture` 17/17 全绿。
  - **12-23 Batch 9 在线邮件秒开连接池/预热 + 统一会话卡片排版 + 懒加载观察器防早触发（代码落地 + 自动化回归验收）**：针对真机截图反馈「在线邮件加载依旧慢」「1 封与多封邮件排版不统一」「长会话偶发落到最旧邮件」完成端到端修复：① **在线阅读常驻 IMAP 连接池（`READER_SESSION_POOL`）**：每账号复用最多 2 条 90s 保活会话并记住已 `EXAMINE` 文件夹与 `UIDVALIDITY`，同夹连续点开在线邮件省去全部 TCP/TLS/`LOGIN`/`EXAMINE` 仅发 1 次 `UID FETCH`，断连透明自动重连，账号变更/停用/删除/退出自动清池；`read_remote_source` 改用仅头部 `header_message_id` 校验（消除全正文+大附件双重 MIME 解析）；`read_cache::put` 改用无 `fsync` 原子 rename 并节流 `prune`，消除每次前台点击的 APFS 双 `fsync`；② **列表相邻在线邮件后台预热（`prefetch_mail_details`）**：非同步期且无前台读取时，自动预热相邻 3 封 `<=2MB` 在线邮件进 `reading_cache` + `detail_cache`，前台点击 `ACTIVE_DETAIL_READS` 即刻让路；③ **统一会话卡片排版**：按对话模式下无论 1 封还是多封统一使用会话卡片模式（图二风格），1 封时不显示冗余会话计数与翻页按钮，仅在显式逐封视图/通知单封/独立 `.eml` 窗口走平铺单封；④ **彻底修掉长会话打开落到旧邮件与误拉 10 封在线邮件**：懒加载 `IntersectionObserver` 延后至 `loadedThread && !locating` 后才挂载，在线邮件预读边距收紧至 `80px`（每批最多 2 封），`useLayoutEffect` 对齐后补 60ms WebKit 复核，`.reader-scroll [data-slot="scroll-area-viewport"] > div` 强制 `display: block`，`conversation.rs::chronological` 补齐 RFC 2822 日期回退解析。自动化回归：`sync_uid_fixture` 17/17（含常驻会话 3 连读仅 1 次 LOGIN/EXAMINE 断言）、`read_cache`、`conversation`、`network::tests` 55/55、前端 4 组 21/21 与 UI/i18n/`tsc`/Vite 构建全绿。\n  - **12-23 Batch 8 长邮件/长会话打开加速 + 最新回信开头锚定加固（代码落地 + 合成 release 基准验收）**：针对真机反馈「长邮件打开极慢」与「停留在最新回信开头有概率失败」清理六层根因：① `ensure_conversation_graph_for` 在 `sweep_active` 期间若目标邮件已在 `conversation_members` 中（大库 >5000 封）不再阻塞点击触发 37 万行 `materialize_graph()`；`mail_conversation` 改走 `conversation_listing`（读已去 `$.body` 的 `message_listing`，820 封长会话 IPC 从数十 MB 压至 ~300 KB）；② `archive::parse` 新增零分配 `attachment_decoded_len`（不再为读长度把 20 MB 附件整块 Base64 解码进内存）、跳过未引用 `cid:` 与干净 Base64 免重复编解码、迭代式 O(N) `html_text`；`Store::detail` 复用 `parsed.hash` 去双重 SHA-256，LRU 扩容至 32 MB/96 条并覆盖 `reading_cache` 在线邮件；③ `mail-html.ts` 重写深色适配 `applyMailColorScheme` 为严格两遍读写分离 + O(1) 祖先继承（消除万级节点 `getComputedStyle` 同步重排风暴）+ 轻量指纹缓存键；`mail-content.tsx` 忽略内部属性消除 `MutationObserver` 自触发循环并延后 logo canvas 扫描；`App.tsx::openMail` 跳过已读邮件的冗余 `mail_conversation` 与 `refresh()`；④ `ConversationReader` 长会话（>50 封）按 24 封窗口挂载，在线邮件仅首拉最新封、本地邮件仅首拉最新 4 封，其余随滚动由 `IntersectionObserver` 懒加载；⑤ 修复 6 类最新回信锚定竞态：`alignHeader` 精确匹配 `targetId` 且校验目标封详情与 iframe 就绪、线程提交后于 `useLayoutEffect` 对齐、`MailContent` 完成 `resize()` 经 `onBodyReady` 立即二次校准、`ResizeObserver` 同步补偿+下帧复核、`revision` 无实质变化不重建观察器、用户点击正文内部不提前解除锚定、释放锚定后仍对视口上方异步撑高做 `viewportPinRef` 滚动补偿。合成 `--release` 基准：600 KB 单封 **cold 5.83 ms / hot 0.26 ms**，42 封批量 **cold 1.79 ms / hot 0.49 ms**；前端 5 组 46/46、Rust `archive`/`conversation`/`folder_health`/`paging` 全绿。
  - **12-23 Batch 6 打开即同步 + 自适应多连接并行同步引擎（R10/R29，代码落地 + 合成 release 基准验收）**：针对真机反馈「打开马上同步、1 小时内从 0 同步完整个邮箱」完成端到端重构：① **打开 0 秒即同步**：移除启动同步 `sleep`（0 ms 延迟），`sync_all_with_options` 进入即刻点亮 `begin_sync_connecting()` 并主动推送 `sync-progress` 事件；前端修掉 `sync_progress` 浅比较漏比 `folder/index` 的 bug，活跃期间每 1 秒刷新并响应后端事件推送，建连阶段即刻显示侧栏进度条，进度条按整库已收/服务器总量平滑推进；② **自适应多连接并行拉取 + 流水线写库（`run_parallel_folder_pool`）**：完整正文夹（≥24 封待收）自动拉起最多 **8 条并行 IMAP 连接**（对齐实测 8 连接 10.04 MB/s 线性扩展），头部夹（≥120 封待收）最多 **6 条并行连接**；工作线程错峰建连（40 ms 间隔）、事务外多核并行 MIME 解析与 `.eml` 原子写盘，经有界通道交单写者线程短事务提交 SQLite（零写锁争抢）；服务端拒连自动退让、全拒连无缝回退主连接、断连批次自动回队重拉、单封异常回退 10 次重试；③ **多账号并行同步**：`run_sync_all_loop_parallel` 使用 `std::thread::scope` 同时同步所有启用账号；④ **深历史归档纯头部快路径**：每夹最新 250 封照常取 `BODY.PEEK[TEXT]<0.2048>` 保列表首屏预览，第 251 封起的远期历史归档改纯 `HEADER.FIELDS`（不触发服务端冷存储正文切片，不记入 `preview_backoff` 保留按需补全）；未收完的预算让出轮次跳过旧邮件 `UID FLAGS` 与日期回读，有积压时轮间零等待续跑。合成 `--release` 基准（`parallel_multi_connection_full_and_header_sync_verify`）：**120 封完整正文多连接并行 671.07 ms（`missing=0/extra=0`）、320 封头部多连接并行 145.84 ms（`missing=0/extra=0`）、全拒连回退主连接 30/30 零报错**；`sync_uid_fixture` 16/16、`preview_fixture` 7/7、`network::tests` 55/55、前端 `sync-all-folders.test.tsx` 5/5 与 UI/i18n/`tsc`/Vite 构建全绿。
  - **12-23 Batch 5 同步全链路加速专项（代码落地 + 合成 release 基准验收）**：针对真机反馈「同步极慢」清除七层复合瓶颈：① 完整保存夹（`save_locally=true`）待收 ≥4 封自动走 `sync_full_batch` 批量 `UID FETCH <range> (... BODY.PEEK[])`（每批 16 封，事务外完成 MIME 解析与 `.eml` 落盘，单事务提交整批 + 服务器日期 + 失败清理，非传输错自动回退单封 10 次重试，RTT 降 10–16×、写事务降 40–60×）；② 旧邮件 `UID FLAGS` 回读改 RFC 3501 区间压缩 + 10,000 UID / 1,500 B 分批（18 万封由 360 批压至 18 批），删掉网络循环内白等 60+ 秒的 80ms `sleep`，`chunk.contains` 改 O(1) `HashSet`；③ 新增 `HIGHESTMODSEQ`（RFC 4551/7162）被动无变更快跳（校验 `uidvalidity/exists/uidnext/highestmodseq/保存策略/本地计数` 一致且无隔离/失败时 1 次 `EXAMINE` 完结）；④ `merge_remote_flags` / `reconcile_folder` 改为写前无锁内存差集（无变化 0 写事务；`reconcile_folder` 孤立清理改走 `sources_active(active=0)` 索引而非每夹扫 37 万行 `message_listing`），`cached_flag_uids` 与 `unknown_dates` 改走覆盖/整型索引去 `json_extract`；⑤ 头部批次 `HEADER_BATCH_SIZE` 500→100 + 区间压缩 + 批后 `updated()` 合并为单次 + 批内合清 `sync_failures` + `apply_rules_batch` 单次读规则（无启用规则零开销）+ 进度条先初始化再逐批递增；⑥ `run_sync_all_loop` 无积压时一轮收口（消除只要有 1 封新信就白跑整库第二轮），零新增轮次跳过无条件全量 `checkpoint_wal`；⑦ 冷启动同步/监听等待从 25s 压至 3s。合成 `--release` 基准（`sync_batch_and_zero_write_fast_path_perf_verify`）：**50 封完整正文批量收取 625.34 ms（4 次 BODY RTT，原 50 次）、重复空扫 14.49 ms、`merge_remote_flags` 无变更 0.15 ms、`reconcile_folder` 无变更 0.23 ms**；Rust `--lib` **590 通过 / 13 既有失败（0 新增）**，`sync_uid_fixture` 15/15、`preview_fixture` 7/7 全绿。
  - **12-23 Batch 4 端到端性能专项（代码落地 + 合成 release 基准验收）**：针对「单封超长正文（600 KB）、长会话（42 封及 2,760 封超长会话）、切邮件/输入搜索/切文件夹卡顿」定位并清掉五层主瓶颈：① `Store::db()` 改为 RAII SQLite 连接池（最多 8 条常驻热连接，128 MB 热页缓存 + 2 GB 持久 `mmap_size`，消除每次查询开库/映射/关闭与 0% 页缓存复用；`checkpoint_wal()` 后自动恢复 `wal_autocheckpoint=0`）；② 非 PGP 邮件在 `openpgp::parse_for_reading` 与 `archive::reply_addresses` 走仅头部快路径 `mailparse::parse_headers`，消除一封普通邮件重复 3 次全量 `mailparse::parse_mail`，并加有界内存正文缓存 `detail_cache`（64 条 / 16 MB 上限，按 `(id, hash)` 校验，PGP 跳过缓存）；③ 新增后端并行批量命令 `mail_details_batch`（4 线程并发），前端 `ConversationReader` 取消每封 `<Turn>` 并发发 `mail_detail`，改为最新 8 封优先 + 12 封分批拉取、`React.memo(Turn)` 防全量重渲、>80 封超长会话按窗口（最近 60 封）挂载并提供「加载更早的邮件」与上一封自动展开；④ `MailContent` 同帧微任务缓存深色背景底色（消除长对话挂载期 42 次同步 `getComputedStyle` 重排与二次渲染），`safeMailHtml` 增加有界 LRU 净化缓存（64 条 / 16 MB）；⑤ 邮件列表抽出 `React.memo(MailListRow)` 并将账号色标、勾选集合、非未读目录查表、列表时间格式化器全部 O(1)/memo 化，点击切换邮件时仅重渲 1–2 行而非整批 200 行 `ContextMenu`。合成 `--release` 基准（`detail_pool_cache_and_batch_verify_600kb_and_42_messages`）：**600 KB 单封冷 7.76 ms / 热 0.25 ms；42 封会话批量冷 1.52 ms / 热 0.38 ms**。全量回归：Rust `--lib` 589/13/13（13 项与 `known-lib-failures.txt` 逐项一致，新增失败 0）；前端 Vitest 93/93 文件（610/610 用例）通过；UI 铁律、i18n、`tsc -b`、preview 及生产 `vite build` 全通过。**真实 5.5 GB 库与真实 WKWebView 手感待装机后由用户实测确认。**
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
