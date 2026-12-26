use crate::{archive, models::*, rules};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, RwLock},
    time::Duration,
};
/// Generation-counted wakeup signal so background workers sleep without
/// high-frequency polling yet wake immediately on local mutations without
/// missed notifications.
#[derive(Default)]
pub(crate) struct WakeSignal {
    generation: Mutex<u64>,
    cv: Condvar,
}
impl WakeSignal {
    pub fn notify(&self) {
        if let Ok(mut gen) = self.generation.lock() {
            *gen = gen.wrapping_add(1);
            self.cv.notify_all();
        }
    }
    pub fn snapshot(&self) -> u64 {
        self.generation.lock().map(|g| *g).unwrap_or(0)
    }
    pub fn wait_timeout_since(&self, seen: u64, timeout: Duration) {
        if timeout.is_zero() {
            return;
        }
        let Ok(guard) = self.generation.lock() else {
            std::thread::sleep(timeout);
            return;
        };
        if *guard != seen {
            return;
        }
        let _ = self
            .cv
            .wait_timeout_while(guard, timeout, |gen| *gen == seen);
    }
}
#[derive(Default)]
pub(crate) struct WakeHub {
    pub operations: WakeSignal,
    pub directory_operations: WakeSignal,
    pub sent_uploads: WakeSignal,
    pub archive_jobs: WakeSignal,
    pub rule_runs: WakeSignal,
    pub eml_imports: WakeSignal,
    pub scheduled: WakeSignal,
    pub realtime: WakeSignal,
}
#[derive(Clone)]
struct CachedCounts {
    stats: Stats,
    folders: Vec<String>,
    remote_folder_unread: Vec<RemoteFolderUnread>,
    account_starred_unread: Vec<AccountUnread>,
}
#[allow(dead_code)]
static LOCAL_COUNT_CACHE: std::sync::Mutex<Option<(std::time::Instant, u32)>> =
    std::sync::Mutex::new(None);

static NO_AUTO_CHECKPOINT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static LAST_WAL_CHECKPOINT_SECS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

const MAX_POOLED_CONNECTIONS: usize = 6;
const MAX_DETAIL_CACHE_ENTRIES: usize = 96;
const MAX_DETAIL_CACHE_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_FOLDER_CANDIDATES_CACHE: usize = 32;
pub(crate) const MAX_CONV_TOTAL_CACHE: usize = 64;

/// 复用 SQLite 连接的 RAII 守卫：离开作用域时自动回滚未提交事务并归还连接池，
/// 避免每次查询都重开连接、重读 schema、重复 2GB mmap/munmap 与丢弃页缓存。
pub struct PooledConnection {
    conn: Option<Connection>,
    pool: Arc<Mutex<Vec<Connection>>>,
}

impl std::ops::Deref for PooledConnection {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        self.conn.as_ref().expect("pooled connection active")
    }
}

impl std::ops::DerefMut for PooledConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.conn.as_mut().expect("pooled connection active")
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        if !conn.is_autocommit() && conn.execute_batch("ROLLBACK").is_err() {
            return;
        }
        if let Ok(mut pool) = self.pool.lock() {
            if pool.len() < MAX_POOLED_CONNECTIONS {
                pool.push(conn);
            }
        }
    }
}

#[derive(Clone)]
struct CachedDetailPayload {
    original_hash: String,
    preview: String,
    body: String,
    has_attachments: bool,
    sender_on_behalf_of: String,
    html: String,
    attachments: Vec<AttachmentInfo>,
    reply_to: Vec<Address>,
    to: Vec<Address>,
    cc: Vec<Address>,
    bcc: Vec<Address>,
    approx_bytes: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDetailItem {
    pub id: String,
    pub detail: Option<Detail>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    db_flags: OpenFlags,
    db_pool: Arc<Mutex<Vec<Connection>>>,
    pub(crate) wake: Arc<WakeHub>,
    detail_cache: Arc<Mutex<Vec<(String, String, bool, CachedDetailPayload)>>>,
    pub(crate) archive_gate: Arc<RwLock<()>>,
    pub(crate) conversation_cache: Arc<Mutex<Option<(i64, Arc<crate::conversation::Index>)>>>,
    counters_cache: Arc<Mutex<Option<(i64, CachedCounts)>>>,
    pub(crate) coverage_cache: Arc<Mutex<Option<(String, i64, crate::paging::Coverage)>>>,
    /// Revision-scoped conversation totals (bounded LRU) and background warmer marker.
    pub(crate) conv_total_cache: Arc<Mutex<Vec<(i64, String, u64)>>>,
    pub(crate) conv_total_inflight: Arc<Mutex<Option<(i64, String)>>>,
    /// 文件夹专用分页路径的「次级来源」候选集（32 槽 LRU）：(修订号, 键, 已排序候选)。
    pub(crate) folder_candidates_cache:
        Arc<Mutex<Vec<(i64, String, Arc<Vec<crate::paging::ConvRow>>)>>>,
    /// 启动预热/同步期间已完成孤立单封增量自愈的投影修订号。
    pub(crate) healed_graph_revision: Arc<std::sync::atomic::AtomicI64>,
    pub(crate) secondary_sources_ready: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) unread_index_ready: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) large_library: Arc<std::sync::atomic::AtomicBool>,
    /// `(conversation_revision, total, saved, bytes)` cache so read/star/preview bumps skip scanning 357k rows.
    totals_cache: Arc<Mutex<Option<(i64, u64, u64, u64)>>>,
    /// `(conversation_revision, account_id, folder, primary_cfi_count)` 32-slot LRU cache.
    pub(crate) folder_cfi_count_cache: Arc<Mutex<Vec<(i64, String, String, u64)>>>,
    /// `(query_revision, account_id_or_empty, pairs_fingerprint, SyncTotals)` cache so 5s polls skip scanning 390k sources.
    sync_totals_cache: Arc<Mutex<Option<(i64, String, String, SyncTotals)>>>,
}

/// server-total 键的两种形态：
/// 新（12-14 起）：`server-total:<account_id>:<folder>`——多账号同名文件夹
/// 不再互相覆盖（知澜 910：两账号各 1 条同名 INBOX，旧键实测 2 / 1）。
/// 旧（历史单账号格式）：`server-total:<folder>`——读侧回退。
/// 歧义判定（知澜 912）：只有首段命中**真实存在的账号 ID** 才当新键；
/// 否则一律当旧键、整段都是文件夹名——旧夹名自身带冒号（如 "a:b"）
/// 不会被误判成新键，代价是真账号 ID 开头的旧夹名理论上仍会歧义（现实罕见）。
/// 旧键因此只作「无歧义时的回退」。
fn parse_server_total_key(key: &str, accounts: &[String]) -> (Option<String>, String) {
    let rest = &key["server-total:".len()..];
    if let Some((head, tail)) = rest.split_once(':') {
        if !head.is_empty() && !tail.is_empty() && accounts.iter().any(|a| a == head) {
            return (Some(head.to_string()), tail.to_string());
        }
    }
    (None, rest.to_string())
}

#[allow(dead_code)]
fn read_account_ids(c: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = c.prepare("SELECT id FROM accounts")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// 读全部 server-total 键并按账号表消歧。
#[allow(dead_code)]
fn read_server_total_pairs(
    c: &rusqlite::Connection,
    accounts: &[String],
) -> rusqlite::Result<Vec<(Option<String>, String)>> {
    let mut st = c.prepare("SELECT key FROM preferences WHERE key LIKE 'server-total:%'")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows
        .filter_map(|r| r.ok())
        .map(|k| parse_server_total_key(&k, accounts))
        .filter(|(_, f)| !f.is_empty())
        .collect())
}

/// 「已收」的口径：只数与 server-total 键同一批「账号×文件夹」里的来源。
/// 旧键（无账号段）保持历史语义——该文件夹名下所有账号都算。
#[allow(dead_code)]
fn count_sources_for_pairs(
    c: &rusqlite::Connection,
    pairs: &[(Option<String>, String)],
) -> rusqlite::Result<i64> {
    if pairs.is_empty() {
        return c.query_row(
            "SELECT count(*) FROM sources WHERE active=1",
            [],
            |row| row.get::<_, i64>(0),
        );
    }
    let mut conds: Vec<String> = Vec::with_capacity(pairs.len());
    let mut args: Vec<String> = Vec::with_capacity(pairs.len() * 2);
    for (acc, folder) in pairs {
        if let Some(a) = acc {
            conds.push("(account_id = ? AND folder = ?)".to_string());
            args.push(a.clone());
        } else {
            conds.push("folder = ?".to_string());
        }
        args.push(folder.clone());
    }
    let sql = format!(
        "SELECT count(*) FROM sources WHERE active=1 AND ({})",
        conds.join(" OR ")
    );
    let mut st = c.prepare(&sql)?;
    st.query_row(rusqlite::params_from_iter(args.iter()), |row| {
        row.get::<_, i64>(0)
    })
}

fn read_account_enabled_map(c: &rusqlite::Connection) -> rusqlite::Result<(Vec<String>, HashSet<String>)> {
    let mut st = c.prepare("SELECT id, coalesce(json_extract(data,'$.enabled'),1) FROM accounts")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)))?;
    let mut all = Vec::new();
    let mut enabled = HashSet::new();
    for row in rows {
        let (id, is_enabled) = row?;
        if is_enabled {
            enabled.insert(id.clone());
        }
        all.push(id);
    }
    Ok((all, enabled))
}

fn count_enabled_sources(
    c: &rusqlite::Connection,
    enabled_accounts: &HashSet<String>,
) -> rusqlite::Result<i64> {
    if enabled_accounts.is_empty() {
        return Ok(0);
    }
    let placeholders = vec!["?"; enabled_accounts.len()].join(",");
    let sql = format!(
        "SELECT count(*) FROM sources WHERE active=1 AND account_id IN ({placeholders})"
    );
    let mut st = c.prepare(&sql)?;
    st.query_row(rusqlite::params_from_iter(enabled_accounts.iter()), |row| {
        row.get::<_, i64>(0)
    })
}

fn count_sources_for_pairs_scoped(
    c: &rusqlite::Connection,
    pairs: &[(Option<String>, String)],
    enabled_accounts: &HashSet<String>,
) -> rusqlite::Result<i64> {
    if enabled_accounts.is_empty() {
        return Ok(0);
    }
    if pairs.is_empty() {
        return count_enabled_sources(c, enabled_accounts);
    }
    let mut conds: Vec<String> = Vec::with_capacity(pairs.len());
    let mut args: Vec<String> = Vec::with_capacity(pairs.len() * 2 + enabled_accounts.len());
    for (acc, folder) in pairs {
        if let Some(a) = acc {
            conds.push("(account_id = ? AND folder = ?)".to_string());
            args.push(a.clone());
            args.push(folder.clone());
        } else {
            let placeholders = vec!["?"; enabled_accounts.len()].join(",");
            conds.push(format!("(folder = ? AND account_id IN ({placeholders}))"));
            args.push(folder.clone());
            args.extend(enabled_accounts.iter().cloned());
        }
    }
    let sql = format!(
        "SELECT count(*) FROM sources WHERE active=1 AND ({})",
        conds.join(" OR ")
    );
    let mut st = c.prepare(&sql)?;
    st.query_row(rusqlite::params_from_iter(args.iter()), |row| {
        row.get::<_, i64>(0)
    })
}

/// 进度条两个数的完整口径（知澜 912）：同一读快照里取两边，
/// 并判断统计是否完整——区分「尚未知（启用账号从未 LIST）」、
/// 「成功列出但无可选目录」与「已取得全部可选目录统计」；停用账号与
/// 已移出可选范围的旧键不计入总数，旧格式键一律判待更新。
#[derive(Debug, Clone)]
pub struct SyncTotals {
    pub server_total: u32,
    pub local_count: u32,
    pub complete: bool,
}

