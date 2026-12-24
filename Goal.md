# Weather Observatory — Goal

> 本文件定义项目的北极星目标、不可破坏的不变量与性能基准。
> 任务进展请看 [ToDo.md](ToDo.md) 与 [Done.md](Done.md)；历史归档见 [PROJECT.md](PROJECT.md)。

## 北极星目标

把开源桌面邮件客户端 Anser（雁信）打磨为 **Weather Observatory**：
- **Apple Mail 的原生手感与完整快捷键**（三栏无边框通栏、统一 52px 工具栏、完整富文本格式栏、会话视觉高亮、固定预览行数）
- **全量本地收件与秒级响应**（多连接自适应并行同步、全文件夹无遗漏、37 万封 / 5.5 GB 本地库毫秒级切夹与读信）
- **Foxmail 级效率工具**（邮件本地置顶、标签、过滤规则、本地存档）
- **克制精准的 AI 辅助**（仅翻译当前正在读的这一封、写信一键商务翻译、可选关闭）

## 核心不变量（绝不破坏）

1. **数据与凭据安全**：保持 `CFBundleIdentifier = dev.maildesk.desktop`、钥匙串服务标识、`Anser-Archive` 目录结构不变，升级无缝继承原有邮件库、账号、规则与签名。
2. **只读同步安全**：IMAP 同步与读取绝不破坏服务端原始数据；本地置顶、归类、标签均为纯本地安全操作。
3. **UI 规范铁律**：所有业务界面组件必须通过 `node scripts/check-ui.mjs`，统一使用 shadcn/ui 基础组件。
4. **双语国际化门禁**：`src/locales/zh-CN.json` 与 `src/locales/en.json` 必须通过 `node scripts/check-i18n.mjs`，键名与占位符完全一致。
5. **一次攒齐构建装机**：代码变更验证全绿后再统一构建 release `.app`、备份旧包并安装至 `/Applications/Weather Observatory.app`。

## 架构概览

| 层级 | 技术栈 |
|---|---|
| 桌面壳 | Tauri 2 (macOS WKWebView) |
| 前端界面 | React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui + TipTap v3 |
| 后端存储 | Rust + SQLite (WAL, 连接池, 内存 LRU, `message_listing` 投影, `conversation_*` 索引) |
| 网络同步 | 自适应多连接并行 IMAP 池 + 常驻阅读连接池 (`READER_SESSION_POOL`) + 自动重试代理 |

## 性能目标

| 场景 | 目标 |
|---|---|
| 启动到列表可交互 | `< 2 s`（开库建表跳过 `< 30 ms`） |
| 常用文件夹切换（热态） | `< 50 ms`（前端 LRU 瞬显 + 后端多文件夹 LRU 后台对账） |
| 单封长邮件（600 KB）打开 | 冷 `< 15 ms` / 热 `< 1 ms` |
| 长时间运行（8h+） | 连接池、详情缓存、页面缓存、iframe DOM 与 WAL 体积均有上限，不随使用时长劣化 |
| 同步速度 | 全夹完整正文 8 路并行、头部 6 路并行、打开即同步、重复空扫跳过写事务 |