impl Store {
    pub fn sync_progress_totals(&self) -> Result<SyncTotals> {
        self.sync_progress_totals_for_account(None)
    }
    pub fn sync_progress_totals_for_account(&self, account_id: Option<&str>) -> Result<SyncTotals> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)
            .map_err(err)?;
        let cache_key = account_id.unwrap_or("");
        let revision: i64 = tx
            .query_row("SELECT version FROM query_revision WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        let (all_accounts, mut enabled_accounts) = read_account_enabled_map(&tx).map_err(err)?;
        if let Some(target) = account_id.filter(|s| !s.is_empty()) {
            if all_accounts.iter().any(|a| a == target) {
                enabled_accounts.retain(|a| a == target);
            }
        }
        if enabled_accounts.is_empty() {
            return Ok(SyncTotals {
                server_total: 0,
                local_count: 0,
                complete: false,
            });
        }
        // 已完成过 LIST 的账号集合：优先读显式标记，兼容历史直接写入 remote_folders 的库。
        let mut listed_accounts: HashSet<String> = HashSet::new();
        {
            let mut st_listed = tx
                .prepare("SELECT key FROM preferences WHERE key LIKE 'remote-folders-listed:%'")
                .map_err(err)?;
            let lrows = st_listed
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for row in lrows {
                let key = row.map_err(err)?;
                if let Some(acc) = key.strip_prefix("remote-folders-listed:") {
                    if !acc.is_empty() {
                        listed_accounts.insert(acc.to_string());
                    }
                }
            }
        }
        {
            let mut st_rf_acc = tx
                .prepare("SELECT DISTINCT account_id FROM remote_folders")
                .map_err(err)?;
            let arows = st_rf_acc
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for row in arows {
                listed_accounts.insert(row.map_err(err)?);
            }
        }
        let mut expected: HashSet<(String, String)> = HashSet::new();
        {
            let mut st2 = tx
                .prepare(
                    "SELECT rf.account_id, rf.name FROM remote_folders rf
                     JOIN accounts a ON a.id = rf.account_id
                     WHERE coalesce(json_extract(a.data,'$.enabled'),1) != 0
                       AND json_extract(rf.data,'$.selectable') != 0",
                )
                .map_err(err)?;
            let frows = st2
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(err)?;
            for row in frows {
                let (acc, folder) = row.map_err(err)?;
                if enabled_accounts.contains(&acc) {
                    expected.insert((acc, folder));
                }
            }
        }
        let any_account_unknown = enabled_accounts
            .iter()
            .any(|acc| !listed_accounts.contains(acc));

        let mut pairs: Vec<(Option<String>, String)> = Vec::new();
        let mut covered_pairs: HashSet<(String, String)> = HashSet::new();
        let mut server_total: u64 = 0;
        let mut has_legacy = false;
        {
            let mut st = tx
                .prepare("SELECT key, data FROM preferences WHERE key LIKE 'server-total:%'")
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(err)?;
            for row in rows {
                let (key, data) = row.map_err(err)?;
                let (acc, folder) = parse_server_total_key(&key, &all_accounts);
                if folder.is_empty() {
                    continue;
                }
                match acc {
                    Some(a) => {
                        // 停用账号不计入进度统计。
                        if !enabled_accounts.contains(&a) {
                            continue;
                        }
                        // 已列出目录的账号：只计当前可选目录，忽略已删除或变不可选的旧键。
                        if listed_accounts.contains(&a)
                            && !expected.contains(&(a.clone(), folder.clone()))
                        {
                            continue;
                        }
                        server_total = server_total.saturating_add(data.parse::<u64>().unwrap_or(0));
                        covered_pairs.insert((a.clone(), folder.clone()));
                        pairs.push((Some(a), folder));
                    }
                    None => {
                        has_legacy = true;
                        server_total = server_total.saturating_add(data.parse::<u64>().unwrap_or(0));
                        pairs.push((None, folder));
                    }
                }
            }
        }

        let complete = !any_account_unknown && !has_legacy && expected.is_subset(&covered_pairs);
        let meta_fp = format!(
            "{complete}|{any_account_unknown}|{has_legacy}|{server_total}|{}|{:?}",
            enabled_accounts.len(),
            pairs
        );
        if let Ok(guard) = self.sync_totals_cache.lock() {
            if let Some((cached_rev, cached_key, cached_fp, cached)) = guard.as_ref() {
                if *cached_rev == revision && cached_key == cache_key && cached_fp == &meta_fp {
                    return Ok(cached.clone());
                }
            }
        }
        let local_count = if pairs.is_empty() && !any_account_unknown {
            // 所有启用账号都已完成 LIST 且确实没有可选目录：两侧均为 0，不把本地独有夹算进来。
            0
        } else {
            count_sources_for_pairs_scoped(&tx, &pairs, &enabled_accounts)
                .map(|n| n.max(0) as u32)
                .map_err(err)?
        };
        let result = SyncTotals {
            server_total: server_total.min(u32::MAX as u64) as u32,
            local_count,
            complete,
        };
        if let Ok(mut guard) = self.sync_totals_cache.lock() {
            *guard = Some((revision, cache_key.to_string(), meta_fp, result.clone()));
        }
        Ok(result)
    }

    /// Open an already initialized desktop profile without running startup
    /// migrations or recovering tasks that could belong to an active app.
    pub(crate) fn existing(root: PathBuf, writable: bool) -> Self {
        let mut flags = OpenFlags::default();
        flags.remove(OpenFlags::SQLITE_OPEN_CREATE);
        if !writable {
            flags.remove(OpenFlags::SQLITE_OPEN_READ_WRITE);
            flags.insert(OpenFlags::SQLITE_OPEN_READ_ONLY);
        }
        Self {
            root,
            db_flags: flags,
            db_pool: Arc::new(Mutex::new(Vec::new())),
            wake: Arc::new(WakeHub::default()),
            detail_cache: Arc::new(Mutex::new(Vec::new())),
            archive_gate: Arc::new(RwLock::new(())),
            conversation_cache: Arc::new(Mutex::new(None)),
            counters_cache: Arc::new(Mutex::new(None)),
            coverage_cache: Arc::new(Mutex::new(None)),
            conv_total_cache: Arc::new(Mutex::new(Vec::new())),
            conv_total_inflight: Arc::new(Mutex::new(None)),
            folder_candidates_cache: Arc::new(Mutex::new(Vec::new())),
            healed_graph_revision: Arc::new(std::sync::atomic::AtomicI64::new(-1)),
            secondary_sources_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            unread_index_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            large_library: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            totals_cache: Arc::new(Mutex::new(None)),
            folder_cfi_count_cache: Arc::new(Mutex::new(Vec::new())),
            sync_totals_cache: Arc::new(Mutex::new(None)),
        }
    }
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root).map_err(err)?;
        let s = Self {
            root,
            db_flags: OpenFlags::default(),
            db_pool: Arc::new(Mutex::new(Vec::new())),
            wake: Arc::new(WakeHub::default()),
            detail_cache: Arc::new(Mutex::new(Vec::new())),
            archive_gate: Arc::new(RwLock::new(())),
            conversation_cache: Arc::new(Mutex::new(None)),
            counters_cache: Arc::new(Mutex::new(None)),
            coverage_cache: Arc::new(Mutex::new(None)),
            conv_total_cache: Arc::new(Mutex::new(Vec::new())),
            conv_total_inflight: Arc::new(Mutex::new(None)),
            folder_candidates_cache: Arc::new(Mutex::new(Vec::new())),
            healed_graph_revision: Arc::new(std::sync::atomic::AtomicI64::new(-1)),
            secondary_sources_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            unread_index_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            large_library: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            totals_cache: Arc::new(Mutex::new(None)),
            folder_cfi_count_cache: Arc::new(Mutex::new(Vec::new())),
            sync_totals_cache: Arc::new(Mutex::new(None)),
        };
        let db = s.db()?;
        // Ensure local-only pinned mails and auto_contacts tables exist without bumping SCHEMA_VERSION
        let _ = Store::ensure_auto_contacts_table(&db);
        // (avoids expensive schema checks across 370k-row legacy archives).
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pinned_mails(mail_id TEXT PRIMARY KEY, pinned_at INTEGER NOT NULL);",
        )
        .map_err(err)?;
        // 每次启动都把这 20 多个 initialize() 的 DDL 在 5.5GB 的库上过一遍，
        // 索引明明都在也要逐个比对 schema——实测 2,666ms，冷启动一半的时间
        // 花在这。用 user_version 做门禁：版本没变就整段跳过。
        const SCHEMA_VERSION: i32 = 20261207;
        let schema_version: i32 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap_or(0);
        let needs_schema = schema_version < SCHEMA_VERSION;
        if needs_schema {
            db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS accounts(id TEXT PRIMARY KEY,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS messages(id TEXT PRIMARY KEY,account_id TEXT NOT NULL,hash TEXT NOT NULL,data TEXT NOT NULL,UNIQUE(account_id,hash)); CREATE TABLE IF NOT EXISTS sources(account_id TEXT,folder TEXT,remote_id TEXT,mail_id TEXT,active INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(account_id,folder,remote_id)); CREATE INDEX IF NOT EXISTS sources_active ON sources(active,mail_id); CREATE TABLE IF NOT EXISTS rules(id TEXT PRIMARY KEY,position INTEGER,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS logs(id INTEGER PRIMARY KEY,time TEXT,message TEXT); CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY,data TEXT); CREATE TABLE IF NOT EXISTS outbox(id TEXT PRIMARY KEY,status TEXT,data TEXT,raw BLOB); CREATE INDEX IF NOT EXISTS messages_account ON messages(account_id);").map_err(err)?;
            let has_position: bool = db
                .prepare("PRAGMA table_info(accounts)")
                .map_err(err)?
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(err)?
                .any(|r| r.as_deref() == Ok("position"));
            if !has_position {
                db.execute(
                    "ALTER TABLE accounts ADD COLUMN position INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(err)?;
                db.execute("UPDATE accounts SET position = rowid", [])
                    .map_err(err)?;
            }
            let has_active: bool = db
                .prepare("PRAGMA table_info(sources)")
                .map_err(err)?
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(err)?
                .any(|r| r.as_deref() == Ok("active"));
            if !has_active {
                db.execute(
                    "ALTER TABLE sources ADD COLUMN active INTEGER NOT NULL DEFAULT 1",
                    [],
                )
                .map_err(err)?;
            }
            let has_parser_version = db
                .prepare("PRAGMA table_info(messages)")
                .map_err(err)?
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(err)?
                .any(|r| r.as_deref() == Ok("parser_version"));
            if !has_parser_version {
                db.execute(
                    "ALTER TABLE messages ADD COLUMN parser_version INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(err)?;
            }
            db.execute(
                "CREATE INDEX IF NOT EXISTS messages_parser_version ON messages(parser_version)",
                [],
            )
            .map_err(err)?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS folder_mappings(account_id TEXT PRIMARY KEY,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS remote_folders(account_id TEXT NOT NULL,name TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(account_id,name)); CREATE TABLE IF NOT EXISTS contacts(id TEXT PRIMARY KEY,name TEXT NOT NULL,email TEXT NOT NULL COLLATE NOCASE UNIQUE); CREATE TABLE IF NOT EXISTS preferences(key TEXT PRIMARY KEY,data TEXT NOT NULL);")
            .map_err(err)?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS work_items(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, work_date TEXT NOT NULL, data TEXT NOT NULL); CREATE INDEX IF NOT EXISTS work_items_date ON work_items(work_date,id);").map_err(err)?;
            crate::work_items::initialize(&db)?;
            crate::openpgp::init_schema(&db)?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS translation_cache(key TEXT PRIMARY KEY,data TEXT NOT NULL,updated_at INTEGER NOT NULL)").map_err(err)?;
            for (column, definition) in [
                ("error", "TEXT NOT NULL DEFAULT ''"),
                ("updated_at", "TEXT NOT NULL DEFAULT ''"),
                ("scheduled_at", "TEXT NOT NULL DEFAULT ''"),
                ("raw_hash", "TEXT NOT NULL DEFAULT ''"),
                ("send_kind", "TEXT NOT NULL DEFAULT 'scheduled'"),
            ] {
                let exists = db
                    .prepare("PRAGMA table_info(outbox)")
                    .map_err(err)?
                    .query_map([], |r| r.get::<_, String>(1))
                    .map_err(err)?
                    .any(|r| r.as_deref() == Ok(column));
                if !exists {
                    db.execute(
                        &format!("ALTER TABLE outbox ADD COLUMN {column} {definition}"),
                        [],
                    )
                    .map_err(err)?;
                }
            }
            db.execute(
                "CREATE INDEX IF NOT EXISTS outbox_status_scheduled ON outbox(status,scheduled_at)",
                [],
            )
            .map_err(err)?;
            db.execute("UPDATE outbox SET status='uncertain',error='应用在发送完成前退出，请先检查服务端已发送邮件' WHERE status='sending'", []).map_err(err)?;
            // Maintain a small listing projection atomically with every archive write,
            // including rule application, restore and parser migrations. Bodies remain
            // in messages and the original MIME archive; list refreshes never load them.
            let listing =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(err)?;
            listing.execute_batch("
            CREATE INDEX IF NOT EXISTS sources_mail_active ON sources(mail_id, active, folder COLLATE NOCASE, account_id);
            CREATE TABLE IF NOT EXISTS message_listing(id TEXT PRIMARY KEY, account_id TEXT NOT NULL, data TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS listing_account ON message_listing(account_id);
            CREATE TABLE IF NOT EXISTS conversation_revision(id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL);
            INSERT OR IGNORE INTO conversation_revision VALUES(1,0);
            CREATE TRIGGER IF NOT EXISTS listing_insert AFTER INSERT ON messages BEGIN
                INSERT INTO message_listing VALUES(NEW.id,NEW.account_id,json_set(NEW.data,'$.body',''));
                UPDATE conversation_revision SET version=version+1;
            END;
            CREATE TRIGGER IF NOT EXISTS listing_update AFTER UPDATE OF data ON messages BEGIN
                UPDATE message_listing SET account_id=NEW.account_id,data=json_set(NEW.data,'$.body','') WHERE id=NEW.id;
                UPDATE conversation_revision SET version=version+1;
            END;
            CREATE TRIGGER IF NOT EXISTS listing_delete AFTER DELETE ON messages BEGIN
                DELETE FROM message_listing WHERE id=OLD.id;
                UPDATE conversation_revision SET version=version+1;
            END;
            CREATE INDEX IF NOT EXISTS listing_message_id
                ON message_listing(account_id,json_extract(data,'$.messageId'));
            CREATE INDEX IF NOT EXISTS listing_server_message_id
                ON message_listing(account_id,COALESCE(NULLIF(json_extract(data,'$.serverMessageId'),''),json_extract(data,'$.messageId')));
            CREATE INDEX IF NOT EXISTS listing_online_account
                ON message_listing(account_id) WHERE json_extract(data,'$.savedLocally')=0;
            ").map_err(err)?;
            listing.commit().map_err(err)?;
            crate::operations::initialize(&db)?;
            crate::folder_health::initialize(&db)?;
            crate::sync_failures::initialize(&db)?;
            crate::preview_backoff::initialize(&db)?;
            crate::directory_operations::initialize(&db)?;
            crate::sent_uploads::initialize(&db)?;
            crate::rule_operations::initialize(&db)?;
            crate::retention::initialize(&db)?;
            crate::archive_jobs::initialize(&db)?;
            crate::read_cache::initialize(&db)?;
            crate::archive_tier::initialize(&db)?;
            crate::eml_imports::initialize(&db)?;
            crate::rule_runs::initialize(&db)?;
            crate::search::initialize(&db)?;
            crate::paging::initialize(&db)?;
            crate::local_folders::initialize(&db)?;
            crate::mail_tags::initialize(&db)?;
            crate::compose_files::initialize(&db)?;
            crate::notification_open::initialize(&db)?;
            s.migrate_folder_roles()?;
            db.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(err)?;
        } else {
            // user_version 已最新时跳过昂贵的 DDL，但崩溃/重启后的状态恢复（仅触碰小队列表，
            // <1ms）与按需角色迁移必须每次打开都执行，确保不会把中断中的发送/同步任务卡死。
            Self::recover_after_restart(&db)?;
            s.migrate_folder_roles()?;
        }
        // 跨夹次级集合要 (account_id,folder,active,mail_id) 覆盖索引：18 万封的夹
        // 逐行回表要 13.7 秒，索引差集只要几十毫秒。放在 schema 初始化之后（新库
        // 到这里已有 sources 表）；用 pragma_index_list 判断，避免每次启动重跑
        // CREATE INDEX IF NOT EXISTS 触发整份 schema 比对。老库首次启动建一次
        // （365k 行约 0.4 秒）。
        let has_source_folder_index: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_index_list('sources') WHERE name='sources_account_folder')",
                [],
                |row| row.get(0),
            )
            .unwrap_or(true);
        if !has_source_folder_index {
            db.execute_batch(
                "CREATE INDEX IF NOT EXISTS sources_account_folder ON sources(account_id,folder,active,mail_id)",
            )
            .map_err(err)?;
        }
        // 老库已处于当前 SCHEMA_VERSION 时也会补齐 rule_local_history 表与索引。
        crate::rule_operations::ensure_history_tables(&db)?;
        // 列表投影是否完整是数据不变量，不是 schema 迁移：user_version 已是最新
        // 时上面整段会被跳过，于是「message_listing 被删掉/只写了一半」的库
        // 重新打开也不会自愈。每次打开都做一次 COUNT 对比（走覆盖索引，5.5GB
        // 库也是毫秒级），缺失才补，完整时一行都不写。
        {
            let listing =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(err)?;
            let tables_ready: bool = listing
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='message_listing')
                        AND EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='messages')",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(false);
            if tables_ready {
                let listing_incomplete: bool = listing
                    .query_row(
                        "SELECT (SELECT COUNT(*) FROM messages) != (SELECT COUNT(*) FROM message_listing)",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(err)?;
                if listing_incomplete {
                    let repaired = listing
                        .execute(
                            "INSERT INTO message_listing
                         SELECT m.id,m.account_id,json_set(m.data,'$.body','') FROM messages m
                         WHERE NOT EXISTS(SELECT 1 FROM message_listing l WHERE l.id=m.id)",
                            [],
                        )
                        .map_err(err)?;
                    if repaired > 0 {
                        listing
                            .execute(
                                "UPDATE conversation_revision SET version=version+1 WHERE id=1",
                                [],
                            )
                            .map_err(err)?;
                        let has_query_revision: bool = listing.query_row(
                            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='query_revision' AND type='table')",
                            [],
                            |row| row.get(0),
                        ).map_err(err)?;
                        if has_query_revision {
                            listing
                                .execute(
                                    "UPDATE query_revision SET version=version+1 WHERE id=1",
                                    [],
                                )
                                .map_err(err)?;
                        }
                    }
                }
            }
            listing.commit().map_err(err)?;
        }
        drop(db);
        if let Err(error) = s.cleanup_archive_migration() {
            s.log(&format!("存档迁移清理待完成：{error}"))?;
        }
        if crate::archive_location::physical_root(&s.root).is_ok() {
            s.recover_archive_deletion()?;
        }
        if let Err(error) = crate::archive_tier::recover_deletions(&s) {
            s.log(&format!("附加存档删除清理待完成：{error}"))?;
        }
        if let Err(error) = crate::read_cache::maintenance(&s) {
            s.log(&format!("阅读缓存清理待完成：{error}"))?;
        }
        s.refresh_archive_metadata()?;
        if let Err(error) = s.cleanup_old_compose_files() {
            s.log(&format!("写信附件清理待处理：{error}"))?;
        }
        if let Err(error) = s.sanitize_previews_once() {
            s.log(&format!("列表预览清理待处理：{error}"))?;
        }
        s.setup_folder_switch_indexes()?;
        Ok(s)
    }
    /// Lightweight setup for `search_listing_meta` covering index and `folder_secondary_sources`
    /// without bumping `SCHEMA_VERSION`. Small DBs populate synchronously (<5ms); large archives
    /// build once on a deferred background thread so cold startup stays instant.
    fn setup_folder_switch_indexes(&self) -> Result<()> {
        let (has_meta_idx, has_unread_idx, fss_ready, is_large, ddl_changed) = {
            let need_fss_triggers = self.setting("fss-triggers-v2")?.as_deref() != Some("1");
            let db = self.db()?;
            if need_fss_triggers {
                db.execute_batch(
                    "CREATE TABLE IF NOT EXISTS folder_secondary_sources(
                        account_id TEXT NOT NULL,
                        folder TEXT NOT NULL,
                        mail_id TEXT NOT NULL,
                        PRIMARY KEY(account_id, folder, mail_id)
                    ) WITHOUT ROWID;
                    DROP TRIGGER IF EXISTS fss_source_insert;
                    DROP TRIGGER IF EXISTS fss_source_activate;
                    DROP TRIGGER IF EXISTS fss_doc_insert;
                    DROP TRIGGER IF EXISTS fss_doc_folder_update;
                    CREATE TRIGGER fss_source_insert
                    AFTER INSERT ON sources WHEN NEW.active=1 BEGIN
                        INSERT OR IGNORE INTO folder_secondary_sources(account_id,folder,mail_id)
                        SELECT NEW.account_id,NEW.folder,NEW.mail_id
                        WHERE EXISTS(SELECT 1 FROM search_documents d WHERE d.mail_id=NEW.mail_id AND d.source_folder!=NEW.folder)
                          AND NOT EXISTS(SELECT 1 FROM folder_secondary_sources f WHERE f.account_id=NEW.account_id AND f.folder=NEW.folder AND f.mail_id=NEW.mail_id);
                    END;
                    CREATE TRIGGER fss_source_activate
                    AFTER UPDATE OF active ON sources WHEN NEW.active=1 BEGIN
                        INSERT OR IGNORE INTO folder_secondary_sources(account_id,folder,mail_id)
                        SELECT NEW.account_id,NEW.folder,NEW.mail_id
                        WHERE EXISTS(SELECT 1 FROM search_documents d WHERE d.mail_id=NEW.mail_id AND d.source_folder!=NEW.folder)
                          AND NOT EXISTS(SELECT 1 FROM folder_secondary_sources f WHERE f.account_id=NEW.account_id AND f.folder=NEW.folder AND f.mail_id=NEW.mail_id);
                    END;
                    CREATE TRIGGER fss_doc_insert
                    AFTER INSERT ON search_documents BEGIN
                        INSERT OR IGNORE INTO folder_secondary_sources(account_id,folder,mail_id)
                        SELECT DISTINCT s.account_id,s.folder,s.mail_id FROM sources s
                        WHERE s.mail_id=NEW.mail_id AND s.active=1 AND s.folder!=NEW.source_folder
                          AND NOT EXISTS(SELECT 1 FROM folder_secondary_sources f WHERE f.account_id=s.account_id AND f.folder=s.folder AND f.mail_id=s.mail_id);
                    END;
                    CREATE TRIGGER fss_doc_folder_update
                    AFTER UPDATE OF source_folder ON search_documents WHEN NEW.source_folder IS NOT OLD.source_folder BEGIN
                        INSERT OR IGNORE INTO folder_secondary_sources(account_id,folder,mail_id)
                        SELECT DISTINCT s.account_id,s.folder,s.mail_id FROM sources s
                        WHERE s.mail_id=NEW.mail_id AND s.active=1 AND s.folder!=NEW.source_folder
                          AND NOT EXISTS(SELECT 1 FROM folder_secondary_sources f WHERE f.account_id=s.account_id AND f.folder=s.folder AND f.mail_id=s.mail_id);
                    END;
                    INSERT OR REPLACE INTO preferences(key,data) VALUES('fss-triggers-v2','1');",
                )
                .map_err(err)?;
            }
            let has_meta_idx: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='search_listing_meta')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            let has_unread_idx: bool = db
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN ('search_unread_active','search_starred_active','search_trashed_time')) = 3",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            let is_large: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM search_documents LIMIT 1 OFFSET 20000)",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            let fss_ready = db
                .query_row(
                    "SELECT data FROM preferences WHERE key='secondary-sources-ready-v1'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(err)?
                .as_deref()
                == Some("1");
            (has_meta_idx, has_unread_idx, fss_ready, is_large, need_fss_triggers)
        };
        if ddl_changed {
            self.close_idle_connections();
        }
        self.large_library
            .store(is_large, std::sync::atomic::Ordering::Release);
        self.secondary_sources_ready
            .store(fss_ready, std::sync::atomic::Ordering::Release);
        self.unread_index_ready
            .store(has_unread_idx, std::sync::atomic::Ordering::Release);
        if !has_meta_idx || !has_unread_idx || !fss_ready {
            if !is_large {
                Self::populate_secondary_sources_and_indexes(
                    self,
                    !has_meta_idx,
                    !has_unread_idx,
                    !fss_ready,
                )?;
            } else {
                let bg = self.clone();
                let need_meta = !has_meta_idx;
                let need_unread = !has_unread_idx;
                let need_fss = !fss_ready;
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let started = std::time::Instant::now();
                    match Self::populate_secondary_sources_and_indexes(
                        &bg,
                        need_meta,
                        need_unread,
                        need_fss,
                    ) {
                        Ok(()) => bg.log_diagnostic(
                            "INFO",
                            "perf",
                            &format!(
                                "folder_switch_indexes ready meta={} unread={} fss={} {}ms",
                                need_meta,
                                need_unread,
                                need_fss,
                                started.elapsed().as_millis()
                            ),
                        ),
                        Err(e) => bg.log_diagnostic(
                            "WARN",
                            "perf",
                            &format!("folder_switch_indexes deferred: {e}"),
                        ),
                    }
                });
            }
        }
        // 自动收录历史往来邮箱与姓名（大库延后 2.5s 在后台执行，不阻塞冷启动）。
        if self.setting("auto-contacts-v1")?.as_deref() != Some("1") {
            if !is_large {
                let _ = self.sync_auto_contacts();
            } else {
                let bg = self.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(2500));
                    let started = std::time::Instant::now();
                    match bg.sync_auto_contacts() {
                        Ok(count) => bg.log_diagnostic(
                            "INFO",
                            "perf",
                            &format!(
                                "auto_contacts synced count={count} {}ms",
                                started.elapsed().as_millis()
                            ),
                        ),
                        Err(e) => bg.log_diagnostic(
                            "WARN",
                            "perf",
                            &format!("auto_contacts deferred: {e}"),
                        ),
                    }
                });
            }
        }
        // 老版本因全库重建导致 WAL 膨胀（如 1.9GB）时，在启动后后台轻摊回收，不阻塞冷启动。
        let wal_mb = std::fs::metadata(self.root.join("mail.sqlite3-wal"))
            .map(|m| m.len() / (1024 * 1024))
            .unwrap_or(0);
        if wal_mb >= 64 {
            let bg = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let started = std::time::Instant::now();
                let _ = bg.checkpoint_wal();
                let after_mb = std::fs::metadata(bg.root.join("mail.sqlite3-wal"))
                    .map(|m| m.len() / (1024 * 1024))
                    .unwrap_or(0);
                bg.log_diagnostic(
                    "INFO",
                    "perf",
                    &format!(
                        "startup_wal_cleanup {}MB -> {}MB ({}ms)",
                        wal_mb,
                        after_mb,
                        started.elapsed().as_millis()
                    ),
                );
            });
        }
        Ok(())
    }
    fn populate_secondary_sources_and_indexes(
        store: &Store,
        create_meta_idx: bool,
        create_unread_idx: bool,
        fill_fss: bool,
    ) -> Result<()> {
        if create_meta_idx {
            let db = store.db()?;
            db.execute_batch(
                "CREATE INDEX IF NOT EXISTS search_listing_meta ON search_documents(mail_id,account_id,instant,is_read,starred,trashed,has_attachments,saved_locally,local_folder,body_known,size);",
            )
            .map_err(err)?;
        }
        if create_unread_idx {
            let db = store.db()?;
            db.execute_batch(
                "CREATE INDEX IF NOT EXISTS search_unread_active ON search_documents(mail_id,account_id,starred,source_folder) WHERE is_read=0 AND trashed=0;
                 CREATE INDEX IF NOT EXISTS search_starred_active ON search_documents(instant DESC,mail_id,account_id) WHERE starred=1 AND trashed=0;
                 CREATE INDEX IF NOT EXISTS search_trashed_time ON search_documents(instant DESC,mail_id,account_id) WHERE trashed=1;",
            )
            .map_err(err)?;
            store
                .unread_index_ready
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if create_meta_idx || create_unread_idx {
            store.close_idle_connections();
        }
        if fill_fss {
            let mut db = store.db()?;
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO folder_secondary_sources(account_id,folder,mail_id)
                 SELECT s.account_id,s.folder,s.mail_id
                 FROM sources s
                 JOIN search_documents d ON d.mail_id=s.mail_id
                 WHERE s.active=1 AND s.folder!=d.source_folder",
                [],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR REPLACE INTO preferences(key,data) VALUES('secondary-sources-ready-v1','1')",
                [],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
            store
                .secondary_sources_ready
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }
    /// Lightweight (<1ms) startup crash/restart recovery for small queue/session tables
    /// when `SCHEMA_VERSION` is already current and full DDL initialization is skipped.
    fn recover_after_restart(db: &Connection) -> Result<()> {
        db.execute_batch(
            "UPDATE outbox SET status='uncertain',error='应用在发送完成前退出，请先检查服务端已发送邮件' WHERE status='sending';
            UPDATE server_operations SET status='queued',next_attempt=0 WHERE status='running';
            UPDATE archive_jobs SET status='queued',revision=revision+1,error='应用退出后继续补存' WHERE status='running';
            UPDATE directory_operations SET status='queued' WHERE status='preparing';
            UPDATE directory_operations SET status='uncertain',error='文件夹操作已提交但确认未保存；请核对原目录和目标目录，不会自动重发' WHERE status='submitted';
            UPDATE directory_operations SET status='confirmed' WHERE status='verifying';
            UPDATE directory_operations SET status='cleanup_pending' WHERE status='cleanup_running';
            UPDATE directory_operations SET status='cleanup_uncertain',error='原目录移除已提交但结果未确认；先只读核对，不会自动再次移除' WHERE status='cleanup_submitted';
            UPDATE eml_import_jobs SET status='interrupted',revision=revision+1,error='interrupted' WHERE status IN ('prepared','queued','running');
            UPDATE eml_import_items SET path='',fingerprint='' WHERE (path!='' OR fingerprint!='') AND job_id IN (SELECT id FROM eml_import_jobs WHERE status!='running');
            UPDATE rule_runs SET status='queued',revision=revision+1,error='应用退出后继续规则处理' WHERE status='running';
            UPDATE sent_uploads SET status='queued',target='',validity=0 WHERE status='preparing';
            UPDATE sent_uploads SET status='uncertain',error='上传已提交但确认未保存；只能核对，不会自动重复上传' WHERE status='submitted';
            UPDATE sent_uploads SET status=CASE WHEN uid IS NOT NULL THEN 'confirmed' WHEN origin='smtpReported' AND verification_attempts<5 THEN 'checking' ELSE 'uncertain' END WHERE status='verifying';
            UPDATE sent_uploads SET status='uncertain' WHERE status='checking' AND (origin!='smtpReported' OR verification_attempts>=5);
            UPDATE sent_uploads SET status='checking',origin='smtpReported',verification_attempts=0,next_attempt=0,error='服务器报告 SMTP 已保存，等待只读核对；不会再次上传'
            WHERE status='blocked' AND target!='' AND validity>0 AND uid IS NULL
            AND error='服务器明确拒绝上传，原件尚未传输：Mail has saved by smtp!'
            AND EXISTS(SELECT 1 FROM accounts a WHERE a.id=sent_uploads.account_id AND json_extract(a.data,'$.provider')='qq');
            DELETE FROM compose_sessions;
            UPDATE work_items SET data=json_remove(data,'$.estimatedMinutes','$.actualMinutes')
            WHERE json_valid(data) AND (json_type(data,'$.estimatedMinutes') IS NOT NULL OR json_type(data,'$.actualMinutes') IS NOT NULL);",
        )
        .map_err(err)?;
        crate::rule_runs::requeue_false_positive_content_changed(db);
        Ok(())
    }
    /// Older builds filled `preview` with MIME structure ("This is a
    /// multi-part message…", boundary lines) because the snippet was cut from
    /// the raw body without parsing. Clear those once; the next sweep refills
    /// them from the same 512-byte slice with the structured parser.
    fn sanitize_previews_once(&self) -> Result<()> {
        const KEY: &str = "preview-sanitized-v8";
        if self.setting(KEY)?.is_some() {
            return Ok(());
        }
        let mut db = self.db()?;
        // 仅扫可能含脏预览的候选行（无空格的短/长 Base64、MIME 结构头或残留 QP），
        // 再交由 Rust `preview_is_dirty` 精准判定，彻底避免 SQL 误伤正常英文正文。
        let candidates: Vec<(String, String)> = {
            let mut stmt = db
                .prepare(
                    "SELECT id, json_extract(data,'$.preview')
                     FROM message_listing
                     WHERE coalesce(json_extract(data,'$.preview'),'') != ''
                       AND (
                         json_extract(data,'$.preview') LIKE '--%'
                         OR json_extract(data,'$.preview') LIKE '%Content-Transfer-%'
                         OR json_extract(data,'$.preview') LIKE '%Content-Type:%'
                         OR json_extract(data,'$.preview') LIKE '%multi-part message%'
                         OR json_extract(data,'$.preview') LIKE '%NextPart%'
                         OR json_extract(data,'$.preview') LIKE '%boundary=%'
                         OR json_extract(data,'$.preview') LIKE '%=%'
                         OR (instr(trim(json_extract(data,'$.preview')), ' ') = 0
                             AND length(trim(json_extract(data,'$.preview'))) >= 12)
                       )",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?;
            rows.filter_map(|r| r.ok())
                .filter(|(_, p)| Self::preview_is_dirty(p))
                .collect()
        };
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut removed = 0usize;
        for (id, _) in &candidates {
            removed += tx
                .execute(
                    "UPDATE messages SET data=json_set(data,'$.preview','') WHERE id=?1",
                    params![id],
                )
                .map_err(err)?;
        }
        // 旧版 preview_is_dirty 曾误判无标点英文正文为 Base64 并写入 preview_retry；
        // 清空历史 empty 退避记录，让这批正常英文邮件重新参与补全。
        let cleared_retries = tx
            .execute("DELETE FROM preview_retry WHERE last_kind='empty'", [])
            .map_err(err)?;
        tx.execute(
            "INSERT INTO preferences(key,data) VALUES(?1,'1') ON CONFLICT(key) DO UPDATE SET data='1'",
            params![KEY],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        if removed > 0 || cleared_retries > 0 {
            self.log(&format!(
                "已清理 {removed} 条异常列表预览并重置 {cleared_retries} 条历史预览退避记录，将自动重建"
            ))?;
        }
        Ok(())
    }
    // Write transactions use IMMEDIATE so the busy timeout applies before any
    // snapshot is read. DEFERRED read-to-write upgrades can fail with BUSY_SNAPSHOT.
    // A folder sweep can hold the single WAL writer for several seconds while it
    // ingests a batch; 10s was short enough that translation, read-cache and
    // status writes failed with "database is locked" (observed 2026-12-01).
    fn open_db_connection(&self) -> Result<Connection> {
        let c = Connection::open_with_flags(self.root.join("mail.sqlite3"), self.db_flags)
            .map_err(err)?;
        c.busy_timeout(std::time::Duration::from_secs(60))
            .map_err(err)?;
        let writable = self.db_flags.contains(OpenFlags::SQLITE_OPEN_READ_WRITE);
        if writable {
            // 保持 ~16MB（4000 页）非阻塞 PASSIVE 自动 checkpoint，防止日常使用中 WAL 无限膨胀
            // 到数 GB 拖慢所有读写；只有大批量同步时会主动配合 PASSIVE 摊销。
            let _ = c.pragma_update(None, "wal_autocheckpoint", 4000);
            let _ = c.execute_batch("PRAGMA optimize;");
            c.pragma_update(None, "synchronous", "NORMAL")
                .map_err(err)?;
        }
        // 临时表放内存，避免大分页/排序落盘等 IO。
        let _ = c.pragma_update(None, "temp_store", 2);
        // 复用连接池后页缓存真正跨查询命中：每条复用连接保留 64 MB 热页缓存 +
        // 2 GB mmap（上限 6 连接约 384 MB，长时间使用内存可控且不抖动 TLB）。
        let _ = c.pragma_update(None, "cache_size", -65536_i64);
        let _ = c.pragma_update(None, "mmap_size", 2147483648_i64);
        Ok(c)
    }
    pub(crate) fn close_idle_connections(&self) {
        if let Ok(mut pool) = self.db_pool.lock() {
            pool.clear();
        }
    }
    pub fn db(&self) -> Result<PooledConnection> {
        let cached = self.db_pool.lock().ok().and_then(|mut pool| pool.pop());
        let conn = match cached {
            Some(c) => c,
            None => self.open_db_connection()?,
        };
        Ok(PooledConnection {
            conn: Some(conn),
            pool: self.db_pool.clone(),
        })
    }
    pub(crate) fn set_no_auto_checkpoint(on: bool) {
        NO_AUTO_CHECKPOINT.store(on, std::sync::atomic::Ordering::Relaxed);
    }
    /// 收完做一次整体写回并截断 WAL：这是唯一一次大的随机写，发生在
    /// 用户已经不用等的时候。
    /// WAL 涨到阈值就摊一次 PASSIVE checkpoint（不阻塞读者）。别攒到
    /// 几百 MB 一次性还账，那一次就是十几秒。
    pub fn maybe_checkpoint_wal(&self, threshold_mb: u64) {
        let path = self.root.join("mail.sqlite3-wal");
        let big = std::fs::metadata(&path)
            .map(|m| m.len() / (1024 * 1024) >= threshold_mb)
            .unwrap_or(false);
        if !big {
            return;
        }
        if let Ok(db) = self.db() {
            let _ = db.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        }
    }
    /// WAL 涨到阈值就摊一次 PASSIVE checkpoint（不阻塞读者），最多每 60 秒一次。
    pub fn maybe_checkpoint_wal_throttled(&self, threshold_mb: u64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let last = LAST_WAL_CHECKPOINT_SECS.load(std::sync::atomic::Ordering::Relaxed);
        if now.saturating_sub(last) < 60 {
            return;
        }
        if LAST_WAL_CHECKPOINT_SECS
            .compare_exchange(
                last,
                now,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Relaxed,
            )
            .is_err()
        {
            return;
        }
        self.maybe_checkpoint_wal(threshold_mb);
    }
    pub fn checkpoint_wal(&self) -> Result<()> {
        let db = self.db()?;
        // 先走完全不阻塞任何读写的 PASSIVE checkpoint。
        db.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")
            .map_err(err)?;
        // 仅当 WAL 仍大于 64MB 时，用短超时（250ms）尝试截断回收磁盘空间，
        // 绝不拿着 60s busy_timeout 阻塞用户的设置/规则保存。
        let wal_mb = std::fs::metadata(self.root.join("mail.sqlite3-wal"))
            .map(|m| m.len() / (1024 * 1024))
            .unwrap_or(0);
        if wal_mb >= 64 {
            let _ = db.busy_timeout(std::time::Duration::from_millis(250));
            let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            let _ = db.busy_timeout(std::time::Duration::from_secs(60));
        }
        Ok(())
    }
    pub fn accounts(&self) -> Result<Vec<Account>> {
        let db = self.db()?;
        let mut q = db
            .prepare("SELECT data FROM accounts ORDER BY position, rowid")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect()
    }
    pub(crate) fn accounts_in(db: &Connection) -> Result<Vec<Account>> {
        let mut q = db
            .prepare("SELECT data FROM accounts ORDER BY position, rowid")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn account(&self, id: &str) -> Result<Account> {
        crate::remote::ReceiveLookup::new(self)?.account(id)
    }
    pub fn save_account(&self, a: &Account) -> Result<()> {
        a.validate()?;
        self.db()?
            .execute(
                "INSERT INTO accounts(id,data,position)
             VALUES(?1,?2,COALESCE((SELECT MAX(position)+1 FROM accounts),0))
             ON CONFLICT(id) DO UPDATE SET data=excluded.data",
                params![a.id, serde_json::to_string(a).map_err(err)?],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn reorder_accounts(&self, ids: &[String]) -> Result<()> {
        let mut seen = HashSet::new();
        for id in ids {
            if id.is_empty() || !seen.insert(id.as_str()) {
                return Err("账号排序列表包含重复或无效项".into());
            }
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let existing: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT id FROM accounts ORDER BY position, rowid")
                .map_err(err)?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
        };
        let existing_set: HashSet<&str> = existing.iter().map(String::as_str).collect();
        if ids.iter().any(|id| !existing_set.contains(id.as_str())) {
            return Err("账号列表已变化，请刷新后重试排序".into());
        }
        let mut ordered = ids.to_vec();
        for id in existing {
            if !seen.contains(id.as_str()) {
                ordered.push(id);
            }
        }
        for (index, id) in ordered.iter().enumerate() {
            tx.execute(
                "UPDATE accounts SET position=?2 WHERE id=?1",
                params![id, index as i64],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
    // Local preferences do not require credentials or a server connection test.
    pub(crate) fn setting(&self, key: &str) -> Result<Option<String>> {
        let db = self.db()?;
        db.query_row(
            "SELECT data FROM preferences WHERE key=?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(err)
    }

    pub(crate) fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let db = self.db()?;
        db.execute(
            "INSERT INTO preferences(key,data) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET data=excluded.data",
            params![key, value],
        )
        .map_err(err)?;
        Ok(())
    }

    pub(crate) fn clear_setting(&self, key: &str) -> Result<()> {
        let db = self.db()?;
        db.execute("DELETE FROM preferences WHERE key = ?1", params![key])
            .map_err(err)?;
        Ok(())
    }

    pub fn edit_account_preferences(&self, account: &Account) -> Result<()> {
        account.validate()?;
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let data: String = tx
            .query_row(
                "SELECT data FROM accounts WHERE id=?1",
                [&account.id],
                |r| r.get(0),
            )
            .map_err(err)?;
        let mut current: Account = serde_json::from_str(&data).map_err(err)?;
        if !current.same_connection(account) {
            return Err("连接配置已变化，请重新验证并保存".into());
        }
        current.name = account.name.clone();
        current.save_locally = account.save_locally;
        tx.execute(
            "UPDATE accounts SET data=?2 WHERE id=?1",
            params![current.id, serde_json::to_string(&current).map_err(err)?],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }
    /// Atomically flip `enabled` inside an immediate transaction so toggling
    /// during an active sync never overwrites concurrent `last_sync`, `error`,
    /// preferences, or retention updates.
    pub fn toggle_account_enabled(&self, id: &str) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let data: String = tx
            .query_row("SELECT data FROM accounts WHERE id=?1", [id], |r| r.get(0))
            .map_err(err)?;
        let mut current: Account = serde_json::from_str(&data).map_err(err)?;
        current.enabled = !current.enabled;
        let enabled = current.enabled;
        tx.execute(
            "UPDATE accounts SET data=?2 WHERE id=?1",
            params![current.id, serde_json::to_string(&current).map_err(err)?],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(enabled)
    }
    /// 实时连接挂上时的侧栏提示（知澜 924）：在 Immediate 事务内条件更新——
    /// 仅当账号仍启用、连接配置未变，且当前告警属于断线/传输错误时，才改为
    /// 「连接已恢复，正在补查」；绝不覆盖认证/配额等非断线错误或并发修改的设置。
    /// 返回是否实际写入变更，便于调用方按需推送 mail-updated。
    pub fn mark_reconnect_pending(&self, account: &Account) -> Result<bool> {
        const RECONNECT_PENDING: &str = "连接已恢复，正在补查";
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let data: Option<String> = tx
            .query_row(
                "SELECT data FROM accounts WHERE id=?1",
                [&account.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let mut changed = false;
        if let Some(data) = data {
            let mut current: Account = serde_json::from_str(&data).map_err(err)?;
            if current.enabled && current.same_connection(account) {
                if let Some(existing) = current.error.as_deref() {
                    if existing != RECONNECT_PENDING
                        && crate::network::is_transport_failure(existing)
                    {
                        current.error = Some(RECONNECT_PENDING.to_string());
                        tx.execute(
                            "UPDATE accounts SET data=?2 WHERE id=?1",
                            params![account.id, serde_json::to_string(&current).map_err(err)?],
                        )
                        .map_err(err)?;
                        changed = true;
                    }
                }
            }
        }
        tx.commit().map_err(err)?;
        Ok(changed)
    }

    // A completed sync may have begun before local preferences were edited.
    pub fn save_sync_status(&self, account: &Account) -> Result<()> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let data: Option<String> = tx
            .query_row(
                "SELECT data FROM accounts WHERE id=?1",
                [&account.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if let Some(data) = data {
            let mut current: Account = serde_json::from_str(&data).map_err(err)?;
            if current.same_connection(account) {
                // A long sweep may fail after a newer inbox job succeeds. Its
                // old checkpoint must not move the latest success backwards.
                if let Some(incoming) = account
                    .last_sync
                    .as_deref()
                    .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
                {
                    let prior = current
                        .last_sync
                        .as_deref()
                        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok());
                    if prior.is_none_or(|prior| incoming >= prior) {
                        current.last_sync = account.last_sync.clone();
                    }
                }
                current.error = account.error.clone();
                tx.execute(
                    "UPDATE accounts SET data=?2 WHERE id=?1",
                    params![current.id, serde_json::to_string(&current).map_err(err)?],
                )
                .map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }
    pub fn edit_account(&self, a: &Account) -> Result<()> {
        let old = self.account(&a.id)?;
        if a.email != old.email {
            return Err("修改邮箱地址请添加新账号，已有存档仍保留原账号来源".into());
        }
        a.validate()?;
        let source_changed = old.protocol != a.protocol
            || old.incoming_host != a.incoming_host
            || old.incoming_port != a.incoming_port
            || old.username != a.username;
        let mut next = a.clone();
        next.enabled = old.enabled;
        next.last_sync = if source_changed {
            None
        } else {
            old.last_sync.clone()
        };
        next.error = None;
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        tx.execute(
            "UPDATE accounts SET data=json_set(?2,'$.serverRetentionDays',json_extract(data,'$.serverRetentionDays')) WHERE id=?1",
            params![a.id, serde_json::to_string(&next).map_err(err)?],
        )
        .map_err(err)?;
        if crate::operations::identity(&old) != crate::operations::identity(a) {
            tx.execute("UPDATE folder_health SET identity=?2,reason='账号配置已修改，旧来源须经完整收取重新核对' WHERE account_id=?1", params![a.id,crate::operations::identity(a)]).map_err(err)?;
            tx.execute("UPDATE server_operations SET status='blocked',revision=revision+1,error='账号连接配置已变化，请重新收取后再操作' WHERE account_id=?1 AND status NOT IN ('completed','dismissed')", [&a.id]).map_err(err)?;
        }
        if source_changed {
            let removed = tx
                .execute("DELETE FROM folder_health WHERE account_id=?1", [&a.id])
                .map_err(err)?;
            if removed > 0 {
                tx.execute(
                    "UPDATE conversation_revision SET version=version+1 WHERE id=1",
                    [],
                )
                .map_err(err)?;
            }
            tx.execute("DELETE FROM sources WHERE account_id=?1", [&a.id])
                .map_err(err)?;
            tx.execute("DELETE FROM remote_folders WHERE account_id=?1", [&a.id])
                .map_err(err)?;
            tx.execute(
                "DELETE FROM preferences WHERE key=?1 OR key LIKE ?2",
                params![
                    format!("remote-folders-listed:{}", a.id),
                    format!("server-total:{}:%", a.id)
                ],
            )
            .map_err(err)?;
            tx.execute("DELETE FROM folder_mappings WHERE account_id=?1", [&a.id])
                .map_err(err)?;
            tx.execute("DELETE FROM folder_retention WHERE account_id=?1", [&a.id])
                .map_err(err)?;
            tx.execute("DELETE FROM sync_failures WHERE account_id=?1", [&a.id])
                .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
    pub fn remove_account(&self, id: &str) -> Result<()> {
        // Remove cache records before deleting online message rows: the
        // message-delete trigger removes index rows but cannot know file names.
        if let Err(error) = crate::read_cache::remove_account(self, id) {
            let _ = self.log(&format!("移除账号前的阅读缓存清理未完成：{error}"));
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        Self::remove_account_in(&tx, id, false)?;
        tx.commit().map_err(err)?;
        self.log("已移除账号，所有本地存档均已保留")
    }
    pub(crate) fn remove_account_in(
        db: &Connection,
        id: &str,
        archives_deleted: bool,
    ) -> Result<()> {
        db.execute(
            "DELETE FROM messages WHERE account_id=?1 AND json_extract(data,'$.savedLocally')=0",
            [id],
        )
        .map_err(err)?;
        db.execute("DELETE FROM folder_health WHERE account_id=?1", [id])
            .map_err(err)?;
        db.execute("DELETE FROM folder_mappings WHERE account_id=?1", [id])
            .map_err(err)?;
        db.execute("DELETE FROM remote_folders WHERE account_id=?1", [id])
            .map_err(err)?;
        db.execute(
            "DELETE FROM preferences WHERE key=?1 OR key LIKE ?2",
            params![
                format!("remote-folders-listed:{id}"),
                format!("server-total:{id}:%")
            ],
        )
        .map_err(err)?;
        db.execute("DELETE FROM folder_retention WHERE account_id=?1", [id])
            .map_err(err)?;
        db.execute("DELETE FROM sync_failures WHERE account_id=?1", [id])
            .map_err(err)?;
        db.execute(
            "UPDATE archive_jobs SET status='cancelled',revision=revision+1,error=CASE WHEN ?2 THEN '账号已移除，本地存档已按确认范围清理' ELSE '账号已移除，本地存档保留' END WHERE json_extract(data,'$.accountId')=?1 AND status!='completed'",
            rusqlite::params![id, archives_deleted],
        )
        .map_err(err)?;
        crate::rule_runs::cancel_account_in(db, id)?;
        db.execute("UPDATE eml_import_jobs SET status='cancelled',revision=revision+1,error='accountRemoved' WHERE account_id=?1 AND status IN ('prepared','queued','running')",[id]).map_err(err)?;
        db.execute("UPDATE eml_import_items SET path='',fingerprint='' WHERE job_id IN (SELECT id FROM eml_import_jobs WHERE account_id=?1)",[id]).map_err(err)?;
        db.execute("UPDATE server_operations SET status='blocked',revision=revision+1,error='账号已移除' WHERE account_id=?1 AND status NOT IN ('completed','dismissed')", [id]).map_err(err)?;
        db.execute("DELETE FROM accounts WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }
    pub fn rules(&self) -> Result<Vec<Rule>> {
        let db = self.db()?;
        let mut q = db
            .prepare("SELECT data FROM rules ORDER BY position")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn save_rules(&self, rs: &[Rule]) -> Result<()> {
        for r in rs {
            rules::validate(r).map_err(|e| {
                let label = r.name.trim();
                if label.is_empty() {
                    e
                } else {
                    format!("规则「{label}」：{e}")
                }
            })?;
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        tx.execute("DELETE FROM rules", []).map_err(err)?;
        for (i, r) in rs.iter().enumerate() {
            tx.execute(
                "INSERT INTO rules VALUES(?1,?2,?3)",
                params![r.id, i, serde_json::to_string(r).map_err(err)?],
            )
            .map_err(err)?;
        }
        let hash = crate::rule_runs::configuration(rs)?;
        let ids = {
            let mut q = tx.prepare("SELECT id FROM rule_runs WHERE status IN ('queued','running','paused','blocked') AND json_extract(data,'$.configuration')!=?1").map_err(err)?;
            let rows = q
                .query_map([hash], |row| row.get::<_, String>(0))
                .map_err(err)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?
        };
        if !ids.is_empty() {
            crate::rule_runs::cancel_in(&tx, &ids)?;
        }
        tx.commit().map_err(err)
    }
    pub fn mail(&self, id: &str) -> Result<Mail> {
        Self::mail_in(&*self.db()?, id)
    }
    pub(crate) fn mail_in(db: &Connection, id: &str) -> Result<Mail> {
        let raw: String = db
            .prepare_cached("SELECT data FROM messages WHERE id=?1")
            .map_err(err)?
            .query_row([id], |r| r.get(0))
            .map_err(err)?;
        serde_json::from_str(&raw).map_err(err)
    }
    #[cfg(test)]
    pub fn update_mail(&self, m: &Mail) -> Result<()> {
        Self::update_mail_in(&*self.db()?, m)
    }
    pub(crate) fn update_mail_in(db: &Connection, m: &Mail) -> Result<()> {
        db.execute(
            "UPDATE messages SET data=?2 WHERE id=?1",
            params![m.id, serde_json::to_string(m).map_err(err)?],
        )
        .map_err(err)?;
        Ok(())
    }
    /// Fill the list-row preview for one message that is already stored.
    /// List previews must never show MIME structure or an encoded payload. Both
    /// the header-only snippet path and the full-body parser can produce one, so
    /// every write to `messages` funnels through here.
    pub(crate) fn tidy_preview(text: &str) -> String {
        if Self::preview_is_dirty(text) {
            return String::new();
        }
        text.trim().to_string()
    }

    /// A stored preview that shows MIME structure or an encoded payload instead of
    /// the message text. Used both when writing and when deciding whether an old
    /// row needs refetching.
    pub(crate) fn preview_is_dirty(text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        let lower = trimmed.to_lowercase();
        // MIME boundary lines start with `--` followed by an unbroken boundary token
        // (e.g. `--=_Part_...`, `--000000...`), NOT `--> Dear...` or `-- ` signature markers.
        let starts_with_mime_boundary = if let Some(rest) = trimmed.strip_prefix("--") {
            let first_token = rest.split_whitespace().next().unwrap_or("");
            !rest.starts_with('>')
                && !rest.starts_with(char::is_whitespace)
                && first_token.len() >= 8
                && !first_token.chars().all(|c| c == '-' || c == '=' || c == '_')
        } else {
            false
        };
        if starts_with_mime_boundary
            || lower.contains("content-transfer-")
            || lower.contains("content-type:")
            || lower.contains("multipart")
            || lower.contains("mime encoded message")
            || lower.contains("boundary=")
            || lower.contains("nextpart")
        {
            return true;
        }
        // Quoted-printable escapes left undecoded (uppercase hex per RFC 2045;
        // avoid false positives on lowercase URL query params like `?id=ab12`).
        let qp_hits = trimmed
            .as_bytes()
            .windows(3)
            .filter(|w| {
                w[0] == b'='
                    && (w[1].is_ascii_digit() || matches!(w[1], b'A'..=b'F'))
                    && (w[2].is_ascii_digit() || matches!(w[2], b'A'..=b'F'))
            })
            .count();
        if qp_hits >= 2
            || trimmed.as_bytes().windows(3).any(|w| {
                w == b"=20"
                    || w == b"=3D"
                    || w == b"=0A"
                    || w == b"=0D"
                    || (w[0] == b'='
                        && matches!(w[1], b'8'..=b'9' | b'A'..=b'F')
                        && (w[2].is_ascii_digit() || matches!(w[2], b'A'..=b'F')))
            })
        {
            return true;
        }
        // Base64 payload detection: NEVER strip spaces blindly (normal English prose
        // without commas easily reaches 97-100% ASCII alphanumeric after stripping spaces).
        Self::looks_like_base64_preview(trimmed)
    }

    fn looks_like_base64_preview(trimmed: &str) -> bool {
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.is_empty() {
            return false;
        }
        let is_b64_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
        if tokens.len() == 1 {
            let tok = tokens[0];
            if tok.len() < 12 || !tok.chars().all(is_b64_char) {
                return false;
            }
            // Pure lowercase/uppercase single words or plain numbers are not Base64.
            let has_upper = tok.bytes().any(|b| b.is_ascii_uppercase());
            let has_lower = tok.bytes().any(|b| b.is_ascii_lowercase());
            let has_b64_punct = tok.bytes().any(|b| matches!(b, b'+' | b'/' | b'='));
            if !((has_upper && has_lower) || has_b64_punct) {
                return false;
            }
            // Count case/digit transitions: real Base64 (e.g. `RGVhciBDbGllbnQNCg0`)
            // alternates rapidly, unlike `Congratulations` or `HelloWorld`.
            let transitions = tok
                .as_bytes()
                .windows(2)
                .filter(|w| w[0].is_ascii_uppercase() != w[1].is_ascii_uppercase())
                .count();
            if tok.len() >= 28 && (has_b64_punct || transitions >= 4) {
                return true;
            }
            if transitions >= 3 || has_b64_punct {
                // Verify by decoding a prefix: raw Base64 email snippets decode into
                // readable text with whitespace/newlines/CJK or MIME markers.
                let mut candidate = tok.trim_end_matches('=').to_string();
                if candidate.len() % 4 == 1 {
                    candidate.pop();
                }
                while candidate.len() % 4 != 0 {
                    candidate.push('=');
                }
                use base64::Engine as _;
                if let Ok(decoded) =
                    base64::engine::general_purpose::STANDARD.decode(candidate.as_bytes())
                {
                    if let Ok(text) = std::str::from_utf8(&decoded) {
                        let printable = text
                            .chars()
                            .filter(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
                            .count();
                        let has_break_or_space = text
                            .chars()
                            .any(|c| matches!(c, ' ' | '\r' | '\n' | '\t') || !c.is_ascii());
                        if printable == text.chars().count() && has_break_or_space {
                            return true;
                        }
                    }
                }
            }
            return false;
        }
        // Multi-token wrapped Base64 lines (e.g. 76-char lines joined by spaces):
        // whitespace ratio is tiny (<5%) and every full line is long pure Base64.
        let total = trimmed.chars().count();
        let spaced = trimmed.chars().filter(|c| c.is_whitespace()).count();
        let non_ws = total.saturating_sub(spaced);
        if non_ws > 24 && spaced * 100 / total.max(1) < 5 {
            let b64_chars = trimmed
                .chars()
                .filter(|c| !c.is_whitespace() && is_b64_char(*c))
                .count();
            let all_long_chunks = tokens
                .iter()
                .take(tokens.len().saturating_sub(1))
                .all(|t| t.len() >= 16);
            if all_long_chunks && b64_chars * 100 / non_ws >= 98 {
                return true;
            }
        }
        false
    }

    /// True when `candidate` is a clean, strictly better preview than `current`
    /// (empty, dirty Base64/MIME, or shorter truncated snippet like `"Dear Jared,"`).
    pub(crate) fn should_upgrade_preview(current: &str, candidate: &str) -> bool {
        let clean = Self::tidy_preview(candidate);
        if clean.is_empty() {
            return false;
        }
        let existing = current.trim();
        if existing.is_empty() || Self::preview_is_dirty(existing) {
            return true;
        }
        clean.chars().count() > existing.chars().count()
    }

    /// Mail rows the user can see locally, across every folder and account.
    /// 一个文件夹在本机存了多少封（只算还在的）。
    pub fn count_folder_mail(&self, account_id: &str, folder: &str) -> Result<u32> {
        self.db()?
            .query_row(
                "SELECT count(*) FROM sources WHERE account_id = ?1 AND folder = ?2 AND active = 1",
                rusqlite::params![account_id, folder],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count.max(0) as u32)
            .map_err(err)
    }

    /// 每个文件夹的本地存量，一次查完（对账用）。
    pub fn folder_mail_counts(&self, account_id: &str) -> Result<Vec<(String, u32)>> {
        let db = self.db()?;
        let mut query = db
            .prepare(
                "SELECT folder, count(*) FROM sources WHERE account_id = ?1 AND active = 1 GROUP BY folder",
            )
            .map_err(err)?;
        let rows = query
            .query_map([account_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u32))
            })
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        Ok(rows)
    }

    /// 某个文件夹本地已有的 UID 集合（一次性读，供收取时求差集用）。
    /// 以前逐封 `source_available` 查库，17.8 万封全部走一遍，时间全花在
    /// 已存在的邮件上，一轮 465 秒只进了 100 封。
    pub fn folder_uids(
        &self,
        account_id: &str,
        folder: &str,
        validity: u32,
    ) -> Result<std::collections::HashSet<u32>> {
        // A quarantined folder's sources are not trusted locations: source_available
        // reports them unusable, so an incremental skip here would silently keep the
        // old (unproven) identity and never refetch it. Recovery has to re-download
        // the message, verify its identity against the new selection, and only then
        // restore trust — see sync_imap_scope_controlled's reconcile path.
        if self.folder_isolated_reason(account_id, folder)?.is_some() {
            return Ok(std::collections::HashSet::new());
        }
        let db = self.db()?;
        let mut query = db
            .prepare(
                "SELECT remote_id FROM sources WHERE account_id = ?1 AND folder = ?2 AND active = 1",
            )
            .map_err(err)?;
        let prefix = format!("{validity}:");
        let rows = query
            .query_map(rusqlite::params![account_id, folder], |row| {
                row.get::<_, String>(0)
            })
            .map_err(err)?;
        let mut set = std::collections::HashSet::new();
        for row in rows {
            let remote = row.map_err(err)?;
            if let Some(uid) = remote
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<u32>().ok())
            {
                set.insert(uid);
            }
        }
        Ok(set)
    }

    /// 所有文件夹的服务器总数之和（每个文件夹单独存，见 server-total:*）。
    #[allow(dead_code)]
    pub fn server_mail_total_all(&self) -> Result<u32> {
        let db = self.db()?;
        let mut st = db
            .prepare("SELECT data FROM preferences WHERE key LIKE 'server-total:%'")
            .map_err(err)?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        let mut total: u64 = 0;
        for row in rows {
            total = total.saturating_add(row.map_err(err)?.parse::<u64>().unwrap_or(0));
        }
        Ok(total.min(u32::MAX as u64) as u32)
    }

    #[allow(dead_code)]
    pub fn count_local_mail(&self) -> Result<u32> {
        // 33 万行的 count(*) 每次几百毫秒，而前端每 5 秒轮询一次进度。
        // 60 秒缓存一次就够：进度条不需要秒级精确，界面响应更要紧。
        let now = std::time::Instant::now();
        {
            let guard = LOCAL_COUNT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, n)) = *guard {
                if now.duration_since(at).as_secs() < 60 {
                    return Ok(n);
                }
            }
        }
        let db = self.db()?;
        // 进度条两侧必须同一口径：服务器侧以 server-total:* 键为准（整箱扫描时
        // 逐「账号×文件夹」写入），本地只数落在同一批「账号×文件夹」里的来源。
        // 本地「已发送」（发送后落在本地 folder=Sent，服务器侧已发送往往叫
        // Sent Messages 之类）不再算进「已收」，但邮件列表照常显示。
        let accounts = read_account_ids(&db).map_err(err)?;
        let pairs = read_server_total_pairs(&db, &accounts).map_err(err)?;
        // 没有任何 server-total 记录（首次启动还没跑过整箱扫描）时
        // 退回全量本地计数，避免进度条两边一起归零。
        let raw: i64 = count_sources_for_pairs(&db, &pairs).map_err(err)?;
        let count = raw.max(0) as u32;
        *LOCAL_COUNT_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((now, count));
        Ok(count)
    }

    /// Messages in one folder that still have no list preview, newest first.
    /// The sweep fills previews in UID order, which on a 70k-message folder
    /// leaves the top of the list blank for days; the UI asks for exactly the
    /// rows it is about to show instead.
    pub fn pending_previews(
        &self,
        account: &str,
        folder: &str,
        limit: usize,
    ) -> Result<Vec<(String, String)>> {
        let db = self.db()?;
        let now = chrono::Utc::now().timestamp();
        let mut q = db
            .prepare(
                "SELECT s.remote_id, s.mail_id
                 FROM sources s JOIN messages m ON m.id = s.mail_id
                 WHERE s.account_id=?1 AND s.folder=?2 AND s.active=1
                   AND coalesce(json_extract(m.data,'$.preview'),'')=''
                   AND NOT EXISTS(
                        SELECT 1 FROM preview_retry r
                        WHERE r.account_id=s.account_id AND r.folder=s.folder
                          AND r.remote_id=s.remote_id AND r.next_attempt_at > ?4)
                 ORDER BY CAST(substr(s.remote_id, instr(s.remote_id,':')+1) AS INTEGER) DESC
                 LIMIT ?3",
            )
            .map_err(err)?;
        let rows = q
            .query_map(params![account, folder, limit as i64, now], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)
    }
    /// Newest rows still missing a preview, across every folder of an account.
    /// Mail that arrives while the window is open lands header-only, so the list
    /// stays blank until something asks for its body.
    pub fn pending_recent_previews(
        &self,
        account: &str,
        limit: usize,
    ) -> Result<Vec<(String, String)>> {
        let db = self.db()?;
        let now = chrono::Utc::now().timestamp();
        let mut q = db
            .prepare(
                "SELECT s.folder, s.remote_id
                 FROM sources s JOIN messages m ON m.id = s.mail_id
                 WHERE s.account_id=?1 AND s.active=1
                   AND coalesce(json_extract(m.data,'$.preview'),'')=''
                   AND NOT EXISTS(
                        SELECT 1 FROM preview_retry r
                        WHERE r.account_id=s.account_id AND r.folder=s.folder
                          AND r.remote_id=s.remote_id AND r.next_attempt_at > ?3)
                 ORDER BY m.rowid DESC
                 LIMIT ?2",
            )
            .map_err(err)?;
        let rows = q
            .query_map(params![account, limit as i64, now], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)
    }
    pub fn set_preview(
        &self,
        account: &str,
        folder: &str,
        remote: &str,
        preview: &str,
    ) -> Result<()> {
        let db = self.db()?;
        Self::set_preview_in(&db, account, folder, remote, preview)?;
        Ok(())
    }
    /// 同一个事务里批量写预览时用这个：成功即清掉该邮件的退避记录。
    pub(crate) fn set_preview_in(
        db: &rusqlite::Connection,
        account: &str,
        folder: &str,
        remote: &str,
        preview: &str,
    ) -> Result<bool> {
        let preview = Self::tidy_preview(preview);
        if preview.is_empty() {
            return Ok(false);
        }
        db.execute(
            "UPDATE messages SET data=json_set(data,'$.preview',?4) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
            params![account, folder, remote, preview],
        )
        .map_err(err)?;
        crate::preview_backoff::clear_in(db, account, folder, remote)?;
        Ok(true)
    }
    /// 当阅读详情（完整 MIME 或 reading_cache）成功解析出更完整的可读预览时，
    /// 回填数据库并清掉退避记录；绝不用更短的截断片段覆盖已有完整预览。
    pub(crate) fn fill_message_preview_by_id(&self, mail_id: &str, preview: &str) -> Result<bool> {
        let clean = Self::tidy_preview(preview);
        if clean.is_empty() {
            return Ok(false);
        }
        let db = self.db()?;
        let existing: Option<String> = db
            .query_row(
                "SELECT coalesce(json_extract(data,'$.preview'),'') FROM messages WHERE id=?1",
                params![mail_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let Some(existing) = existing else {
            return Ok(false);
        };
        if !Self::should_upgrade_preview(&existing, &clean) {
            let _ = db.execute(
                "DELETE FROM preview_retry WHERE (account_id, folder, remote_id) IN (SELECT account_id, folder, remote_id FROM sources WHERE mail_id=?1)",
                params![mail_id],
            );
            return Ok(false);
        }
        let updated = db
            .execute(
                "UPDATE messages SET data=json_set(data,'$.preview',?2) WHERE id=?1",
                params![mail_id, clean],
            )
            .map_err(err)?;
        let _ = db.execute(
            "DELETE FROM preview_retry WHERE (account_id, folder, remote_id) IN (SELECT account_id, folder, remote_id FROM sources WHERE mail_id=?1)",
            params![mail_id],
        );
        Ok(updated > 0)
    }
    /// Resolves `(conversation_root, is_latest_non_draft)` for a mail ID so
    /// `mail-previews-updated` events can hot-update the conversation's list row
    /// even when the latest reply lives in another folder.
    pub(crate) fn preview_event_context(&self, mail_id: &str) -> Option<(String, bool)> {
        let db = self.db().ok()?;
        let root: String = db
            .query_row(
                "SELECT root FROM conversation_members WHERE mail_id=?1",
                [mail_id],
                |r| r.get(0),
            )
            .optional()
            .ok()??;
        let latest_id: Option<String> = db
            .query_row(
                "SELECT cm.mail_id
                 FROM conversation_members cm
                 WHERE cm.root=?1
                   AND cm.trashed=(SELECT trashed FROM conversation_members WHERE mail_id=?2)
                   AND lower(cm.source_folder) != 'drafts'
                   AND NOT EXISTS (
                     SELECT 1 FROM remote_folders rf,
                       json_each(COALESCE(json_extract(rf.data,'$.roles'),'[]')) r
                     WHERE rf.account_id=cm.account_id
                       AND rf.name=cm.source_folder
                       AND r.value='drafts'
                   )
                 ORDER BY cm.instant DESC, cm.mail_id DESC
                 LIMIT 1",
                params![root, mail_id],
                |r| r.get(0),
            )
            .optional()
            .ok()?;
        let is_latest = latest_id.as_deref() == Some(mail_id);
        Some((root, is_latest))
    }
    #[cfg(test)]
    pub fn has_source(&self, account: &str, folder: &str, remote: &str) -> Result<bool> {
        self.db()?.query_row("SELECT EXISTS(SELECT 1 FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",params![account,folder,remote],|r|r.get(0)).map_err(err)
    }
    /// Header-only metadata captured in the same round trip as the header. It is
    /// applied inside the caller's transaction so a folder sweep issues one write
    /// transaction per batch instead of one per message per field.
    pub fn ingest(
        &self,
        a: &Account,
        folder: &str,
        remote: &str,
        raw: &[u8],
        read: bool,
    ) -> Result<bool> {
        self.ingest_with_flags(a, folder, remote, raw, read, false)
    }
    pub(crate) fn ingest_with_flags(
        &self,
        a: &Account,
        folder: &str,
        remote: &str,
        raw: &[u8],
        read: bool,
        starred: bool,
    ) -> Result<bool> {
        let _archive = self.archive_gate.read().map_err(err)?;
        // A cleanup can disable retention while a FETCH is in flight. Do not
        // republish an old request as a local archive after it finishes.
        let mut a = a.clone();
        // Only a confirmed local SMTP record can bypass receiving retention.
        // A real server folder also named Sent must obey the latest scope.
        let local_sent = folder == "Sent" && self.db()?.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id=?1 AND status='sent' AND json_extract(data,'$.accountId')=?2)", params![remote,a.id], |r|r.get::<_,bool>(0)).map_err(err)?;
        if !local_sent {
            if let Ok(current) = self.account(&a.id) {
                a.save_locally &= self.should_save_folder(&current, folder)?;
            }
        }
        let a = &a;
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let done = self.ingest_into(&tx, a, folder, remote, raw, read, starred, None)?;
        tx.commit().map_err(err)?;
        let mail_id = done.id.clone();
        if !done.warnings.is_empty() {
            let _ = self.log(&format!(
                "文件夹「{folder}」邮件 {remote} 部分内容编码异常；{}：{}",
                if a.save_locally {
                    "完整原件将保留"
                } else {
                    "服务器原件未修改"
                },
                done.warnings.join("；")
            ));
        }
        let (is_new, upgraded) = (done.is_new, done.upgraded);
        if a.save_locally {
            if let Err(error) = crate::read_cache::remove_for_mail(self, &mail_id) {
                let _ = self.log(&format!("完整保存后的阅读缓存清理未完成：{error}"));
            }
        }
        // A deduplicated MIME can acquire its rule source on a later folder scan.
        if is_new || upgraded {
            self.apply_rules(&mail_id)?;
        } else {
            self.apply_rules_inner(&mail_id, true)?;
        }
        Ok(is_new)
    }
    /// Pre-parse MIME and persist raw bytes to disk OUTSIDE any SQLite write
    /// transaction so batched full-body sync holds the WAL writer lock only for
    /// the fast SQLite upsert itself.
    pub(crate) fn prepare_ingest(
        &self,
        a: &Account,
        folder: &str,
        raw: &[u8],
    ) -> Result<PreparedIngest> {
        let (mail, _, _) = archive::parse(raw, a, folder)?;
        let hash = if a.save_locally {
            archive::store_raw(&self.root, raw)?
        } else {
            archive::digest(raw)
        };
        Ok(PreparedIngest { mail, hash })
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ingest_prepared_into(
        &self,
        tx: &rusqlite::Connection,
        a: &Account,
        folder: &str,
        remote: &str,
        prepared: PreparedIngest,
        read: bool,
        starred: bool,
        extra: Option<&HeaderExtra>,
    ) -> Result<Ingested> {
        let prev_revs = if self.large_library.load(std::sync::atomic::Ordering::Acquire) {
            let conv: i64 = tx
                .prepare_cached("SELECT version FROM conversation_revision WHERE id=1")
                .ok()
                .and_then(|mut st| st.query_row([], |r| r.get(0)).ok())
                .unwrap_or(-1);
            let proj: i64 = tx
                .prepare_cached("SELECT revision FROM graph_projection WHERE id=1")
                .ok()
                .and_then(|mut st| st.query_row([], |r| r.get(0)).ok())
                .unwrap_or(-2);
            Some((conv, proj))
        } else {
            None
        };
        let mut mail = prepared.mail;
        let warnings = mail.parse_warnings.clone();
        let save = a.save_locally;
        let hash = prepared.hash;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM messages WHERE account_id=?1 AND hash=?2",
                params![a.id, hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let is_new = existing.is_none();
        let mut upgraded = false;
        if let Some(id) = existing {
            mail.id = id;
            let data: String = tx
                .query_row("SELECT data FROM messages WHERE id=?1", [&mail.id], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            let old: Mail = serde_json::from_str(&data).map_err(err)?;
            if save && !old.saved_locally {
                mail.is_read = old.is_read;
                mail.starred = old.starred;
                mail.pinned = old.pinned;
                mail.local_read_override = old.local_read_override;
                mail.local_star_override = old.local_star_override;
                mail.trashed = old.trashed;
                mail.local_folder = old.local_folder;
                mail.tags = old.tags;
                mail.server_date = old.server_date;
                if mail.date.is_empty() {
                    mail.date = mail.server_date.clone();
                }
                mail.preview = Self::tidy_preview(&mail.preview);
                tx.execute(
                    "UPDATE messages SET data=?2,parser_version=?3 WHERE id=?1",
                    params![
                        mail.id,
                        serde_json::to_string(&mail).map_err(err)?,
                        archive::PARSER_VERSION
                    ],
                )
                .map_err(err)?;
                upgraded = true;
            }
        } else {
            // Preserve identity and local actions when an online-only message
            // later gains a complete archive after the account setting changes.
            let previous: Option<String> = tx.query_row("SELECT m.data FROM sources s JOIN messages m ON m.id=s.mail_id WHERE s.account_id=?1 AND s.folder=?2 AND s.remote_id=?3", params![a.id,folder,remote], |r| r.get(0)).optional().map_err(err)?;
            if let Some(data) = previous {
                let old: Mail = serde_json::from_str(&data).map_err(err)?;
                if !old.saved_locally {
                    mail.id = old.id;
                    mail.is_read = old.is_read;
                    mail.starred = old.starred;
                    mail.pinned = old.pinned;
                    mail.local_read_override = old.local_read_override;
                    mail.local_star_override = old.local_star_override;
                    mail.trashed = old.trashed;
                    mail.local_folder = old.local_folder;
                    mail.tags = old.tags;
                    mail.server_date = old.server_date;
                }
            } else {
                mail.is_read = read;
                mail.starred = starred;
            }
            mail.saved_locally = save;
            if !save {
                mail.body.clear();
            }
            // Online-only (header-swept) folders skip the branch above, so the
            // tidy has to run here too: a header snippet can still be a raw
            // MIME part, and that is what refilled the list previews.
            mail.preview = Self::tidy_preview(&mail.preview);
            if mail.date.is_empty() {
                mail.date = mail.server_date.clone();
            }
            tx.execute(
                "INSERT INTO messages(id,account_id,hash,data,parser_version) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET hash=excluded.hash,data=excluded.data,parser_version=excluded.parser_version",
                params![
                    mail.id,
                    a.id,
                    hash,
                    serde_json::to_string(&mail).map_err(err)?,
                    archive::PARSER_VERSION
                ],
            )
            .map_err(err)?;
        }
        tx.execute("INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES(?1,?2,?3,?4) ON CONFLICT(account_id,folder,remote_id) DO UPDATE SET mail_id=excluded.mail_id,active=1",params![a.id,folder,remote,mail.id]).map_err(err)?;
        if let Some(extra) = extra {
            apply_header_extra(tx, a, folder, remote, extra)?;
        }
        // 新入库/升级邮件按 In-Reply-To / References 索引即时归入已有会话；
        // 在大库上若入库前对话图已同步，则顺手推进 graph_projection.revision，
        // 避免同步结束后再次触发 35 万行全表删除重建。
        if is_new || upgraded {
            let instant = chrono::DateTime::parse_from_rfc3339(&mail.date)
                .map(|dt| dt.timestamp() as f64)
                .unwrap_or(0.0);
            let _ = Self::record_auto_contacts_in_tx(
                tx,
                &a.email,
                &[&mail.sender, &mail.recipients, &mail.cc],
                instant,
            );
            let _ = crate::conversation::link_message_live_in(tx, &mail);
            if let Some((prev_conv, prev_proj)) = prev_revs {
                let _ = crate::conversation::sync_graph_projection_if_was_current(
                    tx, prev_conv, prev_proj,
                );
            }
        }
        Ok(Ingested {
            is_new,
            id: mail.id,
            upgraded,
            warnings,
        })
    }
    /// Write one message into an already-open IMMEDIATE transaction. Shared by
    /// the single-message path and the folder sweep's batch path so the writer
    /// lock is taken once per batch instead of two-to-three times per message.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ingest_into(
        &self,
        tx: &rusqlite::Connection,
        a: &Account,
        folder: &str,
        remote: &str,
        raw: &[u8],
        read: bool,
        starred: bool,
        extra: Option<&HeaderExtra>,
    ) -> Result<Ingested> {
        let prepared = self.prepare_ingest(a, folder, raw)?;
        self.ingest_prepared_into(tx, a, folder, remote, prepared, read, starred, extra)
    }
    pub fn apply_rules(&self, id: &str) -> Result<u32> {
        self.apply_rules_inner(id, false)
    }
    /// 批量规则执行：整批只读一次规则配置；无启用规则时直接返回 0，
    /// 避免每批 500 封逐封开连接查 rules 表。
    pub(crate) fn apply_rules_batch(&self, ids: &[(String, bool)]) -> Result<Vec<(String, String)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let configured = self.rules()?;
        let expanded = rules::expand(&configured);
        let any_enabled = expanded.iter().any(|r| r.enabled);
        if !any_enabled {
            return Ok(Vec::new());
        }
        let any_remote = expanded.iter().any(|r| r.enabled && rules::remote(r));
        let mut errors = Vec::new();
        for (id, remote_only) in ids {
            if *remote_only && !any_remote {
                continue;
            }
            let result = self
                .mail(id)
                .and_then(|mail| self.apply_configured_rules(mail, &configured, *remote_only));
            if let Err(error) = result {
                errors.push((id.clone(), error));
            }
        }
        Ok(errors)
    }
    fn apply_rules_inner(&self, id: &str, remote_only: bool) -> Result<u32> {
        let configured = self.rules()?;
        if remote_only
            && !rules::expand(&configured)
                .iter()
                .any(|r| r.enabled && rules::remote(r))
        {
            return Ok(0);
        }
        self.apply_configured_rules(self.mail(id)?, &configured, remote_only)
    }
    fn apply_configured_rules(
        &self,
        m: Mail,
        configured: &[Rule],
        remote_only: bool,
    ) -> Result<u32> {
        self.apply_configured_rules_with_groups(m, configured, remote_only, None)
    }
    fn apply_configured_rules_with_groups(
        &self,
        mut m: Mail,
        configured: &[Rule],
        remote_only: bool,
        preloaded_groups: Option<&rules::ContactGroupMap>,
    ) -> Result<u32> {
        let expanded = rules::expand(configured);
        let configured = expanded.as_slice();
        // Freeze the state that first matched this rule chain. Ordered actions
        // legitimately change read/star/folder flags, so later steps must not
        // re-read those flags or "未读 → 标已读 → 归类" would stop after step one.
        let observed = rules::ObservedStatus::of(&m);
        if Self::rule_blocks_move(&*self.db()?, &m.id)? {
            return Ok(0);
        }
        if m.saved_locally && !remote_only {
            archive::read_raw(&self.root, &m.hash)?;
        }
        let non_unread = crate::search::is_non_unread_mail(&*self.db()?, &m.id)?;
        let owned_groups;
        let groups = match preloaded_groups {
            Some(g) => g,
            None => {
                owned_groups = self.contact_group_map_for_rules(configured)?;
                &owned_groups
            }
        };
        // Determine all required reads/saves before scheduling any earlier MOVE.
        // The continuation owns the full chain and keeps directory tasks held
        // until every ordered step has finished successfully.
        let mut first_active_idx: Option<usize> = None;
        for (idx, rule) in configured.iter().enumerate() {
            if non_unread && rule.action == "unread" {
                continue;
            }
            let state = rules::match_state_observed_with_groups(
                rule,
                &m,
                Some(observed),
                rules::body_available(&m),
                &groups,
            );
            if rules::remote(rule) && !self.rule_has_source(rule, &m)? {
                continue;
            }
            let applicable = !remote_only || rules::remote(rule) || rules::saves(rule) || rule.stop;
            if applicable
                && matches!(state, rules::MatchState::Match | rules::MatchState::NeedsBody)
            {
                first_active_idx.get_or_insert(idx);
            }
            let concrete_save_folder = if rule.action == "serverMove" {
                Self::resolve_rule_source_folder_in(&*self.db()?, rule, &m)?
            } else {
                None
            };
            if applicable
                && (state == rules::MatchState::NeedsBody
                    || (state == rules::MatchState::Match
                        && !m.saved_locally
                        && (rules::saves(rule)
                            || concrete_save_folder.as_deref().map_or(Ok(false), |folder| {
                                self.should_save_folder(&self.account(&m.account_id)?, folder)
                            })?)))
            {
                self.defer_rules(&m, observed, configured, first_active_idx.unwrap_or(idx), remote_only)?;
                return Ok(1);
            }
            if state == rules::MatchState::Match && rule.stop {
                break;
            }
        }
        let mut count = 0;
        for (position, r) in configured.iter().enumerate() {
            if non_unread && r.action == "unread" {
                continue;
            }
            if rules::remote(r) && !self.rule_has_source(r, &m)? {
                continue;
            }
            let state = rules::match_state_observed_with_groups(
                r,
                &m,
                Some(observed),
                rules::body_available(&m),
                &groups,
            );
            if state == rules::MatchState::NeedsBody
                && (!remote_only || rules::remote(r) || rules::saves(r) || r.stop)
            {
                self.defer_rules(&m, observed, configured, position, remote_only)?;
                count += 1;
                break;
            }
            if remote_only && !rules::remote(&r) {
                if state == rules::MatchState::Match && rules::saves(r) && !m.saved_locally {
                    self.defer_rules(&m, observed, configured, position, remote_only)?;
                    count += 1;
                    break;
                }
                if state == rules::MatchState::Match && r.stop {
                    break;
                }
                continue;
            }
            if state == rules::MatchState::Match {
                let concrete_save_folder = if r.action == "serverMove" {
                    Self::resolve_rule_source_folder_in(&*self.db()?, r, &m)?
                } else {
                    None
                };
                if (rules::saves(r)
                    || concrete_save_folder.as_deref().map_or(Ok(false), |folder| {
                        self.should_save_folder(&self.account(&m.account_id)?, folder)
                    })?)
                    && !m.saved_locally
                {
                    self.defer_rules(&m, observed, configured, position, remote_only)?;
                    count += 1;
                    break;
                }
                if rules::remote(&r) {
                    if self.apply_remote_rule(&r, &m, false)? {
                        count += 1;
                    } else {
                        continue;
                    }
                    if r.stop || Self::unqueued_rule_failure_in(&*self.db()?, r, &m.id)? {
                        break;
                    }
                    continue;
                }
                let mut db = self.db()?;
                let tx = db
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(err)?;
                // Merge each local action into the current row. The match still uses
                // the original observed flags, but writes preserve concurrent edits.
                let mut current = Self::mail_in(&tx, &m.id)?;
                let mut applied = true;
                let source_label = current.local_folder.clone();
                let target_label = match r.action.as_str() {
                    "localCopy" | "folder" | "saveFolder" | "tag" => r.destination.clone(),
                    _ => String::new(),
                };
                match r.action.as_str() {
                    "localCopy" => {
                        applied = crate::local_folders::copy_mail_in(
                            &tx,
                            &current.id,
                            &current.local_folder,
                            &r.destination,
                        )?;
                    }
                    "folder" | "saveFolder" => {
                        applied = crate::local_folders::move_mail_in(
                            &tx,
                            &current.id,
                            &current.local_folder,
                            &r.destination,
                        )?;
                        current.local_folder = r.destination.clone();
                    }
                    "tag" => {
                        applied =
                            crate::mail_tags::apply_rule_tag(&tx, &mut current, &r.destination)?;
                    }
                    "save" => {}
                    "read" => {
                        current.is_read = true;
                        current.local_read_override = Some(true);
                    }
                    "unread" => {
                        current.is_read = false;
                        current.local_read_override = Some(false);
                    }
                    "star" => {
                        current.starred = true;
                        current.local_star_override = Some(true);
                    }
                    "trash" => current.trashed = true,
                    _ => return Err("未知动作".into()),
                };
                if applied {
                    Self::update_mail_in(&tx, &current)?;
                    Self::record_local_rule_execution_in(
                        &tx,
                        r,
                        &current,
                        &source_label,
                        &target_label,
                    )?;
                }
                tx.commit().map_err(err)?;
                m = current;
                if applied {
                    self.log(&format!("规则「{}」已执行 · {}", r.name, m.subject))?;
                    count += 1;
                }
                if r.stop {
                    break;
                }
            }
        }
        Ok(count)
    }
    pub fn reconcile_folder(
        &self,
        account: &str,
        folder: &str,
        remote_ids: &[String],
    ) -> Result<()> {
        let mut db = self.db()?;
        let remote_set: HashSet<&str> = remote_ids.iter().map(String::as_str).collect();
        // 写前无锁集合差集：一次只读扫 sources(account_id, folder)，在内存精确算
        // to_activate / to_deactivate；无变化时不再拆 90 轮写事务、不再序列化 2.5MB JSON。
        let (to_activate, to_deactivate, deactivate_null): (Vec<String>, Vec<String>, bool) = {
            let mut stmt = db
                .prepare("SELECT remote_id, active FROM sources WHERE account_id=?1 AND folder=?2")
                .map_err(err)?;
            let rows = stmt
                .query_map(params![account, folder], |r| {
                    Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(err)?;
            let mut activate = Vec::new();
            let mut deactivate = Vec::new();
            let mut has_null = false;
            for row in rows {
                let (remote_id, active) = row.map_err(err)?;
                match remote_id {
                    Some(rid) => {
                        let present = remote_set.contains(rid.as_str());
                        if present && active != 1 {
                            activate.push(rid);
                        } else if !present && active != 0 {
                            deactivate.push(rid);
                        }
                    }
                    None => {
                        if active != 0 {
                            has_null = true;
                        }
                    }
                }
            }
            (activate, deactivate, has_null)
        };
        const RECONCILE_CHUNK: usize = 2000;
        for chunk in to_activate.chunks(RECONCILE_CHUNK) {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            let mut stmt = tx
                .prepare(
                    "UPDATE sources SET active=1 WHERE account_id=?1 AND folder=?2 AND remote_id=?3 AND active<>1",
                )
                .map_err(err)?;
            for rid in chunk {
                stmt.execute(params![account, folder, rid]).map_err(err)?;
            }
            drop(stmt);
            tx.commit().map_err(err)?;
        }
        for chunk in to_deactivate.chunks(RECONCILE_CHUNK) {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            let mut stmt = tx
                .prepare(
                    "UPDATE sources SET active=0 WHERE account_id=?1 AND folder=?2 AND remote_id=?3 AND active<>0",
                )
                .map_err(err)?;
            for rid in chunk {
                stmt.execute(params![account, folder, rid]).map_err(err)?;
            }
            drop(stmt);
            tx.commit().map_err(err)?;
        }
        if deactivate_null {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            tx.execute(
                "UPDATE sources SET active=0 WHERE account_id=?1 AND folder=?2 AND remote_id IS NULL AND active<>0",
                params![account, folder],
            )
            .map_err(err)?;
            tx.commit().map_err(err)?;
        }
        // 孤立在线元数据回收：走 sources_active(active=0, mail_id) 索引 + search_documents.saved_locally=0，
        // 仅检查真正存在失活来源的极少量记录，彻底避免每个夹扫全库 37 万行 message_listing + json_extract。
        let orphans: Vec<String> = {
            let mut query = db
                .prepare(
                    "SELECT DISTINCT s.mail_id FROM sources s \
                     JOIN search_documents d ON d.mail_id=s.mail_id AND d.account_id=s.account_id \
                     WHERE s.active=0 AND s.account_id=?1 AND d.saved_locally=0 \
                     AND NOT EXISTS(SELECT 1 FROM sources s2 WHERE s2.mail_id=s.mail_id AND s2.active=1) \
                     AND NOT EXISTS(SELECT 1 FROM rule_runs r WHERE r.mail_id=s.mail_id AND r.status NOT IN ('completed','cancelled')) \
                     AND NOT EXISTS(SELECT 1 FROM directory_operations op WHERE op.account_id=s.account_id \
                        AND json_extract(op.data,'$.mailId')=s.mail_id AND op.status NOT IN ('completed','cancelled'))",
                )
                .map_err(err)?;
            let rows = query
                .query_map([account], |row| row.get::<_, String>(0))
                .map_err(err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
        };
        if !orphans.is_empty() {
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            let mut delete = tx
                .prepare("DELETE FROM messages WHERE id=?1")
                .map_err(err)?;
            for id in orphans {
                delete.execute([id]).map_err(err)?;
            }
            drop(delete);
            tx.commit().map_err(err)?;
        }
        Ok(())
    }
    pub fn preview_rule(&self, rule: &Rule) -> Result<Vec<String>> {
        rules::validate(rule)?;
        let mut rule = rule.clone();
        rule.enabled = true;
        let groups = self.contact_group_map_for_rules(std::slice::from_ref(&rule))?;
        let mut db = self.db()?;
        let tx = db.transaction().map_err(err)?;
        let steps = rules::expand(std::slice::from_ref(&rule));
        let mut matches = Vec::new();
        for m in Self::scoped_rule_candidates(&tx, std::slice::from_ref(&rule))? {
            let mut state = rules::match_state_with_groups(&rule, &m, false, &groups);
            if state == rules::MatchState::NeedsBody && m.saved_locally {
                let full = Self::mail_in(&tx, &m.id)?;
                state = rules::match_state_with_groups(
                    &rule,
                    &full,
                    rules::body_available(&full),
                    &groups,
                );
            }
            if state == rules::MatchState::NoMatch {
                continue;
            }
            let available = steps
                .iter()
                .try_fold(false, |found, step| -> Result<bool> {
                    Ok(found || !rules::remote(step) || Self::rule_has_source_in(&tx, step, &m)?)
                })?;
            if available {
                matches.push(if state == rules::MatchState::NeedsBody {
                    format!("{}（等待完整邮件核对）", m.subject)
                } else {
                    m.subject
                });
            }
        }
        Ok(matches)
    }
    fn rule_candidates(db: &Connection) -> Result<Vec<Mail>> {
        let mut query = db
            .prepare("SELECT data FROM message_listing ORDER BY rowid")
            .map_err(err)?;
        let rows = query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(err)?;
        rows.map(|row| serde_json::from_str(&row.map_err(err)?).map_err(err))
            .collect()
    }
    fn scoped_rule_candidates(db: &Connection, configured: &[Rule]) -> Result<Vec<Mail>> {
        let active: Vec<Rule> = rules::expand(configured)
            .into_iter()
            .filter(|r| r.enabled)
            .collect();
        if active.is_empty() {
            return Ok(Vec::new());
        }
        let all_remote_scoped = active.iter().all(|r| {
            rules::remote(r)
                && !r.account_id.trim().is_empty()
                && !r.source_folder.trim().is_empty()
                && !rules::is_all_source_folders(&r.source_folder)
        });
        if all_remote_scoped {
            let mut pairs: Vec<(String, String)> = Vec::new();
            for r in &active {
                let pair = (r.account_id.clone(), r.source_folder.clone());
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
            let mut clauses = Vec::with_capacity(pairs.len());
            let mut values: Vec<rusqlite::types::Value> = Vec::with_capacity(pairs.len() * 2);
            for (i, (acc, folder)) in pairs.iter().enumerate() {
                clauses.push(format!(
                    "(account_id=?{} AND folder=?{} AND active=1)",
                    i * 2 + 1,
                    i * 2 + 2
                ));
                values.push(acc.clone().into());
                values.push(folder.clone().into());
            }
            let sql = format!(
                "SELECT ml.data FROM message_listing ml
                 WHERE ml.id IN (SELECT DISTINCT mail_id FROM sources WHERE {})
                 ORDER BY ml.rowid",
                clauses.join(" OR ")
            );
            let mut query = db.prepare(&sql).map_err(err)?;
            let rows = query
                .query_map(rusqlite::params_from_iter(values), |row| {
                    row.get::<_, String>(0)
                })
                .map_err(err)?;
            return rows
                .map(|row| serde_json::from_str(&row.map_err(err)?).map_err(err))
                .collect();
        }
        let all_account_scoped = active.iter().all(|r| !r.account_id.trim().is_empty());
        if all_account_scoped {
            let mut accounts: Vec<String> = Vec::new();
            for r in &active {
                if !accounts.contains(&r.account_id) {
                    accounts.push(r.account_id.clone());
                }
            }
            let placeholders = (1..=accounts.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT ml.data FROM message_listing ml
                 JOIN search_documents sd ON sd.mail_id = ml.id
                 WHERE sd.account_id IN ({placeholders})
                 ORDER BY ml.rowid"
            );
            let mut query = db.prepare(&sql).map_err(err)?;
            let rows = query
                .query_map(rusqlite::params_from_iter(accounts), |row| {
                    row.get::<_, String>(0)
                })
                .map_err(err)?;
            return rows
                .map(|row| serde_json::from_str(&row.map_err(err)?).map_err(err))
                .collect();
        }
        Self::rule_candidates(db)
    }
    pub fn run_rules(&self) -> Result<u32> {
        let configured = self.rules()?;
        if !configured.iter().any(|r| r.enabled) {
            return Ok(0);
        }
        let groups = self.contact_group_map_for_rules(&configured)?;
        let expanded = rules::expand(&configured);
        let candidates = {
            let db = self.db()?;
            Self::scoped_rule_candidates(&db, &configured)?
        };
        let mut n = 0;
        for mail in candidates {
            let candidate = {
                let db = self.db()?;
                let mut matched = false;
                for step in &expanded {
                    if rules::match_state_with_groups(step, &mail, false, &groups)
                        == rules::MatchState::NoMatch
                    {
                        continue;
                    }
                    if rules::remote(step) && !Self::rule_has_source_in(&db, step, &mail)? {
                        continue;
                    }
                    matched = true;
                    break;
                }
                matched
            };
            if candidate {
                // Load the current full record only for candidates. Conditions
                // and stop ordering are evaluated again before any mutation.
                n += self.apply_configured_rules_with_groups(
                    self.mail(&mail.id)?,
                    &configured,
                    false,
                    Some(&groups),
                )?;
            }
        }
        Ok(n)
    }
    pub fn run_single_rule(&self, rule_id: &str) -> Result<u32> {
        let configured = self.rules()?;
        let mut target = configured
            .into_iter()
            .find(|r| r.id == rule_id)
            .ok_or_else(|| "未找到指定规则".to_string())?;
        target.enabled = true;
        let single = vec![target];
        let groups = self.contact_group_map_for_rules(&single)?;
        let expanded = rules::expand(&single);
        let candidates = {
            let db = self.db()?;
            Self::scoped_rule_candidates(&db, &single)?
        };
        let mut n = 0;
        for mail in candidates {
            let candidate = {
                let db = self.db()?;
                let mut matched = false;
                for step in &expanded {
                    if rules::match_state_with_groups(step, &mail, false, &groups)
                        == rules::MatchState::NoMatch
                    {
                        continue;
                    }
                    if rules::remote(step) && !Self::rule_has_source_in(&db, step, &mail)? {
                        continue;
                    }
                    matched = true;
                    break;
                }
                matched
            };
            if candidate {
                n += self.apply_configured_rules_with_groups(
                    self.mail(&mail.id)?,
                    &single,
                    false,
                    Some(&groups),
                )?;
            }
        }
        Ok(n)
    }
    pub fn log(&self, msg: &str) -> Result<()> {
        crate::diagnostics::append(&self.root, "INFO", "app", msg);
        let db = self.db()?;
        db.execute(
            "INSERT INTO logs(time,message) VALUES(?1,?2)",
            params![chrono::Local::now().format("%m-%d %H:%M").to_string(), msg],
        )
        .map_err(err)?;
        db.execute(
            "DELETE FROM logs WHERE id NOT IN (SELECT id FROM logs ORDER BY id DESC LIMIT 500)",
            [],
        )
        .map_err(err)?;
        Ok(())
    }
    pub fn log_diagnostic(&self, level: &str, scope: &str, msg: &str) {
        crate::diagnostics::append(&self.root, level, scope, msg);
    }
    pub fn snapshot(&self, q: &Query) -> Result<Snapshot> {
        let db = self.db()?;
        let phrase = crate::search::phrase(&q.search);
        // 这里只替换快照路径，分页那条链路不动，免得破坏它的语义。
        // 远程文件夹过滤只认 trusted_sources 成员关系。不要用
        // search_documents.source_folder 当捷径：那一列在 messages 插入时算，
        // 而 sources 是之后才写进去的，新邮件永远是空串——照它过滤会静默漏掉
        // 整个文件夹。membership 走 sources(mail_id,active,folder) 索引。
        let slow_folder = "EXISTS(SELECT 1 FROM trusted_sources s WHERE s.mail_id=listing.id AND s.account_id=listing.account_id AND s.active=1 AND (s.folder=?9 OR (?13=1 AND ?14!='' AND substr(s.folder,1,length(?9||?14))=?9||?14)))";
        let fast_folder = "EXISTS(SELECT 1 FROM sources s WHERE s.mail_id=listing.id AND s.account_id=listing.account_id AND s.active=1 AND (s.folder=?9 OR (?13=1 AND ?14!='' AND substr(s.folder,1,length(?9||?14))=?9||?14)) AND NOT EXISTS(SELECT 1 FROM folder_health h WHERE h.account_id=s.account_id AND h.folder=s.folder))";
        let raw = crate::search::listing_predicate(phrase.is_some(), q.exclude_drafts);
        let where_sql = if raw.contains(slow_folder) {
            raw.replace(slow_folder, fast_folder)
        } else {
            // 判据变了就退回原样，宁可慢也不要静默改错语义。
            crate::diagnostics::append(
                &self.root,
                "WARN",
                "app",
                "快照文件夹过滤未命中替换锚点，退回逐行 EXISTS",
            );
            raw
        };
        // RFC3339 strings may carry different offsets. Order by the instant,
        // before grouping/pagination; keep unknown dates last and ties stable.
        // 排序改走 search_documents.instant：以前是 julianday(json_extract(data,'$.date'))，
        // 26 万行每行解析一次 JSON 再排，切文件夹要 5.4 秒。instant 有索引，
        // 执行计划里那条 USE TEMP B-TREE FOR ORDER BY 会消失。
        let mut st=db.prepare(&format!("SELECT listing.data FROM readable_listing listing JOIN search_documents d ON d.mail_id=listing.id WHERE {where_sql} ORDER BY d.instant DESC, listing.id ASC")).map_err(err)?;
        let rows = st
            .query_map(
                params![
                    q.account_id,
                    q.search,
                    q.folder,
                    q.view,
                    q.unread_only,
                    q.starred_only,
                    q.attachments_only,
                    q.search_field,
                    q.remote_folder,
                    phrase.as_deref().unwrap_or(""),
                    Option::<f64>::None,
                    Option::<f64>::None,
                    q.remote_folder_tree,
                    q.remote_folder_delimiter,
                    q.exclude_sent,
                    q.tag
                ],
                |r| r.get::<_, String>(0),
            )
            .map_err(err)?;
        let messages = rows
            .map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect::<Result<Vec<Mail>>>()?;
        let mut messages = match q.list_mode {
            ListMode::Conversations => {
                let index = self.conversation_index(&q.account_id)?;
                crate::conversation::summaries(messages, &index)
            }
            ListMode::Messages => messages
                .into_iter()
                .map(|mut mail| {
                    mail.conversation_id.clear();
                    mail.conversation_count = 1;
                    mail
                })
                .collect(),
        };
        let matched = messages.len() as u64;
        messages.truncate(q.limit.clamp(1, 5000) as usize);
        self.snapshot_metadata(&db, messages, matched, false)
    }
    pub(crate) fn snapshot_metadata(
        &self,
        db: &Connection,
        messages: Vec<Mail>,
        matched: u64,
        allow_stale: bool,
    ) -> Result<Snapshot> {
        let revision: i64 = db
            .query_row("SELECT version FROM query_revision WHERE id=1", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let cached = self
            .counters_cache
            .lock()
            .map_err(err)?
            .as_ref()
            // allow_stale：搜索用。侧栏那几个统计（总量/未读/文件夹）和
            // 搜索结果无关，但同步每批都改 revision，缓存永远失效，于是
            // 每次搜索都要把 26 万行重新统计四遍——实测 13 秒。搜索时
            // 直接用上一次的结果，慢一版不会有人注意。
            .filter(|(cached_revision, _)| allow_stale || *cached_revision == revision)
            .map(|(_, counts)| counts.clone());
        let (stats, folders, remote_folder_unread, account_starred_unread) = if let Some(counts) =
            cached
        {
            (
                counts.stats,
                counts.folders,
                counts.remote_folder_unread,
                counts.account_starred_unread,
            )
        } else {
            let conv_rev: i64 = db
                .query_row(
                    "SELECT version FROM conversation_revision WHERE id=1",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let cached_totals = self
                .totals_cache
                .lock()
                .ok()
                .and_then(|g| g.filter(|(r, _, _, _)| *r == conv_rev));
            let (total, saved, bytes) = if let Some((_, total, saved, bytes)) = cached_totals {
                (total, saved, bytes)
            } else {
                // 只从 search_summary(saved_locally,trashed,is_read,size) 这个覆盖索引
                // 里算：三列都在索引里，不用回表。以前不带 INDEXED BY 时 SQLite 走
                // 全表扫描，冷启动要读完整份 search_documents（实测 4.1 秒）。
                let row: (u64, u64, u64) = db
                    .query_row(
                        "SELECT COUNT(*),COALESCE(SUM(saved_locally),0),COALESCE(SUM(CASE WHEN saved_locally=1 THEN size ELSE 0 END),0) FROM search_documents INDEXED BY search_summary",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .map_err(err)?;
                if let Ok(mut guard) = self.totals_cache.lock() {
                    *guard = Some((conv_rev, row.0, row.1, row.2));
                }
                row
            };
            let mut stats = Stats {
                total,
                saved,
                unread: 0,
                bytes,
                index_bytes: 0,
            };
            // 未读数只算用户真能读到的邮件：在线-only 邮件所在文件夹被判不可信
            // 后，它不在 readable_listing 里，也不该继续挂在侧栏未读上。
            // folder_health 为空（绝大多数库）时谓词恒真，直接用 search_documents
            // 合并一次查询同时得出全局未读与各夹未读；只有真出现隔离时才展开 readable_listing。
            let quarantined: bool = db
                .query_row("SELECT EXISTS(SELECT 1 FROM folder_health)", [], |row| {
                    row.get(0)
                })
                .unwrap_or(false);
            let mut unread: std::collections::HashMap<
                (String, String),
                std::collections::HashSet<String>,
            > = std::collections::HashMap::new();
            let folders = crate::local_folders::merged_names(db)?;
            let mut frows = db
                .prepare(
                    "SELECT account_id,name,COALESCE(json_extract(data,'$.delimiter'),''),COALESCE(json_extract(data,'$.roles'),'[]')
                     FROM remote_folders",
                )
                .map_err(err)?;
            let folder_rows = frows
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            let account_starred_unread = if quarantined {
                let non_unread = crate::search::non_unread_mail_predicate("listing");
                stats.unread = db
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM search_documents d INDEXED BY search_summary CROSS JOIN readable_listing listing ON listing.id=d.mail_id
                             WHERE d.is_read=0 AND d.trashed=0 AND NOT ({non_unread})"
                        ),
                        [],
                        |row| row.get(0),
                    )
                    .map_err(err)?;
                let mut rows = db
                    .prepare(&format!(
                        "SELECT s.account_id,s.folder,s.mail_id FROM search_documents d INDEXED BY search_summary
                        CROSS JOIN message_listing listing ON listing.id=d.mail_id
                        CROSS JOIN sources s ON s.mail_id=d.mail_id AND s.active=1
                        WHERE d.is_read=0 AND d.trashed=0 AND NOT ({non_unread})"
                    ))
                    .map_err(err)?;
                let scanned = rows
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })
                    .map_err(err)?;
                let mut qset: std::collections::HashSet<(String, String)> =
                    std::collections::HashSet::new();
                if let Ok(mut hrows) = db.prepare("SELECT account_id,folder FROM folder_health") {
                    if let Ok(rows) =
                        hrows.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    {
                        for row in rows.flatten() {
                            qset.insert(row);
                        }
                    }
                }
                for row in scanned {
                    let (account, folder, mail) = row.map_err(err)?;
                    if qset.contains(&(account.clone(), folder.clone())) {
                        continue;
                    }
                    unread.entry((account, folder)).or_default().insert(mail);
                }
                let mut starred = db
                    .prepare(&format!(
                        "SELECT d.account_id,COUNT(*) FROM search_documents d INDEXED BY search_summary
                    CROSS JOIN readable_listing listing ON listing.id=d.mail_id
                    WHERE d.is_read=0 AND d.starred=1 AND d.trashed=0 AND NOT ({non_unread}) GROUP BY d.account_id",
                    ))
                    .map_err(err)?;
                let starred_vec = starred
                    .query_map([], |r| {
                        Ok(AccountUnread {
                            account_id: r.get(0)?,
                            unread: r.get(1)?,
                        })
                    })
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                starred_vec
            } else {
                // 无隔离文件夹时：用部分覆盖索引 search_unread_active（或退化到 search_summary）
                // 一次扫描所有未读行，在 Rust 里完成与 non_unread_mail_predicate 完全等价的
                // sent/drafts 过滤，同时产出 stats.unread、各夹未读与星标未读（从 200ms+ 降到 <2ms）。
                let mut sent_folders: std::collections::HashSet<(String, String)> =
                    std::collections::HashSet::new();
                let mut draft_folders: std::collections::HashSet<(String, String)> =
                    std::collections::HashSet::new();
                let mut has_sent_folder: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut has_drafts_folder: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for (acc, name, _, roles_json) in &folder_rows {
                    if name == "Sent" {
                        has_sent_folder.insert(acc.clone());
                    } else if name == "Drafts" {
                        has_drafts_folder.insert(acc.clone());
                    }
                    if let Ok(roles) = serde_json::from_str::<Vec<String>>(roles_json) {
                        if roles.iter().any(|r| r == "sent") {
                            sent_folders.insert((acc.clone(), name.clone()));
                        }
                        if roles.iter().any(|r| r == "drafts") {
                            draft_folders.insert((acc.clone(), name.clone()));
                        }
                    }
                }
                let sent_outbox: std::collections::HashSet<String> = db
                    .prepare("SELECT id FROM outbox WHERE status='sent'")
                    .map_err(err)?
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<_, _>>()
                    .map_err(err)?;
                let sql = if self
                    .unread_index_ready
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    "SELECT d.mail_id,d.account_id,d.starred,d.source_folder,s.account_id,s.folder,s.remote_id
                     FROM search_documents d
                     LEFT JOIN sources s ON s.mail_id=d.mail_id AND s.active=1
                     WHERE d.is_read=0 AND d.trashed=0"
                } else {
                    "SELECT d.mail_id,d.account_id,d.starred,d.source_folder,s.account_id,s.folder,s.remote_id
                     FROM search_documents d INDEXED BY search_summary
                     LEFT JOIN sources s ON s.mail_id=d.mail_id AND s.active=1
                     WHERE d.is_read=0 AND d.trashed=0"
                };
                struct UnreadRow {
                    account_id: String,
                    starred: bool,
                    doc_source_folder: String,
                    sources: Vec<(String, String, String)>,
                }
                let mut by_mail: std::collections::HashMap<String, UnreadRow> =
                    std::collections::HashMap::new();
                let mut rows = db.prepare(sql).map_err(err)?;
                let scanned = rows
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)? != 0,
                            r.get::<_, String>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                        ))
                    })
                    .map_err(err)?;
                for row in scanned {
                    let (mail_id, acc, starred, doc_sf, s_acc, s_folder, s_remote) =
                        row.map_err(err)?;
                    let entry = by_mail.entry(mail_id).or_insert_with(|| UnreadRow {
                        account_id: acc,
                        starred,
                        doc_source_folder: doc_sf,
                        sources: Vec::new(),
                    });
                    if let (Some(sa), Some(sf), Some(sr)) = (s_acc, s_folder, s_remote) {
                        entry.sources.push((sa, sf, sr));
                    }
                }
                let mut starred_by_account: std::collections::HashMap<String, u64> =
                    std::collections::HashMap::new();
                let mut unread_count: u64 = 0;
                for (mail_id, info) in by_mail {
                    let role_excluded = info.sources.iter().any(|(sa, sf, _)| {
                        sent_folders.contains(&(sa.clone(), sf.clone()))
                            || draft_folders.contains(&(sa.clone(), sf.clone()))
                    });
                    if role_excluded {
                        continue;
                    }
                    let listing_sf = if info.sources.is_empty() || info.sources.len() > 1 {
                        db.query_row(
                            "SELECT COALESCE(json_extract(data,'$.sourceFolder'),'') FROM message_listing WHERE id=?1",
                            [&mail_id],
                            |r| r.get::<_, String>(0),
                        )
                        .unwrap_or_default()
                    } else {
                        info.doc_source_folder
                    };
                    let draft_fallback =
                        listing_sf == "Drafts" && !has_drafts_folder.contains(&info.account_id);
                    let sent_fallback = if listing_sf == "Sent" {
                        if !has_sent_folder.contains(&info.account_id) {
                            true
                        } else if !sent_outbox.is_empty() {
                            info.sources
                                .iter()
                                .any(|(_, sf, sr)| sf == "Sent" && sent_outbox.contains(sr))
                                || db
                                    .query_row(
                                        "SELECT EXISTS(SELECT 1 FROM sources s JOIN outbox o ON o.id=s.remote_id WHERE s.mail_id=?1 AND s.folder='Sent' AND o.status='sent')",
                                        [&mail_id],
                                        |r| r.get::<_, bool>(0),
                                    )
                                    .unwrap_or(false)
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if draft_fallback || sent_fallback {
                        continue;
                    }
                    unread_count += 1;
                    if info.starred {
                        *starred_by_account.entry(info.account_id).or_default() += 1;
                    }
                    for (sa, sf, _) in info.sources {
                        unread.entry((sa, sf)).or_default().insert(mail_id.clone());
                    }
                }
                stats.unread = unread_count;
                let mut starred_vec: Vec<AccountUnread> = starred_by_account
                    .into_iter()
                    .map(|(account_id, unread)| AccountUnread { account_id, unread })
                    .collect();
                starred_vec.sort_by(|a, b| a.account_id.cmp(&b.account_id));
                starred_vec
            };
            let remote_folder_unread = folder_rows
                .iter()
                .map(|(account, name, delimiter, _)| {
                    let prefix = if delimiter.is_empty() {
                        String::new()
                    } else {
                        format!("{name}{delimiter}")
                    };
                    let mut direct: u64 = 0;
                    let mut tree: std::collections::HashSet<String> =
                        std::collections::HashSet::new();
                    for ((acc, folder), mails) in &unread {
                        if acc != account {
                            continue;
                        }
                        let exact = folder == name;
                        let inside = exact || (!prefix.is_empty() && folder.starts_with(&prefix));
                        if exact {
                            direct += mails.len() as u64;
                        }
                        if inside {
                            tree.extend(mails.iter().cloned());
                        }
                    }
                    RemoteFolderUnread {
                        account_id: account.clone(),
                        name: name.clone(),
                        direct,
                        tree: tree.len() as u64,
                    }
                })
                .collect::<Vec<_>>();
            *self.counters_cache.lock().map_err(err)? = Some((
                revision,
                CachedCounts {
                    stats: stats.clone(),
                    folders: folders.clone(),
                    remote_folder_unread: remote_folder_unread.clone(),
                    account_starred_unread: account_starred_unread.clone(),
                },
            ));
            (stats, folders, remote_folder_unread, account_starred_unread)
        };
        let mut stats = stats;
        stats.index_bytes = self.index_size_bytes();
        let mut ls = db
            .prepare("SELECT time || '  ' || message FROM logs ORDER BY id DESC LIMIT 30")
            .map_err(err)?;
        let logs = ls
            .query_map([], |r| {
                r.get::<_, String>(0)
                    .map(|message| crate::remote::display_activity(&message))
            })
            .map_err(err)?
            .collect::<std::result::Result<Vec<String>, _>>()
            .map_err(err)?;
        Ok(Snapshot {
            accounts: json_rows::<Account>(
                db,
                "SELECT data FROM accounts ORDER BY position, rowid",
            )?
            .into_iter()
            .map(|mut account| {
                account.error = account
                    .error
                    .as_deref()
                    .map(crate::remote::display_activity);
                account
            })
            .collect(),
            rules: json_rows(db, "SELECT data FROM rules ORDER BY position")?,
            messages,
            folders,
            tags: crate::mail_tags::names(db)?,
            stats,
            logs,
            data_dir: crate::archive_location::display_path(&self.root),
            matched,
            remote_folders: self.remote_folders_in(db, None)?,
            remote_folder_unread,
            account_starred_unread,
        })
    }
    pub(crate) fn cached_unread_for_revision(&self, revision: i64) -> Option<u64> {
        self.counters_cache
            .lock()
            .ok()
            .and_then(|g| g.as_ref().filter(|(r, _)| *r == revision).map(|(_, c)| c.stats.unread))
    }
    pub(crate) fn unread_total_fast_in(&self, db: &Connection) -> Result<u64> {
        let quarantined: bool = db
            .query_row("SELECT EXISTS(SELECT 1 FROM folder_health)", [], |row| {
                row.get(0)
            })
            .unwrap_or(false);
        if quarantined {
            let non_unread = crate::search::non_unread_mail_predicate("listing");
            return db
                .query_row(
                    &format!(
                        "SELECT COUNT(*) FROM search_documents d INDEXED BY search_summary
                         CROSS JOIN readable_listing listing ON listing.id=d.mail_id
                         WHERE d.is_read=0 AND d.trashed=0 AND NOT ({non_unread})"
                    ),
                    [],
                    |row| row.get(0),
                )
                .map_err(err);
        }
        let mut sent_folders: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut draft_folders: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut accounts_with_sent_row: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut accounts_with_drafts_row: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        {
            let mut frows = db
                .prepare(
                    "SELECT account_id,name,COALESCE(json_extract(data,'$.roles'),'[]')
                     FROM remote_folders",
                )
                .map_err(err)?;
            let iter = frows
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(err)?;
            for row in iter {
                let (acc, name, roles_json) = row.map_err(err)?;
                if name == "Sent" {
                    accounts_with_sent_row.insert(acc.clone());
                }
                if name == "Drafts" {
                    accounts_with_drafts_row.insert(acc.clone());
                }
                if let Ok(roles) = serde_json::from_str::<Vec<String>>(&roles_json) {
                    if roles.iter().any(|r| r == "sent") {
                        sent_folders.insert((acc.clone(), name.clone()));
                    }
                    if roles.iter().any(|r| r == "drafts") {
                        draft_folders.insert((acc.clone(), name.clone()));
                    }
                }
            }
        }
        let sent_outbox: std::collections::HashSet<String> = db
            .prepare("SELECT id FROM outbox WHERE status='sent'")
            .map_err(err)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<std::result::Result<_, _>>()
            .map_err(err)?;
        let sql = if self
            .unread_index_ready
            .load(std::sync::atomic::Ordering::Acquire)
        {
            "SELECT d.mail_id,d.account_id,d.source_folder,s.account_id,s.folder,s.remote_id
             FROM search_documents d
             LEFT JOIN sources s ON s.mail_id=d.mail_id AND s.active=1
             WHERE d.is_read=0 AND d.trashed=0"
        } else {
            "SELECT d.mail_id,d.account_id,d.source_folder,s.account_id,s.folder,s.remote_id
             FROM search_documents d INDEXED BY search_summary
             LEFT JOIN sources s ON s.mail_id=d.mail_id AND s.active=1
             WHERE d.is_read=0 AND d.trashed=0"
        };
        struct Info {
            account_id: String,
            doc_sf: String,
            sources: Vec<(String, String, String)>,
        }
        let mut by_mail: std::collections::HashMap<String, Info> =
            std::collections::HashMap::new();
        let mut stmt = db.prepare(sql).map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(err)?;
        for row in rows {
            let (mail_id, acc, doc_sf, sa, sf, sr) = row.map_err(err)?;
            let entry = by_mail.entry(mail_id).or_insert_with(|| Info {
                account_id: acc,
                doc_sf,
                sources: Vec::new(),
            });
            if let (Some(sa), Some(sf), Some(sr)) = (sa, sf, sr) {
                entry.sources.push((sa, sf, sr));
            }
        }
        let mut count = 0u64;
        for (mail_id, info) in by_mail {
            let role_excluded = info.sources.iter().any(|(sa, sf, _)| {
                sent_folders.contains(&(sa.clone(), sf.clone()))
                    || draft_folders.contains(&(sa.clone(), sf.clone()))
            });
            if role_excluded {
                continue;
            }
            let listing_sf = if info.sources.is_empty() || info.sources.len() > 1 {
                db.query_row(
                    "SELECT COALESCE(json_extract(data,'$.sourceFolder'),'') FROM message_listing WHERE id=?1",
                    [&mail_id],
                    |r| r.get::<_, String>(0),
                )
                .unwrap_or_else(|_| info.doc_sf.clone())
            } else {
                info.doc_sf.clone()
            };
            let fallback_draft =
                listing_sf == "Drafts" && !accounts_with_drafts_row.contains(&info.account_id);
            let fallback_sent = listing_sf == "Sent"
                && (!accounts_with_sent_row.contains(&info.account_id)
                    || info
                        .sources
                        .iter()
                        .any(|(_, sf, sr)| sf == "Sent" && sent_outbox.contains(sr)));
            if fallback_draft || fallback_sent {
                continue;
            }
            count += 1;
        }
        Ok(count)
    }
    fn index_size_bytes(&self) -> u64 {
        [
            "mail.sqlite3",
            "mail.sqlite3-wal",
            "mail.sqlite3-shm",
            "mail.sqlite3-journal",
        ]
        .into_iter()
        .filter_map(|name| fs::metadata(self.root.join(name)).ok())
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
        .sum()
    }
    pub fn detail(&self, id: &str) -> Result<Detail> {
        let mut mail = self.mail(id)?;
        let (conversation_id, conversation_count) = self.conversation_position(&mail)?;
        mail.conversation_id = conversation_id;
        mail.conversation_count = conversation_count;
        if mail.source_folder.is_empty() {
            if let Ok((folder, _)) = self.source(&mail.id) {
                mail.source_folder = folder;
            }
        }
        // 完整归档邮件与已进入 reading_cache 的在线邮件均按 (id, hash, saved_locally) 命中内存 LRU 缓存；
        // 元数据（已读/星标/会话数）每次仍从复用连接热读，跳过重复磁盘读、MIME 解析与 SHA-256。
        let cacheable = !mail.hash.is_empty();
        if cacheable {
            let online_cache_valid = if mail.saved_locally {
                true
            } else {
                self.source(&mail.id).is_ok()
                    && self
                        .db()
                        .ok()
                        .and_then(|db| {
                            db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM reading_cache WHERE mail_id=?1 AND header_hash=?2)",
                                params![mail.id, mail.hash],
                                |r| r.get::<_, bool>(0),
                            )
                            .ok()
                        })
                        .unwrap_or(false)
            };
            if online_cache_valid {
                if let Ok(mut cache) = self.detail_cache.lock() {
                    if let Some(pos) = cache.iter().position(|(cid, chash, saved, _)| {
                        cid == &mail.id && chash == &mail.hash && *saved == mail.saved_locally
                    }) {
                        let entry = cache.remove(pos);
                        let cached = entry.3.clone();
                        cache.push(entry);
                        if Self::should_upgrade_preview(&mail.preview, &cached.preview) {
                            mail.preview = Self::tidy_preview(&cached.preview);
                            let _ = self.fill_message_preview_by_id(&mail.id, &mail.preview);
                        }
                        mail.body = cached.body;
                        mail.has_attachments = cached.has_attachments;
                        mail.sender_on_behalf_of = cached.sender_on_behalf_of;
                        return Ok(Detail {
                            original_hash: cached.original_hash,
                            mail,
                            html: cached.html,
                            attachments: cached.attachments,
                            reply_to: cached.reply_to,
                            to: cached.to,
                            cc: cached.cc,
                            bcc: cached.bcc,
                            pgp: None,
                        });
                    }
                }
            }
        }
        let raw = self.message_raw(&mail)?;
        let (parsed, html, attachments, pgp) = crate::openpgp::parse_for_reading(
            self,
            &raw,
            &self.account_for_mail(&mail),
            &mail.source_folder,
        )?;
        let parsed_preview = Self::tidy_preview(&parsed.preview);
        if Self::should_upgrade_preview(&mail.preview, &parsed_preview) {
            mail.preview = parsed_preview.clone();
            let _ = self.fill_message_preview_by_id(&mail.id, &parsed_preview);
        }
        mail.body = parsed.body;
        mail.has_attachments = parsed.has_attachments;
        mail.sender_on_behalf_of = parsed.sender_on_behalf_of;
        let (reply_to, to, cc, bcc) = archive::reply_addresses(&raw)?;
        // 非 PGP 邮件的 archive::parse 已经算过 SHA-256(raw)，直接复用免去对 20MB 邮件再哈希一遍。
        let original_hash = if pgp.is_none() && !parsed.hash.is_empty() {
            parsed.hash
        } else {
            archive::digest(&raw)
        };
        if cacheable && pgp.is_none() {
            let approx_bytes = html.len() + mail.body.len();
            if approx_bytes <= MAX_DETAIL_CACHE_BYTES / 2 {
                if let Ok(mut cache) = self.detail_cache.lock() {
                    cache.retain(|(cid, _, _, _)| cid != &mail.id);
                    cache.push((
                        mail.id.clone(),
                        mail.hash.clone(),
                        mail.saved_locally,
                        CachedDetailPayload {
                            original_hash: original_hash.clone(),
                            preview: if !parsed_preview.is_empty() {
                                parsed_preview
                            } else {
                                mail.preview.clone()
                            },
                            body: mail.body.clone(),
                            has_attachments: mail.has_attachments,
                            sender_on_behalf_of: mail.sender_on_behalf_of.clone(),
                            html: html.clone(),
                            attachments: attachments.clone(),
                            reply_to: reply_to.clone(),
                            to: to.clone(),
                            cc: cc.clone(),
                            bcc: bcc.clone(),
                            approx_bytes,
                        },
                    ));
                    let mut total_bytes: usize =
                        cache.iter().map(|(_, _, _, p)| p.approx_bytes).sum();
                    while cache.len() > MAX_DETAIL_CACHE_ENTRIES
                        || total_bytes > MAX_DETAIL_CACHE_BYTES
                    {
                        if let Some(removed) = cache.first().map(|(_, _, _, p)| p.approx_bytes) {
                            total_bytes = total_bytes.saturating_sub(removed);
                            cache.remove(0);
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        Ok(Detail {
            original_hash,
            mail,
            html,
            attachments,
            reply_to,
            to,
            cc,
            bcc,
            pgp,
        })
    }

    /// 批量并行读取多封邮件详情（受限于最多 4 个工作线程，共享热 SQLite 连接池与详情缓存），
    /// 将长会话打开时的 N 次逐封 IPC 往返合并为少量批次。
    pub fn detail_batch(&self, ids: &[String]) -> Vec<BatchDetailItem> {
        if ids.is_empty() {
            return Vec::new();
        }
        if ids.len() == 1 {
            let id = &ids[0];
            return vec![match self.detail(id) {
                Ok(detail) => BatchDetailItem {
                    id: id.clone(),
                    detail: Some(detail),
                    error: None,
                },
                Err(error) => BatchDetailItem {
                    id: id.clone(),
                    detail: None,
                    error: Some(error),
                },
            }];
        }
        let workers = ids.len().min(4);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Mutex<Vec<Option<BatchDetailItem>>> =
            Mutex::new((0..ids.len()).map(|_| None).collect());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if index >= ids.len() {
                        break;
                    }
                    let id = &ids[index];
                    let item = match self.detail(id) {
                        Ok(detail) => BatchDetailItem {
                            id: id.clone(),
                            detail: Some(detail),
                            error: None,
                        },
                        Err(error) => BatchDetailItem {
                            id: id.clone(),
                            detail: None,
                            error: Some(error),
                        },
                    };
                    if let Ok(mut slots) = results.lock() {
                        slots[index] = Some(item);
                    }
                });
            }
        });
        results
            .into_inner()
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .collect()
    }
    fn reparse(&self, mail: &Mail) -> Result<(Mail, String, Vec<AttachmentInfo>)> {
        let raw = archive::read_raw(&self.root, &mail.hash)?;
        let fake = self.account_for_mail(mail);
        archive::parse(&raw, &fake, &mail.source_folder)
    }
    pub(crate) fn account_for_mail(&self, mail: &Mail) -> Account {
        Account {
            id: mail.account_id.clone(),
            email: mail.account_email.clone(),
            name: String::new(),
            provider: String::new(),
            protocol: "imap".into(),
            incoming_host: String::new(),
            incoming_port: 993,
            incoming_tls: "tls".into(),
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_tls: "tls".into(),
            username: String::new(),
            smtp_username: String::new(),
            auth: "password".into(),
            oauth_client_id: String::new(),
            enabled: false,
            save_locally: true,
            server_retention_days: None,
            last_sync: None,
            error: None,
        }
    }
    fn refresh_archive_metadata(&self) -> Result<()> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let rows = tx
            .prepare("SELECT data, parser_version FROM messages WHERE parser_version < ?1")
            .map_err(err)?
            .query_map([archive::PARSER_VERSION], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut failed = 0;
        for (data, version) in rows {
            let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
            if version >= 3 {
                // The record already carries the full parsed shape; only the
                // headers added later are missing, so skip decoding bodies and
                // attachments for the whole archive.
                let Ok(raw) = archive::read_raw(&self.root, &mail.hash) else {
                    if !mail.saved_locally {
                        // Online-only records never had an archived original.
                        // Their stored headers may predate Sender/Cc support and
                        // cannot be re-read locally. Mark them unknown so the next
                        // sync fetches and persists the live header block.
                        mail.header_metadata_known = false;
                        mail.preview = Self::tidy_preview(&mail.preview);
                        tx.execute(
                            "UPDATE messages SET data=?2,parser_version=?3 WHERE id=?1",
                            params![
                                mail.id,
                                serde_json::to_string(&mail).map_err(err)?,
                                archive::PARSER_VERSION
                            ],
                        )
                        .map_err(err)?;
                        continue;
                    }
                    failed += 1;
                    continue;
                };
                let Ok((cc, priority, sender_on_behalf_of)) = archive::header_metadata(&raw) else {
                    failed += 1;
                    continue;
                };
                mail.cc = cc;
                mail.priority = priority;
                mail.sender_on_behalf_of = sender_on_behalf_of;
                mail.header_metadata_known = true;
            } else {
                let Ok((parsed, _, _)) = self.reparse(&mail) else {
                    // Missing/corrupt archives remain unchanged and retry next startup.
                    failed += 1;
                    continue;
                };
                mail.date = if parsed.date.is_empty() {
                    mail.server_date.clone()
                } else {
                    parsed.date
                };
                mail.sender = parsed.sender;
                mail.sender_on_behalf_of = parsed.sender_on_behalf_of;
                mail.recipients = parsed.recipients;
                mail.cc = parsed.cc;
                mail.priority = parsed.priority;
                mail.header_metadata_known = parsed.header_metadata_known;
                mail.subject = parsed.subject;
                mail.body = parsed.body;
                mail.preview = parsed.preview;
                mail.message_id = parsed.message_id;
                mail.in_reply_to = parsed.in_reply_to;
                mail.references = parsed.references;
            }
            mail.preview = Self::tidy_preview(&mail.preview);
            tx.execute(
                "UPDATE messages SET data=?2,parser_version=?3 WHERE id=?1",
                params![
                    mail.id,
                    serde_json::to_string(&mail).map_err(err)?,
                    archive::PARSER_VERSION
                ],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        if failed > 0 {
            self.log(&format!(
                "{failed} 封存档因文件缺失、校验或解析失败，未更新显示信息；原记录已保留"
            ))?;
        }
        Ok(())
    }
    pub fn drafts(&self) -> Result<Vec<Compose>> {
        let db = self.db()?;
        let mut q = db
            .prepare("SELECT data FROM drafts ORDER BY rowid DESC")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn save_draft(&self, d: &Compose) -> Result<()> {
        self.save_draft_with_files(d)
    }
    pub(crate) fn save_draft_record(&self, d: &Compose) -> Result<()> {
        let db = self.db()?;
        let locked: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id=?1 AND status IN ('scheduled','overdue','paused','sending','sent'))", [&d.id], |r| r.get(0)).map_err(err)?;
        if locked {
            return Err("邮件已进入发送记录，请在那里修改计划或取消后编辑".into());
        }
        db.execute(
            "INSERT INTO drafts VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            params![d.id, serde_json::to_string(d).map_err(err)?],
        )
        .map_err(err)?;
        Ok(())
    }
    pub fn backup(&self, destination: &Path) -> Result<String> {
        let _archive = self.archive_gate.read().map_err(err)?;
        let folder = destination.join(format!(
            "Mail-backup-{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            &uuid::Uuid::new_v4().to_string()[..8]
        ));
        fs::create_dir_all(folder.join("archive")).map_err(err)?;
        let db = self.db()?;
        db.execute(
            "VACUUM INTO ?1",
            [folder.join("snapshot.sqlite3").to_string_lossy().as_ref()],
        )
        .map_err(err)?;
        let snap = Connection::open(folder.join("snapshot.sqlite3")).map_err(err)?;
        let mut stmt = snap
            .prepare("SELECT DISTINCT hash FROM messages WHERE COALESCE(json_extract(data,'$.savedLocally'),1)=1")
            .map_err(err)?;
        for h in stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
            let hash = h.map_err(err)?;
            archive::atomic_write(
                &folder.join("archive").join(format!("{hash}.eml")),
                &archive::read_raw(&self.root, &hash)?,
            )?;
        }
        drop(stmt);
        snap.execute_batch("DELETE FROM eml_import_items; DELETE FROM eml_import_jobs; DELETE FROM accounts; DELETE FROM folder_retention; DELETE FROM archive_jobs; DELETE FROM rule_runs; DELETE FROM drafts; DELETE FROM compose_files; DELETE FROM compose_sessions; DELETE FROM outbox; DELETE FROM sent_uploads; DELETE FROM logs; DELETE FROM server_operations; DELETE FROM folder_health; DELETE FROM sync_failures; DELETE FROM directory_operations; DELETE FROM rule_executions; VACUUM;").map_err(err)?;
        archive::atomic_write(
            &folder.join("manifest.json"),
            br#"{"format":"mail-desktop-archive","version":1}"#,
        )?;
        Ok(folder.to_string_lossy().into())
    }
    pub fn restore(&self, folder: &Path) -> Result<usize> {
        let _archive = self.archive_gate.read().map_err(err)?;
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(folder.join("manifest.json")).map_err(err)?)
                .map_err(err)?;
        if manifest["format"] != "mail-desktop-archive" || manifest["version"] != 1 {
            return Err("不支持的备份格式".into());
        }
        let source = Connection::open_with_flags(
            folder.join("snapshot.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(err)?;
        let mut q = source.prepare("SELECT data FROM messages").map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        let mut messages = Vec::new();
        for row in rows {
            let m: Mail = serde_json::from_str(&row.map_err(err)?).map_err(err)?;
            if !m.saved_locally {
                continue;
            }
            let raw = archive::read_raw(folder, &m.hash)?;
            archive::store_raw(&self.root, &raw)?;
            if m.saved_locally {
                messages.push(m);
            }
        }
        let has_table = |name: &str| -> Result<bool> {
            source
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                    [name],
                    |r| r.get(0),
                )
                .map_err(err)
        };
        let mut restored_rules = Vec::<Rule>::new();
        if has_table("rules")? {
            let mut q = source
                .prepare("SELECT data FROM rules ORDER BY position")
                .map_err(err)?;
            for row in q.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
                let rule: Rule = serde_json::from_str(&row.map_err(err)?).map_err(err)?;
                rules::validate(&rule)?;
                restored_rules.push(rule);
            }
        }
        let mut restored_contacts = Vec::<Contact>::new();
        if has_table("contacts")? {
            let mut q = source
                .prepare("SELECT id,name,email FROM contacts ORDER BY rowid")
                .map_err(err)?;
            for row in q
                .query_map([], |r| {
                    Ok(Contact {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        email: r.get(2)?,
                    })
                })
                .map_err(err)?
            {
                let contact = row.map_err(err)?;
                if contact.id.is_empty()
                    || contact.email.parse::<lettre::Address>().is_err()
                    || contact.name.contains(['\r', '\n'])
                {
                    return Err("备份中的联系人信息无效".into());
                }
                restored_contacts.push(contact);
            }
        }
        let mut restored_tags = Vec::<String>::new();
        if has_table("mail_tags")? {
            let mut q = source
                .prepare("SELECT name FROM mail_tags ORDER BY position,name COLLATE NOCASE")
                .map_err(err)?;
            for row in q.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
                let name = row.map_err(err)?;
                if name.trim().is_empty()
                    || name.chars().count() > 48
                    || name.contains(['\r', '\n', '\0'])
                {
                    return Err("备份中的标签名称无效".into());
                }
                restored_tags.push(name);
            }
        }
        let mut restored_folders = Vec::<String>::new();
        if has_table("local_folders")? {
            let mut q = source
                .prepare("SELECT name FROM local_folders ORDER BY name COLLATE NOCASE,name")
                .map_err(err)?;
            for row in q.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
                restored_folders.push(crate::local_folders::validated_name(&row.map_err(err)?)?);
            }
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut count = 0;
        for m in messages {
            count += tx
                .execute(
                    "INSERT OR IGNORE INTO messages(id,account_id,hash,data) VALUES(?1,?2,?3,?4)",
                    params![
                        m.id,
                        m.account_id,
                        m.hash,
                        serde_json::to_string(&m).map_err(err)?
                    ],
                )
                .map_err(err)?;
        }
        if has_table("mail_local_folders")? {
            let mut q = source
                .prepare("SELECT mail_id,folder FROM mail_local_folders")
                .map_err(err)?;
            let rows = q
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?;
            for row in rows {
                let (mail_id, folder) = row.map_err(err)?;
                let folder = crate::local_folders::validated_name(&folder)?;
                tx.execute(
                    "INSERT OR IGNORE INTO mail_local_folders(mail_id,folder)
                     SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM messages WHERE id=?1)",
                    params![mail_id, folder],
                )
                .map_err(err)?;
            }
        }
        if has_table("message_imports")? {
            let mut q = source
                .prepare("SELECT mail_id,hash,imported_at FROM message_imports")
                .map_err(err)?;
            let rows = q
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (id, hash, time) = row.map_err(err)?;
                tx.execute("INSERT OR IGNORE INTO message_imports(mail_id,hash,imported_at) SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM messages WHERE id=?1 AND hash=?2 AND COALESCE(json_extract(data,'$.savedLocally'),1)=1)",params![id,hash,time]).map_err(err)?;
            }
        }
        let mut position: i64 = tx
            .query_row("SELECT COALESCE(MAX(position),-1)+1 FROM rules", [], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let mut rule_count = 0;
        for rule in restored_rules {
            let n = tx
                .execute(
                    "INSERT OR IGNORE INTO rules(id,position,data) VALUES(?1,?2,?3)",
                    params![
                        rule.id,
                        position,
                        serde_json::to_string(&rule).map_err(err)?
                    ],
                )
                .map_err(err)?;
            position += n as i64;
            rule_count += n;
        }
        let mut contact_count = 0;
        for contact in restored_contacts {
            contact_count += tx
                .execute(
                    "INSERT OR IGNORE INTO contacts(id,name,email) VALUES(?1,?2,?3)",
                    params![contact.id, contact.name, contact.email],
                )
                .map_err(err)?;
        }
        let mut tag_count = 0;
        let mut tag_position: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(position),-1)+1 FROM mail_tags",
                [],
                |row| row.get(0),
            )
            .map_err(err)?;
        for tag in restored_tags {
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO mail_tags(name,position) VALUES(?1,?2)",
                    params![tag, tag_position],
                )
                .map_err(err)?;
            tag_count += inserted;
            tag_position += inserted as i64;
        }
        let mut folder_count = 0;
        for folder in restored_folders {
            folder_count += tx
                .execute(
                    "INSERT OR IGNORE INTO local_folders(name) VALUES(?1)",
                    [folder],
                )
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        self.refresh_archive_metadata()?;
        self.log(&format!(
            "备份恢复：新增 {count} 封邮件、{rule_count} 条规则、{contact_count} 位联系人、{tag_count} 个标签、{folder_count} 个本地文件夹"
        ))?;
        Ok(count)
    }
}

pub(crate) struct PreparedIngest {
    pub mail: Mail,
    pub hash: String,
}

pub(crate) struct Ingested {
    pub is_new: bool,
    pub id: String,
    pub upgraded: bool,
    pub warnings: Vec<String>,
}

pub(crate) struct HeaderExtra<'a> {
    pub size: Option<u32>,
    pub attachments: Option<bool>,
    pub cc: Option<&'a str>,
    pub priority: Option<&'a str>,
    pub sender_on_behalf_of: Option<&'a str>,
    pub server_date: Option<&'a str>,
    pub preview: Option<&'a str>,
}

fn apply_header_extra(
    tx: &Connection,
    a: &Account,
    folder: &str,
    remote: &str,
    extra: &HeaderExtra,
) -> Result<()> {
    let date = extra.server_date.and_then(|d| {
        archive::parse_date(d).or_else(|| {
            chrono::DateTime::parse_from_rfc3339(d)
                .ok()
                .map(|v| v.to_rfc3339())
        })
    });
    // Every write to `$.preview` funnels through tidy_preview: a header-only
    // snippet can still be a raw MIME part, and that must never reach the list.
    let preview = extra.preview.map(Store::tidy_preview).unwrap_or_default();
    tx.execute(
        "UPDATE messages SET data=json_set(data,
            '$.size',COALESCE(?4,json_extract(data,'$.size')),
            '$.hasAttachments',json(CASE COALESCE(?5,json_extract(data,'$.hasAttachments')) WHEN 1 THEN 'true' ELSE 'false' END),
            '$.attachmentMetadataKnown',json(CASE WHEN ?5 IS NOT NULL OR json_extract(data,'$.attachmentMetadataKnown')=1 THEN 'true' ELSE 'false' END),
            '$.cc',COALESCE(?6,json_extract(data,'$.cc')),
            '$.priority',COALESCE(?7,json_extract(data,'$.priority')),
            '$.senderOnBehalfOf',COALESCE(?8,json_extract(data,'$.senderOnBehalfOf')),
            '$.headerMetadataKnown',json('true'),
            '$.serverDate',COALESCE(?9,json_extract(data,'$.serverDate')),
            '$.date',CASE WHEN json_extract(data,'$.date')='' THEN COALESCE(?9,json_extract(data,'$.date')) ELSE json_extract(data,'$.date') END,
            '$.preview',COALESCE(NULLIF(?10,''),json_extract(data,'$.preview'))
         ) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
        params![
            a.id,
            folder,
            remote,
            extra.size,
            extra.attachments,
            extra.cc,
            extra.priority,
            extra.sender_on_behalf_of,
            date,
            preview
        ],
    )
    .map_err(err)?;
    Ok(())
}

pub(crate) fn json_rows<T: serde::de::DeserializeOwned>(
    db: &Connection,
    sql: &str,
) -> Result<Vec<T>> {
    let mut query = db.prepare(sql).map_err(err)?;
    let rows = query
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?;
    rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
        .collect()
}

#[cfg(test)]
mod progress_count_tests {
    use super::*;

    fn reset_count_cache() {
        *LOCAL_COUNT_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "anser-progress-count-{}-{}",
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 7 封：INBOX 3、Sent 2、Reports 1、Trash 1。账号 a1 也要进 accounts 表，
    /// server-total 新键的账号消歧要靠它。
    fn seed(store: &Store) {
        let db = store.db().unwrap();
        db.execute("INSERT INTO accounts(id,data) VALUES('a1','{}')", [])
            .unwrap();
        db.execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a1','INBOX','1','m1'),('a1','INBOX','2','m2'),('a1','INBOX','3','m3'),
                 ('a1','Sent','1','m4'),('a1','Sent','2','m5'),
                 ('a1','Reports','1','m6'),('a1','Trash','1','m7')",
                [],
            )
            .unwrap();
    }

    fn add_account(store: &Store, id: &str) {
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO accounts(id,data) VALUES(?1,'{\"enabled\":true}')",
                params![id],
            )
            .unwrap();
    }

    /// 知澜 912/924 指定用例：完整写入路径 A 先刷新、B 延迟、B 恢复、
    /// 再补齐归档夹覆盖。任何一步没扫齐都判「待更新」。
    #[test]
    fn upgrade_transition_pending_until_second_account_refreshes() {
        let root = temp_root("transition");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        add_account(&store, "b@y");
        for (acc, folder) in [
            ("a@x", "INBOX"),
            ("a@x", "Archive"),
            ("b@y", "INBOX"),
            ("b@y", "Archive"),
        ] {
            store
                .db()
                .unwrap()
                .execute(
                    "INSERT INTO remote_folders(account_id,name,data) VALUES(?1,?2,'{\"selectable\":true}')",
                    params![acc, folder],
                )
                .unwrap();
        }
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1'),('b@y','INBOX','1','m2'),
                 ('a@x','Archive','1','m3'),('b@y','Archive','1','m4')",
                [],
            )
            .unwrap();
        // 升级前旧键（两账号共有的旧格式遗留）。
        store.set_setting("server-total:INBOX", "2").unwrap();
        // 账号 A 整箱扫描：写新键 + 退役同名旧键（与 network.rs 写入路径一致）。
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        store.clear_setting("server-total:INBOX").unwrap();
        let t = store.sync_progress_totals().unwrap();
        // B 还没刷：服务器只剩 A 的 1，本地按口径也只算 A——但必须标待更新。
        assert!(!t.complete, "B 未刷新时不得声称统计完整");
        assert_eq!(t.server_total, 1);
        assert_eq!(t.local_count, 1);
        // B 恢复（延迟后完成刷新）：收件箱归一，但归档夹还没扫 → 仍待更新。
        store.set_setting("server-total:b@y:INBOX", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(!t.complete, "归档夹未采样时不得声称统计完整");
        assert_eq!(t.server_total, 2);
        assert_eq!(t.local_count, 2);
        // 归档夹也扫齐（旧键此时已由各自扫描退役）：4/4 才算完整。
        store.set_setting("server-total:a@x:Archive", "1").unwrap();
        store.set_setting("server-total:b@y:Archive", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(t.complete);
        assert_eq!(t.server_total, 4);
        assert_eq!(t.local_count, 4);
    }

    /// 知澜 924 夹具：两账号都刷了收件箱，归档夹还留着旧统计 → 4/3 不得标完整。
    #[test]
    fn archive_folder_left_on_legacy_stats_stays_pending() {
        let root = temp_root("archive-legacy");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        add_account(&store, "b@y");
        for (acc, folder) in [
            ("a@x", "INBOX"),
            ("a@x", "Archive"),
            ("b@y", "INBOX"),
            ("b@y", "Archive"),
        ] {
            store
                .db()
                .unwrap()
                .execute(
                    "INSERT INTO remote_folders(account_id,name,data) VALUES(?1,?2,'{\"selectable\":true}')",
                    params![acc, folder],
                )
                .unwrap();
        }
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1'),('b@y','INBOX','1','m2'),
                 ('a@x','Archive','1','m3'),('b@y','Archive','1','m4')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        store.set_setting("server-total:b@y:INBOX", "1").unwrap();
        // 归档夹还是升级前的单一旧键（归属不明）。
        store.set_setting("server-total:Archive", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(!t.complete, "4/3 不得标完整");
        assert_eq!(t.server_total, 3);
        assert_eq!(t.local_count, 4);
        // 归档夹各自扫齐并退役旧键 → 4/4 完整。
        store.set_setting("server-total:a@x:Archive", "1").unwrap();
        store.set_setting("server-total:b@y:Archive", "1").unwrap();
        store.clear_setting("server-total:Archive").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(t.complete);
        assert_eq!(t.server_total, 4);
        assert_eq!(t.local_count, 4);
    }

    /// 侧栏断线提示（知澜 924）：重连 → 「连接已恢复，正在补查」；
    /// 补查成功清掉；重连后再失败被新错误覆盖；告警干净时不打扰。
    #[test]
    fn reconnect_pending_text_replaces_connection_lost_then_resolves() {
        let root = temp_root("reconnect");
        let store = Store::new(root).unwrap();
        let json = serde_json::json!({
            "id": "a1", "name": "A", "email": "a@x", "provider": "imap",
            "protocol": "imap", "incomingHost": "h", "incomingPort": 993,
            "incomingTls": "tls", "smtpHost": "s", "smtpPort": 465,
            "smtpTls": "tls", "username": "u", "smtpUsername": "u",
            "auth": "password", "enabled": true,
            "error": "Connection Lost"
        });
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO accounts(id,data) VALUES('a1',?1)",
                params![json.to_string()],
            )
            .unwrap();
        let account: Account = serde_json::from_value(json).unwrap();
        // 重连：Connection Lost → 连接已恢复，正在补查。
        store.mark_reconnect_pending(&account).unwrap();
        let data: String = store
            .db()
            .unwrap()
            .query_row("SELECT data FROM accounts WHERE id='a1'", [], |r| r.get(0))
            .unwrap();
        let current: Account = serde_json::from_str(&data).unwrap();
        assert_eq!(current.error.as_deref(), Some("连接已恢复，正在补查"));
        // 幂等：重复重连不重复写。
        store.mark_reconnect_pending(&account).unwrap();
        // 补查成功 → sync_scope 收尾清掉（这里直接模拟清空）。
        let cleared = serde_json::to_string(&Account {
            error: None,
            ..serde_json::from_str::<Account>(&data).unwrap()
        })
        .unwrap();
        store
            .db()
            .unwrap()
            .execute("UPDATE accounts SET data=?1 WHERE id='a1'", params![cleared])
            .unwrap();
        // 干净状态下再重连：不打扰。
        store.mark_reconnect_pending(&account).unwrap();
        let data: String = store
            .db()
            .unwrap()
            .query_row("SELECT data FROM accounts WHERE id='a1'", [], |r| r.get(0))
            .unwrap();
        let current: Account = serde_json::from_str(&data).unwrap();
        assert!(current.error.is_none(), "干净状态重连不得凭空造告警");
        // 重连后再失败：新错误覆盖「正在补查」。
        let failed = serde_json::to_string(&Account {
            error: Some("连接已恢复，正在补查".into()),
            ..serde_json::from_str::<Account>(&data).unwrap()
        })
        .unwrap();
        store
            .db()
            .unwrap()
            .execute("UPDATE accounts SET data=?1 WHERE id='a1'", params![failed])
            .unwrap();
        let refailed = serde_json::to_string(&Account {
            error: Some("Connection Lost".into()),
            ..serde_json::from_str::<Account>(&failed).unwrap()
        })
        .unwrap();
        store
            .db()
            .unwrap()
            .execute("UPDATE accounts SET data=?1 WHERE id='a1'", params![refailed])
            .unwrap();
        let data: String = store
            .db()
            .unwrap()
            .query_row("SELECT data FROM accounts WHERE id='a1'", [], |r| r.get(0))
            .unwrap();
        let current: Account = serde_json::from_str(&data).unwrap();
        assert_eq!(current.error.as_deref(), Some("Connection Lost"));
    }

    /// 旧夹名自身带冒号：账号表里没有 "a" 这个账号 → 整段当旧键夹名。
    /// 知澜 924：归属不明的旧键一律「统计待更新」，不再因单账号视为已覆盖。
    #[test]
    fn colon_in_legacy_folder_name_not_misparsed() {
        let root = temp_root("colon-folder");
        let store = Store::new(root).unwrap();
        add_account(&store, "solo");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('solo','Work:Sent','1','m1')",
                [],
            )
            .unwrap();
        // 旧键夹名 "Work:Sent"——首段 "Work" 不是账号 → 不得误判成新键。
        store.set_setting("server-total:Work:Sent", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(
            !t.complete,
            "归属不明的旧键只能当待更新，不得冒充完整统计"
        );
        assert_eq!(t.server_total, 1);
        assert_eq!(t.local_count, 1);
    }

    /// 无计数冷启：账号表有账号但一次扫描都没跑过 → 待更新，不冒充 0/0 全量。
    #[test]
    fn cold_start_without_any_sweep_is_pending() {
        let root = temp_root("cold-start");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1')",
                [],
            )
            .unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(!t.complete);
        assert_eq!(t.server_total, 0);
        assert_eq!(t.local_count, 1);
    }

    #[test]
    fn no_server_totals_falls_back_to_full_local_count() {
        let root = temp_root("fallback");
        let store = Store::new(root).unwrap();
        seed(&store);
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 7);
    }

    #[test]
    fn local_only_sent_folder_excluded_from_progress_count() {
        // 用例：本地「已发送」(folder=Sent) 服务器侧没有同名文件夹。
        // 服务器只有 INBOX/Reports/Trash → 已收只算这三夹，Sent 的 2 封不算。
        let root = temp_root("sent-excluded");
        let store = Store::new(root).unwrap();
        seed(&store);
        for (k, v) in [("server-total:INBOX", "3"), ("server-total:Reports", "1"), ("server-total:Trash", "1")] {
            store.set_setting(k, v).unwrap();
        }
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 5);
        // 邮件列表口径不变：Sent 里的来源仍 active=1，能正常列出。
        let n: i64 = store
            .db()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sources WHERE active=1 AND folder='Sent'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn server_sent_folder_counts_on_both_sides() {
        // 用例：本地和服务器各有一个已发送文件夹（同名 Sent）→ 两侧都算。
        let root = temp_root("sent-both");
        let store = Store::new(root).unwrap();
        seed(&store);
        for (k, v) in [
            ("server-total:INBOX", "3"),
            ("server-total:Reports", "1"),
            ("server-total:Trash", "1"),
            ("server-total:Sent", "2"),
        ] {
            store.set_setting(k, v).unwrap();
        }
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 7);
    }

    #[test]
    fn inactive_sources_never_counted() {
        let root = temp_root("inactive");
        let store = Store::new(root).unwrap();
        seed(&store);
        for (k, v) in [("server-total:INBOX", "3"), ("server-total:Trash", "1")] {
            store.set_setting(k, v).unwrap();
        }
        store
            .db()
            .unwrap()
            .execute("UPDATE sources SET active=0 WHERE folder='Reports'", [])
            .unwrap();
        reset_count_cache();
        // Reports 已停用：服务器侧若它还挂着总数也不该靠本地凑数。
        assert_eq!(store.count_local_mail().unwrap(), 4);
    }

    /// 知澜 910 夹具：两账号各 1 条同名 INBOX。旧键互相覆盖得 2 / 1；
    /// 新键（账号×文件夹）两侧都应是 2。
    #[test]
    fn multi_account_same_name_folders_counted_per_account() {
        let root = temp_root("multi-account");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        add_account(&store, "b@y");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1'),('b@y','INBOX','1','m2')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        store.set_setting("server-total:b@y:INBOX", "1").unwrap();
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 2);
        assert_eq!(store.server_mail_total_all().unwrap(), 2);
    }

    /// 账号×文件夹限定：a1 服务器有夹 X、a2 的 X 是本地独有 → 只算 a1 的。
    #[test]
    fn per_account_scoping_excludes_other_accounts_local_only_folder() {
        let root = temp_root("acct-scope");
        let store = Store::new(root).unwrap();
        add_account(&store, "a1");
        add_account(&store, "a2");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a1','INBOX','1','m1'),('a1','X','1','m2'),('a2','X','1','m3')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a1:INBOX", "1").unwrap();
        store.set_setting("server-total:a1:X", "1").unwrap();
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 2);
    }

    /// 旧格式键（无账号段）保持历史语义：该夹名下所有账号都算。
    #[test]
    fn legacy_key_counts_folder_across_accounts() {
        let root = temp_root("legacy");
        let store = Store::new(root).unwrap();
        add_account(&store, "a1");
        add_account(&store, "a2");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a1','INBOX','1','m1'),('a2','INBOX','1','m2')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:INBOX", "1").unwrap();
        reset_count_cache();
        assert_eq!(store.count_local_mail().unwrap(), 2);
    }

    /// 键解析：新三段（须命中真实账号）、旧两段、夹名含冒号不误判。
    #[test]
    fn parse_server_total_key_shapes() {
        let accounts = vec!["a@x".to_string()];
        assert_eq!(
            parse_server_total_key("server-total:a@x:INBOX", &accounts),
            (Some("a@x".into()), "INBOX".into())
        );
        assert_eq!(
            parse_server_total_key("server-total:a@x:Work/Sent:2024", &accounts),
            (Some("a@x".into()), "Work/Sent:2024".into())
        );
        // 首段不是真实账号 → 旧键，整段是夹名。
        assert_eq!(
            parse_server_total_key("server-total:ghost:INBOX", &accounts),
            (None, "ghost:INBOX".into())
        );
        assert_eq!(
            parse_server_total_key("server-total:INBOX", &accounts),
            (None, "INBOX".into())
        );
    }

    /// §4.3 反例 1：账号 A 已列出并统计，账号 B 已启用但从未 LIST（目录表无行）→ 必须判待更新。
    #[test]
    fn enabled_account_without_list_blocks_complete() {
        let root = temp_root("unlisted-account");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        add_account(&store, "b@y");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO remote_folders(account_id,name,data) VALUES('a@x','INBOX','{\"selectable\":true}')",
                [],
            )
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES('a@x','INBOX','1','m1')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(
            !t.complete,
            "已启用账号 b@y 从未列出目录，不得误报统计完整"
        );
        assert_eq!(t.server_total, 1);
        assert_eq!(t.local_count, 1);
    }

    fn test_remote_folder(account_id: &str, name: &str, selectable: bool) -> RemoteFolder {
        RemoteFolder {
            account_id: account_id.into(),
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            selectable,
            sync_error: None,
            roles: if name.eq_ignore_ascii_case("INBOX") {
                vec![FolderRole::Inbox]
            } else {
                vec![]
            },
            detected_roles: None,
        }
    }

    /// §4.3 反例 2：账号 B 成功 LIST 但确实无可选目录 → 区分「成功列出但为空」与「尚未知」。
    #[test]
    fn listed_empty_account_does_not_block_complete() {
        let root = temp_root("listed-empty");
        let store = Store::new(root).unwrap();
        let mut a = crate::tests::account();
        a.id = "a@x".into();
        a.email = "a@x".into();
        let mut b = crate::tests::account();
        b.id = "b@y".into();
        b.email = "b@y".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        store
            .save_remote_folders(&a.id, &[test_remote_folder(&a.id, "INBOX", true)])
            .unwrap();
        // 账号 B 成功 LIST 但为空（无可选目录）。
        store.save_remote_folders(&b.id, &[]).unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES('a@x','INBOX','1','m1')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(
            t.complete,
            "b@y 已明确列出且无可选目录，不应阻塞整体统计完整"
        );
        assert_eq!(t.server_total, 1);
        assert_eq!(t.local_count, 1);
    }

    /// §4.3 反例 3：停用账号的旧 server-total 键与本地来源不得计入进度总数，也不阻塞完整。
    #[test]
    fn disabled_account_excluded_from_progress_totals() {
        let root = temp_root("disabled-excluded");
        let store = Store::new(root).unwrap();
        add_account(&store, "a@x");
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO accounts(id,data) VALUES('b@y','{\"enabled\":false}')",
                [],
            )
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO remote_folders(account_id,name,data) VALUES
                 ('a@x','INBOX','{\"selectable\":true}'),
                 ('b@y','INBOX','{\"selectable\":true}')",
                [],
            )
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1'),('b@y','INBOX','1','m2'),('b@y','INBOX','2','m3')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        store.set_setting("server-total:b@y:INBOX", "5").unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(t.complete, "停用账号不应影响统计完整性");
        assert_eq!(t.server_total, 1, "停用账号的服务器计数不得计入");
        assert_eq!(t.local_count, 1, "停用账号的本地来源不得计入");
    }

    /// §4.3 反例 4：移出范围（删除或变不可选）的文件夹旧键不得污染总数；恢复后回到完整。
    #[test]
    fn removed_and_non_selectable_folder_stale_totals_excluded() {
        let root = temp_root("removed-folder");
        let store = Store::new(root).unwrap();
        let mut a = crate::tests::account();
        a.id = "a@x".into();
        a.email = "a@x".into();
        store.save_account(&a).unwrap();
        store
            .save_remote_folders(
                &a.id,
                &[
                    test_remote_folder(&a.id, "INBOX", true),
                    test_remote_folder(&a.id, "OldArchive", true),
                ],
            )
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES
                 ('a@x','INBOX','1','m1'),('a@x','OldArchive','1','m2')",
                [],
            )
            .unwrap();
        store.set_setting("server-total:a@x:INBOX", "1").unwrap();
        store.set_setting("server-total:a@x:OldArchive", "9").unwrap();

        // 服务端移除了 OldArchive，并新增不可选容器 Container。
        store
            .save_remote_folders(
                &a.id,
                &[
                    test_remote_folder(&a.id, "INBOX", true),
                    test_remote_folder(&a.id, "Container", false),
                ],
            )
            .unwrap();
        let t = store.sync_progress_totals().unwrap();
        assert!(t.complete);
        assert_eq!(t.server_total, 1, "已移出范围的 OldArchive 旧键不得继续计入");
        assert_eq!(t.local_count, 1, "已移出范围的 OldArchive 本地来源不得继续计入");
    }

    #[test]
    fn sync_progress_totals_scopes_to_single_account_and_caches_by_revision() {
        let root = temp_root("single-account-totals");
        let store = Store::new(root).unwrap();
        let mut a = crate::tests::account();
        a.id = "acc-a".into();
        a.email = "a@example.com".into();
        let mut b = a.clone();
        b.id = "acc-b".into();
        b.email = "b@example.com".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        store
            .save_remote_folders(&a.id, &[test_remote_folder(&a.id, "INBOX", true)])
            .unwrap();
        store
            .save_remote_folders(&b.id, &[test_remote_folder(&b.id, "INBOX", true)])
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES
                 ('acc-a','INBOX','1','m1',1),('acc-a','INBOX','2','m2',1),
                 ('acc-b','INBOX','1','m3',1)",
                [],
            )
            .unwrap();
        store.set_setting("server-total:acc-a:INBOX", "10").unwrap();
        store.set_setting("server-total:acc-b:INBOX", "20").unwrap();

        let ta = store.sync_progress_totals_for_account(Some("acc-a")).unwrap();
        assert!(ta.complete);
        assert_eq!((ta.local_count, ta.server_total), (2, 10));

        let tb = store.sync_progress_totals_for_account(Some("acc-b")).unwrap();
        assert!(tb.complete);
        assert_eq!((tb.local_count, tb.server_total), (1, 20));

        let all = store.sync_progress_totals().unwrap();
        assert!(all.complete);
        assert_eq!((all.local_count, all.server_total), (3, 30));
    }

    /// §4.3 反例 5：mark_reconnect_pending 不得覆盖非断线错误，且不得覆盖并发修改的账号配置。
    #[test]
    fn mark_reconnect_pending_preserves_non_disconnect_error_and_config() {
        let root = temp_root("reconnect-guard");
        let store = Store::new(root).unwrap();
        let mut account = crate::tests::account();
        account.id = "a1".into();
        account.email = "a@x".into();
        account.name = "Initial".into();
        account.error = Some("认证失败：用户名或密码错误".into());
        store.save_account(&account).unwrap();

        let _ = store.mark_reconnect_pending(&account).unwrap();
        let current = store.account("a1").unwrap();
        assert_eq!(
            current.error.as_deref(),
            Some("认证失败：用户名或密码错误"),
            "非断线错误不得被重连回调覆盖为「连接已恢复，正在补查」"
        );

        // 模拟并发修改了账号名与连接错误：必须保留最新账号名，仅条件替换断线错误。
        let mut updated = current.clone();
        updated.name = "Renamed".into();
        updated.error = Some("文件夹「INBOX」：Connection Lost".into());
        store
            .db()
            .unwrap()
            .execute(
                "UPDATE accounts SET data=?2 WHERE id=?1",
                params![updated.id, serde_json::to_string(&updated).unwrap()],
            )
            .unwrap();
        // 用旧快照 account 调用（旧 name = "Initial"），不得回写旧 name！
        let _ = store.mark_reconnect_pending(&account).unwrap();
        let after = store.account("a1").unwrap();
        assert_eq!(after.name, "Renamed", "不得覆盖并发更新的账号属性");
        assert_eq!(after.error.as_deref(), Some("连接已恢复，正在补查"));
    }

    /// 性能与正确性验证：连接池复用 + 单次 MIME 解析 + 详情 LRU 缓存 + 批量并行 detail_batch
    /// 覆盖 600 KB 单封与 42 封长会话，确认冷/热读正确且元数据变更实时反映。
    #[test]
    fn detail_pool_cache_and_batch_verify_600kb_and_42_messages() {
        let root = temp_root("perf-detail-batch");
        let store = Store::new(root).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();

        // 1) 600 KB 单封 HTML 邮件
        let big_html = format!("<html><body>{}</body></html>", "<p>Performance test paragraph for Anser mail client. </p>".repeat(10_500));
        let big_raw = format!(
            "From: Alice <alice@example.com>\r\nTo: Bob <bob@example.com>\r\nCc: Carol <carol@example.com>\r\nSubject: Big 600KB\r\nDate: Wed, 23 Dec 2026 08:00:00 +0000\r\nMessage-ID: <big-600k@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{big_html}"
        );
        assert!(big_raw.len() > 550_000);
        store
            .ingest(&account, "INBOX", "1:1", big_raw.as_bytes(), false)
            .unwrap();
        let big_id: String = store
            .db()
            .unwrap()
            .query_row("SELECT id FROM messages LIMIT 1", [], |r| r.get(0))
            .unwrap();

        let t0 = std::time::Instant::now();
        let cold = store.detail(&big_id).unwrap();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = std::time::Instant::now();
        let hot = store.detail(&big_id).unwrap();
        let hot_ms = t1.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(cold.original_hash, hot.original_hash);
        assert_eq!(cold.html.len(), hot.html.len());
        assert_eq!(hot.to.len(), 1);
        assert_eq!(hot.cc.len(), 1);
        println!("[perf-bench] 600KB single: cold={cold_ms:.2}ms hot={hot_ms:.2}ms");

        // 确认热缓存仍实时反映已读/星标变更。
        let mut flipped = hot.mail.clone();
        flipped.starred = true;
        store.update_mail(&flipped).unwrap();
        assert!(store.detail(&big_id).unwrap().mail.starred);

        // 2) 42 封长会话批量并行读取
        let mut ids = Vec::with_capacity(42);
        for i in 0..42u32 {
            let raw = format!(
                "From: User{i} <u{i}@example.com>\r\nTo: Bob <bob@example.com>\r\nSubject: Thread 42\r\nDate: Wed, 23 Dec 2026 09:{:02}:00 +0000\r\nMessage-ID: <t42-{i}@example.com>\r\nIn-Reply-To: <t42-0@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Message #{i} body content</p>",
                i % 60
            );
            store
                .ingest(
                    &account,
                    "INBOX",
                    &format!("1:{}", i + 10),
                    raw.as_bytes(),
                    false,
                )
                .unwrap();
        }
        {
            let db = store.db().unwrap();
            let mut st = db
                .prepare("SELECT id FROM messages WHERE id != ?1 ORDER BY rowid")
                .unwrap();
            for r in st.query_map([&big_id], |r| r.get::<_, String>(0)).unwrap() {
                ids.push(r.unwrap());
            }
        }
        assert_eq!(ids.len(), 42);
        let t2 = std::time::Instant::now();
        let batch_cold = store.detail_batch(&ids);
        let batch_cold_ms = t2.elapsed().as_secs_f64() * 1000.0;
        let t3 = std::time::Instant::now();
        let batch_hot = store.detail_batch(&ids);
        let batch_hot_ms = t3.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(batch_cold.len(), 42);
        assert_eq!(batch_hot.len(), 42);
        assert!(batch_cold.iter().all(|item| item.detail.is_some() && item.error.is_none()));
        assert!(batch_hot.iter().all(|item| item.detail.is_some() && item.error.is_none()));
        println!("[perf-bench] 42-msg batch: cold={batch_cold_ms:.2}ms hot={batch_hot_ms:.2}ms");
    }

    #[test]
    fn detail_recovers_persists_preview_and_clears_retry_including_cache_hit() {
        let root = temp_root("detail-preview-hot");
        let store = Store::new(root).unwrap();
        let mut account = crate::tests::account();
        account.id = "acc-preview".into();
        account.email = "test@example.com".into();
        account.save_locally = true;
        store.save_account(&account).unwrap();
        let raw = b"From: jerry@example.com\r\nTo: sales@example.com\r\nSubject: EMC price\r\nDate: Thu, 24 Dec 2026 11:40:11 +0800\r\nMessage-ID: <prev-test-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nDear ALL, DG surcharge USD400/TEU.\r\n";
        assert!(store.ingest(&account, "INBOX", "1:100", raw, false).unwrap());
        let mail_id: String = store
            .db()
            .unwrap()
            .query_row("SELECT id FROM messages LIMIT 1", [], |r| r.get(0))
            .unwrap();
        {
            let db = store.db().unwrap();
            db.execute(
                "UPDATE messages SET data=json_set(data,'$.preview','') WHERE id=?1",
                params![mail_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO preview_retry(account_id,folder,remote_id,attempts,next_attempt_at,last_kind,updated_at) VALUES(?1,'INBOX','1:100',1,9999999999,'empty',1000)",
                params![account.id],
            )
            .unwrap();
        }
        assert_eq!(store.mail(&mail_id).unwrap().preview, "");

        let cold = store.detail(&mail_id).unwrap();
        assert!(cold.mail.preview.contains("Dear ALL"), "cold={}", cold.mail.preview);
        assert!(
            store.mail(&mail_id).unwrap().preview.contains("DG surcharge"),
            "persisted preview missing"
        );
        let retry_left: i64 = store
            .db()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM preview_retry WHERE account_id=?1 AND folder='INBOX' AND remote_id='1:100'",
                params![account.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(retry_left, 0);

        // 模拟预览被截断（如仅剩 "Dear Jared,"）或残留短 Base64（如 "RGVhciBDbGllbnQNCg0"），
        // 命中 detail_cache 与冷读均应自动升级为完整 140 字预览并持久化。
        for broken in ["", "Dear ALL,", "RGVhciBDbGllbnQNCg0"] {
            store
                .db()
                .unwrap()
                .execute(
                    "UPDATE messages SET data=json_set(data,'$.preview',?2) WHERE id=?1",
                    params![mail_id, broken],
                )
                .unwrap();
            let hot = store.detail(&mail_id).unwrap();
            assert!(
                hot.mail.preview.contains("DG surcharge"),
                "broken={broken:?} hot={}",
                hot.mail.preview
            );
            assert!(
                store.mail(&mail_id).unwrap().preview.contains("DG surcharge"),
                "broken={broken:?} did not persist"
            );
        }

        // preview_is_dirty 不得误伤正常英文商贸邮件、--> 箭头或 URL，同时拦截短 Base64 与 MIME 头。
        assert!(!Store::preview_is_dirty(
            "Dear Kivanc Shipper accept POL SHANGHAI, pls kindly check below option Carrier HPL COC SHANGHAI IZMIT ETD 01/01 ETA 05/02 OF USD 6900/40 HC"
        ));
        assert!(!Store::preview_is_dirty(
            "Dear Customer Please kindly note SI/Voucher/CY cut-off change of HONG DA XIN 718/650S, bookings were arranged below: Shipment Container Load"
        ));
        assert!(!Store::preview_is_dirty(
            "--> Dear, POLSTAR HOLDING WOŁOSZCZUK SP. K. 帮忙问问这个抬头的EORI号哦"
        ));
        assert!(!Store::preview_is_dirty(
            "Please check tracking link https://example.com/track?id=ab12"
        ));
        assert!(Store::preview_is_dirty("RGVhciBDbGllbnQNCg0"));
        assert!(Store::preview_is_dirty("--=_Part_697102_1392485532"));
        assert!(Store::preview_is_dirty("Content-Type: text/plain; charset=utf-8"));
        assert!(Store::preview_is_dirty("Dear=20Client=0D=0A"));
    }

    #[test]
    fn snapshot_metadata_merged_unread_and_totals_cache_stay_exact() {
        let root = temp_root("merged-unread-totals");
        let store = Store::new(root).unwrap();
        let mut account = crate::tests::account();
        account.id = "acc-meta".into();
        account.email = "meta@example.com".into();
        account.save_locally = true;
        store.save_account(&account).unwrap();

        let msg1 = b"From: a@example.com\r\nTo: meta@example.com\r\nSubject: M1\r\nDate: Thu, 24 Dec 2026 09:00:00 +0800\r\nMessage-ID: <m1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBody 1\r\n";
        let msg2 = b"From: b@example.com\r\nTo: meta@example.com\r\nSubject: M2\r\nDate: Thu, 24 Dec 2026 10:00:00 +0800\r\nMessage-ID: <m2@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBody 2\r\n";
        assert!(store.ingest(&account, "INBOX", "1:1", msg1, false).unwrap());
        // Same msg1 duplicated in Archive folder must still count as 1 global unread!
        let _ = store.ingest(&account, "Archive", "2:1", msg1, false).unwrap();
        // msg2 ingested unread, then deactivate its source to simulate local-only unread mail.
        assert!(store.ingest(&account, "INBOX", "1:2", msg2, false).unwrap());
        let msg2_id: String = store
            .db()
            .unwrap()
            .query_row(
                "SELECT mail_id FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id='1:2'",
                params![account.id],
                |r| r.get(0),
            )
            .unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "UPDATE sources SET active=0 WHERE account_id=?1 AND folder='INBOX' AND remote_id='1:2'",
                params![account.id],
            )
            .unwrap();

        let snap = store.snapshot_metadata(&store.db().unwrap(), Vec::new(), 0, false).unwrap();
        assert_eq!(snap.stats.total, 2);
        assert_eq!(snap.stats.unread, 2, "must count deduped + local-only unread");

        // Mark msg2 read: unread drops to 1 while totals cache remains exact.
        store.change_mail(&msg2_id, "read", "true").unwrap();
        let snap2 = store.snapshot_metadata(&store.db().unwrap(), Vec::new(), 0, false).unwrap();
        assert_eq!(snap2.stats.total, 2);
        assert_eq!(snap2.stats.unread, 1);
    }
}
