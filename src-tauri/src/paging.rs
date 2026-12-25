//! Fixed-size SQL pages. Scope and revision bind every continuation cursor.
use crate::{conversation, models::*, search, store::Store};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::{
    params, params_from_iter, types::Value, Connection, OptionalExtension, Transaction,
    TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRequest {
    pub query: Query,
    #[serde(default)]
    pub cursor: String,
    #[serde(default)]
    pub date_from: String,
    #[serde(default)]
    pub date_before: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    #[serde(flatten)]
    pub snapshot: Snapshot,
    pub next_cursor: Option<String>,
    #[allow(dead_code)]
    pub revision: i64,
    pub reset: bool,
    #[serde(default)]
    pub total_pending: bool,
    pub body_coverage: Coverage,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub known: u64,
    pub unknown: u64,
}
pub(crate) struct PageRows {
    pub messages: Vec<Mail>,
    pub matched: u64,
    pub next_cursor: Option<String>,
    #[allow(dead_code)]
    pub revision: i64,
    pub reset: bool,
    pub body_coverage: Coverage,
}
#[derive(Debug, Serialize)]
pub struct Neighbor {
    pub mail: Option<Mail>,
    #[allow(dead_code)]
    pub revision: i64,
}
#[derive(Serialize, Deserialize)]
struct Cursor {
    version: u8,
    revision: i64,
    scope: String,
    instant: Option<f64>,
    id: String,
}
pub fn initialize(db: &Connection) -> Result<()> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(err)?;
    // 老库的 conversation_counts 没有 last_instant，CREATE TABLE IF NOT EXISTS
    // 不会补列，必须先 ALTER；重复执行会报 duplicate column，吞掉即可。
    {
        let has = tx
            .prepare(
                "SELECT 1 FROM pragma_table_info('conversation_counts') WHERE name='last_instant'",
            )
            .and_then(|mut s| s.exists([]))
            .unwrap_or(true);
        if !has {
            let _ = tx.execute(
                "ALTER TABLE conversation_counts ADD COLUMN last_instant REAL",
                [],
            );
        }
        let has = tx
            .prepare(
                "SELECT 1 FROM pragma_table_info('conversation_counts') WHERE name='source_folder'",
            )
            .and_then(|mut s| s.exists([]))
            .unwrap_or(true);
        if !has {
            let _ = tx.execute(
                "ALTER TABLE conversation_counts ADD COLUMN source_folder TEXT NOT NULL DEFAULT ''",
                [],
            );
        }
        for (column, decl) in [
            ("account_id", "TEXT NOT NULL DEFAULT ''"),
            ("source_folder", "TEXT NOT NULL DEFAULT ''"),
            ("instant", "REAL"),
        ] {
            let has = tx
                .prepare(&format!(
                    "SELECT 1 FROM pragma_table_info('conversation_members') WHERE name='{column}'"
                ))
                .and_then(|mut s| s.exists([]))
                .unwrap_or(true);
            if !has {
                let _ = tx.execute(
                    &format!("ALTER TABLE conversation_members ADD COLUMN {column} {decl}"),
                    [],
                );
            }
        }
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS query_revision(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL);
        INSERT OR IGNORE INTO query_revision VALUES(1,1);
        CREATE TABLE IF NOT EXISTS graph_projection(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL);
        INSERT OR IGNORE INTO graph_projection VALUES(1,-1);
        CREATE TABLE IF NOT EXISTS conversation_members(mail_id TEXT PRIMARY KEY,root TEXT NOT NULL,trashed INTEGER NOT NULL,account_id TEXT NOT NULL DEFAULT '',source_folder TEXT NOT NULL DEFAULT '',instant REAL);
        CREATE INDEX IF NOT EXISTS conversation_members_root ON conversation_members(root,trashed);
        -- 切具体文件夹也要能走索引取最近 N 个对话，否则只能全表展开再排序。
        CREATE INDEX IF NOT EXISTS cm_folder_time ON conversation_members(account_id,source_folder,instant DESC,root);
        -- 切文件夹的查询只按 source_folder 过滤（账号由 where 子句兜），
        -- 没有 account_id 前缀就用不上上面那条复合索引。
        CREATE INDEX IF NOT EXISTS cm_folder_only ON conversation_members(source_folder,instant DESC,root);
        -- ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC) 没有这条
        -- 就要把 2.5 万行扔进临时 B-tree 排一次（实测 2.5 秒磁盘 IO）。
        CREATE INDEX IF NOT EXISTS cm_root_instant ON conversation_members(root,instant DESC);
        CREATE TABLE IF NOT EXISTS conversation_counts(root TEXT NOT NULL,trashed INTEGER NOT NULL,count INTEGER NOT NULL,last_instant REAL,source_folder TEXT NOT NULL DEFAULT '',PRIMARY KEY(root,trashed));
        -- 切文件夹要按「最近一封」倒序取前 200 个对话。没有这一列时，只能把
        -- 全部成员行展开再做 ROW_NUMBER 排序，26 万行 1.3 秒。
        CREATE INDEX IF NOT EXISTS conv_counts_time ON conversation_counts(trashed,last_instant DESC);
        CREATE INDEX IF NOT EXISTS conv_counts_folder ON conversation_counts(source_folder,last_instant DESC);
        -- 一个对话可以横跨多个文件夹（库里有 2,169 个），所以「对话在哪个
        -- 文件夹、最近一封是什么时候」必须是独立的多对多表，不能塞进
        -- conversation_counts（它的主键是 root，一个对话只能有一行）。
        CREATE TABLE IF NOT EXISTS conversation_folder_index(root TEXT NOT NULL,account_id TEXT NOT NULL,source_folder TEXT NOT NULL,last_instant REAL,PRIMARY KEY(root,account_id,source_folder));
        CREATE INDEX IF NOT EXISTS cfi_folder ON conversation_folder_index(account_id,source_folder,last_instant DESC,root);
        -- 「选中账号 + 全部邮件」按账号取最近对话；source_folder 夹在中间
        -- 的复合索引用不上排序，只能全表 GROUP BY MAX()（实测 307ms）。
        CREATE INDEX IF NOT EXISTS cfi_account_time ON conversation_folder_index(account_id,last_instant DESC);
        DROP TRIGGER IF EXISTS listing_update;
        CREATE TRIGGER listing_update AFTER UPDATE OF data,account_id,id ON messages BEGIN
            UPDATE message_listing SET id=NEW.id,account_id=NEW.account_id,data=json_set(NEW.data,'$.body','') WHERE id=OLD.id;
            UPDATE conversation_revision SET version=version+1 WHERE OLD.id IS NOT NEW.id OR OLD.account_id IS NOT NEW.account_id OR
                json_extract(OLD.data,'$.messageId','$.serverMessageId','$.inReplyTo','$.references','$.trashed','$.savedLocally') IS NOT
                json_extract(NEW.data,'$.messageId','$.serverMessageId','$.inReplyTo','$.references','$.trashed','$.savedLocally');
        END;
        CREATE TRIGGER IF NOT EXISTS paging_message_insert AFTER INSERT ON messages BEGIN UPDATE query_revision SET version=version+1; END;
        CREATE TRIGGER IF NOT EXISTS paging_message_update AFTER UPDATE OF data,account_id,hash,id ON messages
            WHEN OLD.data IS NOT NEW.data OR OLD.account_id IS NOT NEW.account_id OR OLD.hash IS NOT NEW.hash OR OLD.id IS NOT NEW.id
            BEGIN UPDATE query_revision SET version=version+1; END;
        CREATE TRIGGER IF NOT EXISTS paging_message_delete AFTER DELETE ON messages BEGIN UPDATE query_revision SET version=version+1; END;
        CREATE TRIGGER IF NOT EXISTS paging_account_insert AFTER INSERT ON accounts BEGIN UPDATE query_revision SET version=version+1; END;
        CREATE TRIGGER IF NOT EXISTS paging_account_delete AFTER DELETE ON accounts BEGIN UPDATE query_revision SET version=version+1; END;
        CREATE TRIGGER IF NOT EXISTS paging_account_update AFTER UPDATE ON accounts
            WHEN OLD.id IS NOT NEW.id OR json_remove(OLD.data,'$.lastSync','$.error','$.name') IS NOT json_remove(NEW.data,'$.lastSync','$.error','$.name')
            BEGIN UPDATE query_revision SET version=version+1; END;
        ").map_err(err)?;
    for (table, changed) in [
        ("sources","OLD.active IS NOT NEW.active OR OLD.mail_id IS NOT NEW.mail_id OR OLD.folder IS NOT NEW.folder OR OLD.account_id IS NOT NEW.account_id OR OLD.remote_id IS NOT NEW.remote_id"),
        ("folder_health","OLD.account_id IS NOT NEW.account_id OR OLD.folder IS NOT NEW.folder OR OLD.identity IS NOT NEW.identity"),
        ("remote_folders","OLD.account_id IS NOT NEW.account_id OR OLD.name IS NOT NEW.name OR OLD.data IS NOT NEW.data"),
        ("outbox","OLD.id IS NOT NEW.id OR OLD.status IS NOT NEW.status"),
    ] {
        for action in ["insert", "delete", "update"] {
            let condition=if action=="update" {format!("WHEN {changed}")}else{String::new()};
            let topology=if table=="folder_health" {"UPDATE conversation_revision SET version=version+1;"}else{""};
            // Sources and server receipt changes may affect membership/filter
            // visibility even when no message JSON was updated.
            tx.execute_batch(&format!("DROP TRIGGER IF EXISTS paging_{table}_{action}; CREATE TRIGGER paging_{table}_{action} AFTER {action} ON {table} {condition} BEGIN UPDATE query_revision SET version=version+1; {topology} END;")).map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}
fn graph_revision(db: &Connection) -> Result<i64> {
    db.query_row(
        "SELECT version FROM conversation_revision WHERE id=1",
        [],
        |r| r.get(0),
    )
    .map_err(err)
}
fn projection_revision(db: &Connection) -> Result<i64> {
    db.query_row(
        "SELECT revision FROM graph_projection WHERE id=1",
        [],
        |r| r.get(0),
    )
    .map_err(err)
}
pub(crate) fn materialize_graph(db: &Connection) -> Result<()> {
    // 1) 无写锁快速早退：修订号已一致且索引非空时直接返回，绝不抢 BEGIN IMMEDIATE 写锁。
    let pre_rev = graph_revision(db)?;
    let pre_proj = projection_revision(db)?;
    let pre_index_empty: bool = db
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM conversation_folder_index LIMIT 1)",
            [],
            |r| r.get(0),
        )
        .unwrap_or(true);
    if pre_rev == pre_proj && !pre_index_empty {
        return Ok(());
    }
    // 2) 大库（>20,000 封）增量追赶：先在只读快照上找出少量差异行，再以毫秒级写事务修补并推进
    // graph_projection，彻底消除全库 35 万行 DELETE+INSERT 持写锁 25 秒与 600MB WAL 暴涨。
    let is_large: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM conversation_members LIMIT 1 OFFSET 20000)",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    let no_quarantine: bool = db
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM folder_health LIMIT 1)",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if is_large && !pre_index_empty && no_quarantine {
        const MAX_INCREMENTAL_DELTA: usize = 2000;
        let missing: Vec<String> = db
            .prepare(
                "SELECT m.id FROM messages m
                 LEFT JOIN conversation_members cm ON cm.mail_id=m.id
                 WHERE cm.mail_id IS NULL LIMIT 2001",
            )
            .map_err(err)?
            .query_map([], |r| r.get(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let extra: Vec<String> = if missing.len() <= MAX_INCREMENTAL_DELTA {
            db.prepare(
                "SELECT cm.mail_id FROM conversation_members cm
                 LEFT JOIN messages m ON m.id=cm.mail_id
                 WHERE m.id IS NULL LIMIT 2001",
            )
            .map_err(err)?
            .query_map([], |r| r.get(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?
        } else {
            Vec::new()
        };
        let mismatched: Vec<String> = if missing.len() + extra.len() <= MAX_INCREMENTAL_DELTA {
            db.prepare(
                "SELECT cm.mail_id FROM conversation_members cm
                 JOIN search_documents d ON d.mail_id=cm.mail_id
                 WHERE cm.trashed!=d.trashed
                    OR cm.source_folder!=d.source_folder
                    OR cm.account_id!=d.account_id
                 LIMIT 2001",
            )
            .map_err(err)?
            .query_map([], |r| r.get(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?
        } else {
            Vec::new()
        };
        if missing.len() + extra.len() + mismatched.len() <= MAX_INCREMENTAL_DELTA {
            let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(err)?;
            let still_no_quarantine: bool = tx
                .query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM folder_health LIMIT 1)",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if still_no_quarantine {
                let revision = graph_revision(&tx)?;
                if revision != projection_revision(&tx)? {
                    for id in &extra {
                        conversation::remove_message_live_in(&tx, id)?;
                    }
                    for id in missing.iter().chain(mismatched.iter()) {
                        if let Ok(mail) = Store::mail_in(&tx, id) {
                            let _ = conversation::link_message_live_in(&tx, &mail);
                        }
                    }
                    tx.execute(
                        "UPDATE graph_projection SET revision=?1 WHERE id=1",
                        [revision],
                    )
                    .map_err(err)?;
                }
                return tx.commit().map_err(err);
            }
        }
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(err)?;
    let revision = graph_revision(&tx)?;
    // 新加的 conversation_folder_index 在老库里是空的；只看修订号会跳过
    // 重建，切文件夹就永远报「没有对话」。这里把「索引表为空」也当作需要
    // 重建的信号。
    let index_empty = tx
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM conversation_folder_index LIMIT 1)",
            [],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(true);
    if revision != projection_revision(&tx)? || index_empty {
        let (_graph, members) = conversation::projection(&tx)?;
        tx.execute_batch("DELETE FROM conversation_members; DELETE FROM conversation_counts;")
            .map_err(err)?;
        {
            let mut insert = tx
                // 必须写明列：表后来多了 account_id/source_folder/instant 三列，
                // 不带列名的 VALUES 会因为列数不匹配整条失败（错误被外层吞掉，
                // 表现就是 conversation_folder_index 一直是空的）。
                .prepare("INSERT INTO conversation_members(mail_id,root,trashed) VALUES(?1,?2,?3)")
                .map_err(err)?;
            for m in members {
                insert
                    .execute(params![m.id, m.root, m.trashed])
                    .map_err(err)?;
            }
            // 成员表补上账号/文件夹/时间三列：切具体文件夹时靠
            // (account_id,source_folder,instant DESC) 覆盖索引取最近 800 个对话，
            // 不用展开全部 26 万行。
            tx.execute_batch(
                "UPDATE conversation_members SET
                   account_id=COALESCE((SELECT account_id FROM search_documents WHERE mail_id=conversation_members.mail_id),''),
                   source_folder=COALESCE((SELECT source_folder FROM search_documents WHERE mail_id=conversation_members.mail_id),''),
                   instant=(SELECT instant FROM search_documents WHERE mail_id=conversation_members.mail_id);",
            )
            .map_err(err)?;
            // last_instant 直接从刚插好的成员表算：按 root 取最新一封的时间。
            // 一次 GROUP BY，比回去改 projection 的返回结构小得多。
            tx.execute_batch(
                "INSERT INTO conversation_counts(root,trashed,count,last_instant,source_folder)
                 SELECT cm.root,cm.trashed,COUNT(*),MAX(d.instant),
                   COALESCE((SELECT d2.source_folder FROM conversation_members cm2
                             JOIN search_documents d2 ON d2.mail_id=cm2.mail_id
                             WHERE cm2.root=cm.root AND cm2.trashed=cm.trashed
                             ORDER BY d2.instant DESC LIMIT 1),'')
                 FROM conversation_members cm
                 JOIN search_documents d ON d.mail_id=cm.mail_id
                 GROUP BY cm.root,cm.trashed;",
            )
            .map_err(err)?;
            tx.execute_batch(
                "DELETE FROM conversation_folder_index;
                 INSERT INTO conversation_folder_index(root,account_id,source_folder,last_instant)
                 SELECT DISTINCT cm.root,d.account_id,d.source_folder,MAX(d.instant) OVER (PARTITION BY cm.root,d.account_id,d.source_folder)
                 FROM conversation_members cm
                 JOIN search_documents d ON d.mail_id=cm.mail_id;",
            )
            .map_err(err)?;
        }
        tx.execute(
            "UPDATE graph_projection SET revision=?1 WHERE id=1",
            [revision],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}
fn startup_warm() -> bool {
    static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    STARTED
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
        < 90
}

impl Store {
    #[allow(dead_code)]
    pub(crate) fn ensure_conversation_graph(&self) -> Result<()> {
        self.ensure_conversation_graph_for(None).map(|_| ())
    }

    /// 返回 `true` 表示刚刚执行了全库重建，`false` 表示复用了现有投影（需要调用方按需做单封增量自愈）。
    pub(crate) fn ensure_conversation_graph_for(&self, mail_id: Option<&str>) -> Result<bool> {
        let db = self.db()?;
        if graph_revision(&db)? != projection_revision(&db)? {
            // 同步活跃期间或启动 90s 预热期内（大库 >5000 封）绝不在点击邮件时触发全库 37 万行
            // materialize_graph（曾导致点击任意邮件卡死 15–30 秒抢写锁）：
            // 由 conversation_inner 在返回前对目标邮件执行亚毫秒级增量合并，同步结束再统一核对。
            if crate::network::sweep_active() || startup_warm() {
                let has_member = match mail_id {
                    Some(id) => db
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM conversation_members WHERE mail_id=?1)",
                            [id],
                            |r| r.get::<_, bool>(0),
                        )
                        .unwrap_or(false),
                    None => false,
                };
                if has_member {
                    let small: bool = db
                        .query_row("SELECT COUNT(*)<=5000 FROM messages", [], |r| r.get(0))
                        .unwrap_or(false);
                    if !small {
                        return Ok(false);
                    }
                }
            }
            materialize_graph(&db)?;
            return Ok(true);
        }
        Ok(false)
    }
}
fn date_bound(input: &str) -> Result<Option<f64>> {
    if input.is_empty() {
        return Ok(None);
    }
    let date = chrono::DateTime::parse_from_rfc3339(input).map_err(|_| "时间筛选格式无效")?;
    // Match SQLite's integer Julian-millisecond numerator before division so
    // exact inclusive boundaries cannot shift by a floating addition ULP.
    Ok(Some(
        (210866760000000_i64 + date.timestamp_millis()) as f64 / 86400000.0,
    ))
}
fn decode(value: &str) -> Result<Option<Cursor>> {
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > 4096 {
        return Err("分页游标无效，请重新搜索".into());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| "分页游标无效，请重新搜索")?;
    let c: Cursor = serde_json::from_slice(&bytes).map_err(|_| "分页游标无效，请重新搜索")?;
    if c.version != 1
        || c.revision < 0
        || c.scope.len() != 64
        || c.id.is_empty()
        || c.instant.is_some_and(|v| !v.is_finite())
    {
        return Err("分页游标无效，请重新搜索".into());
    }
    Ok(Some(c))
}
fn scope(request: &PageRequest) -> Result<String> {
    let mut clean = request.clone();
    clean.cursor.clear();
    clean.query.limit = 0;
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&clean).map_err(err)?)
    ))
}
fn coverage_scope(request: &PageRequest) -> Result<String> {
    let mut clean = request.clone();
    clean.cursor.clear();
    clean.query.limit = 0;
    clean.query.search.clear();
    clean.query.search_field.clear();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&clean).map_err(err)?)
    ))
}
fn bindings(
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    searching: bool,
) -> Vec<Value> {
    let q = &request.query;
    vec![
        q.account_id.clone().into(),
        if searching {
            q.search.clone()
        } else {
            String::new()
        }
        .into(),
        q.folder.clone().into(),
        q.view.clone().into(),
        (q.unread_only as i64).into(),
        (q.starred_only as i64).into(),
        (q.attachments_only as i64).into(),
        q.search_field.clone().into(),
        q.remote_folder.clone().into(),
        if searching {
            search::phrase(&q.search).unwrap_or_default()
        } else {
            String::new()
        }
        .into(),
        from.into(),
        before.into(),
        (q.remote_folder_tree as i64).into(),
        q.remote_folder_delimiter.clone().into(),
        (q.exclude_sent as i64).into(),
        q.tag.clone().into(),
    ]
}
#[allow(dead_code)]
fn filtered_where(indexed: bool) -> String {
    filtered_where_ex(indexed, false)
}
fn filtered_where_ex(indexed: bool, readable_all: bool) -> String {
    filtered_where_alias(indexed, readable_all, "d", "listing")
}
/// Same predicate as `filtered_where_ex`, but emitted against arbitrary table
/// aliases. The index-driven conversation path needs the identical filter over
/// `search_documents`/`message_listing` under different aliases (candidate scan,
/// per-root "is this the newest eligible mail" check, and per-root flag roll-up)
/// so the three queries agree on exactly which mail is eligible.
fn filtered_where_alias(indexed: bool, readable_all: bool, doc: &str, listing: &str) -> String {
    // The projection carries scalar filters; only Sent's role/source fallback
    // still needs the small body-free JSON record.
    let mut where_sql = search::listing_predicate(indexed, false);
    for (json, column) in [
        ("localFolder", "local_folder"),
        ("isRead", "is_read"),
        ("trashed", "trashed"),
        ("starred", "starred"),
        ("hasAttachments", "has_attachments"),
    ] {
        where_sql = where_sql.replace(
            &format!("json_extract(data,'$.{json}')"),
            &format!("{doc}.{column}"),
        );
    }
    where_sql = where_sql.replace(
        "COALESCE(json_extract(data,'$.savedLocally'),1)",
        &format!("{doc}.saved_locally"),
    );
    // Prefer the indexed scalar `mail_id` for the search join, then retarget the
    // remaining `listing.*` references (Sent roles, folder/tag membership) to the
    // caller's listing alias.
    where_sql = where_sql.replace(
        "listing.id IN (SELECT mail_id FROM search_documents",
        &format!("{doc}.mail_id IN (SELECT mail_id FROM search_documents"),
    );
    if listing != "listing" {
        where_sql = where_sql.replace("listing.", &format!("{listing}."));
    }
    // Match readable_listing without evaluating the quarantined-source view
    // for every saved message. Saved originals are always readable.
    // folder_health 为空 = 没有任何被判为不可信的源 = 所有邮件都可读，
    // 这个谓词恒真。以前不管有没有数据都逐行跑两次大表 JOIN（sources
    // 36 万行），而库里 saved_locally=0 的有 33 万行——首屏 3 秒几乎全耗
    // 在这。空表时直接短路成恒真，语义完全等价。
    // folder_health 为空 = 没有任何源被判为不可信 = 所有邮件都可读。这个判定
    // 交给 Rust 查一次（readable_all），而不是在 SQL 里逐行跑子查询——实测
    // 25,645 行 × 3 个子查询 = 2.3 秒，首屏 3 秒几乎全在这。
    if readable_all {
        return format!(
            "({where_sql}) AND (?11 IS NULL OR {doc}.instant>=?11) AND (?12 IS NULL OR {doc}.instant<?12)"
        );
    }
    let readable = format!(
        "({doc}.saved_locally=1
        OR NOT EXISTS(SELECT 1 FROM sources rs JOIN folder_health rh
            ON rh.account_id=rs.account_id AND rh.folder=rs.folder
            WHERE rs.mail_id={doc}.mail_id AND rs.active=1)
        OR EXISTS(SELECT 1 FROM trusted_sources rt
            WHERE rt.mail_id={doc}.mail_id AND rt.active=1))"
    );
    format!("({readable}) AND {where_sql} AND (?11 IS NULL OR {doc}.instant>=?11) AND (?12 IS NULL OR {doc}.instant<?12)")
}
#[allow(dead_code)]
fn filtered(indexed: bool, readable_all: bool) -> String {
    format!(
        "FROM search_documents d JOIN message_listing listing ON listing.id=d.mail_id WHERE {}",
        filtered_where_ex(indexed, readable_all)
    )
}
fn units(request: &PageRequest, materialized: bool) -> String {
    units_ex(request, materialized, false)
}
/// Looks up `mail_id`s of `outbox` rows with `status='sent'` via the
/// `sources(account_id, folder, remote_id)` primary key instead of scanning
/// `sources_active(active=1)` across 390k+ rows.
fn outbox_sent_mail_ids(
    tx: &Connection,
    accounts: &[String],
) -> Result<Option<Vec<String>>> {
    let oids: Vec<String> = tx
        .prepare_cached("SELECT id FROM outbox WHERE status='sent' LIMIT 501")
        .map_err(err)?
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;
    if oids.len() > 500 {
        return Ok(None);
    }
    if oids.is_empty() || accounts.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut found: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut stmt = tx
        .prepare_cached(
            "SELECT s.mail_id
             FROM sources s
             JOIN message_listing ml ON ml.id=s.mail_id
             WHERE s.account_id=?1 AND s.folder='Sent' AND s.remote_id=?2
               AND s.active=1 AND json_extract(ml.data,'$.sourceFolder')='Sent'",
        )
        .map_err(err)?;
    for acc in accounts {
        for oid in &oids {
            let rows = stmt
                .query_map(params![acc, oid], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for row in rows {
                found.insert(row.map_err(err)?);
                if found.len() > 500 {
                    return Ok(None);
                }
            }
        }
    }
    Ok(Some(found.into_iter().collect()))
}

struct ResolvedRoleFilters {
    helper_ctes: Vec<String>,
    sent_sql: String,
    draft_sql: String,
    extra_params: Vec<Value>,
}

fn push_param(extra_params: &mut Vec<Value>, base_idx: usize, value: Value) -> String {
    let idx = base_idx + extra_params.len();
    extra_params.push(value);
    format!("?{idx}")
}

/// Pre-resolves `sent` / `drafts` role-folder sets and small fallback/outbox ID
/// lists in Rust so SQLite avoids running `json_each` + `remote_folders` +
/// `outbox` subqueries per matched row. Falls back to the exact CTE predicate
/// whenever caps are exceeded or sources are quarantined.
fn resolve_role_predicates(
    tx: &Connection,
    readable_all: bool,
    need_sent: bool,
    need_drafts: bool,
    base_param_idx: usize,
) -> Result<ResolvedRoleFilters> {
    let sources_table = if readable_all {
        "sources"
    } else {
        "trusted_sources"
    };
    let mut helper_ctes: Vec<String> = Vec::new();
    let mut extra_params: Vec<Value> = Vec::new();

    let ctes_sent = || -> (String, String) {
        (
            "sent_folders AS MATERIALIZED (SELECT account_id,name FROM remote_folders WHERE EXISTS(SELECT 1 FROM json_each(data,'$.roles') WHERE value='sent'))".to_string(),
            format!(
                "(EXISTS(SELECT 1 FROM {sources_table} s JOIN sent_folders sf ON sf.account_id=s.account_id AND sf.name=s.folder WHERE s.mail_id=d.mail_id AND s.active=1) OR (d.source_folder='Sent' AND (NOT EXISTS(SELECT 1 FROM remote_folders f WHERE f.account_id=d.account_id AND f.name='Sent') OR EXISTS(SELECT 1 FROM {sources_table} s JOIN outbox o ON o.id=s.remote_id WHERE s.mail_id=d.mail_id AND s.folder='Sent' AND o.status='sent'))))"
            ),
        )
    };
    let ctes_draft = || -> (String, String) {
        (
            "draft_folders AS MATERIALIZED (SELECT account_id,name FROM remote_folders WHERE EXISTS(SELECT 1 FROM json_each(data,'$.roles') WHERE value='drafts'))".to_string(),
            format!(
                "(EXISTS(SELECT 1 FROM {sources_table} s JOIN draft_folders df ON df.account_id=s.account_id AND df.name=s.folder WHERE s.mail_id=d.mail_id AND s.active=1) OR (d.source_folder='Drafts' AND NOT EXISTS(SELECT 1 FROM remote_folders f WHERE f.account_id=d.account_id AND f.name='Drafts')))"
            ),
        )
    };

    if (!need_sent && !need_drafts) || !readable_all {
        let sent_sql = if need_sent {
            let (cte, pred) = ctes_sent();
            helper_ctes.push(cte);
            pred
        } else {
            "0".to_string()
        };
        let draft_sql = if need_drafts {
            let (cte, pred) = ctes_draft();
            helper_ctes.push(cte);
            pred
        } else {
            "0".to_string()
        };
        return Ok(ResolvedRoleFilters {
            helper_ctes,
            sent_sql,
            draft_sql,
            extra_params,
        });
    }

    let mut sent_pairs: Vec<(String, String)> = Vec::new();
    let mut draft_pairs: Vec<(String, String)> = Vec::new();
    let mut accounts_with_sent_row: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut accounts_with_draft_row: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT account_id,name,COALESCE(json_extract(data,'$.roles'),'[]') FROM remote_folders",
            )
            .map_err(err)?;
        let mut rows = stmt.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let acc: String = row.get(0).map_err(err)?;
            let name: String = row.get(1).map_err(err)?;
            let roles_json: String = row.get(2).map_err(err)?;
            if name == "Sent" {
                accounts_with_sent_row.insert(acc.clone());
            }
            if name == "Drafts" {
                accounts_with_draft_row.insert(acc.clone());
            }
            if let Ok(roles) = serde_json::from_str::<Vec<String>>(&roles_json) {
                if need_sent
                    && roles.iter().any(|r| r == "sent")
                    && !sent_pairs.iter().any(|p| p.0 == acc && p.1 == name)
                {
                    sent_pairs.push((acc.clone(), name.clone()));
                }
                if need_drafts
                    && roles.iter().any(|r| r == "drafts")
                    && !draft_pairs.iter().any(|p| p.0 == acc && p.1 == name)
                {
                    draft_pairs.push((acc, name));
                }
            }
        }
    }

    let accounts: Vec<String> = tx
        .prepare_cached("SELECT id FROM accounts")
        .map_err(err)?
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(err)?;

    let sent_sql = if !need_sent {
        "0".to_string()
    } else if sent_pairs.len() <= 64 {
        let mut outbox_sent_ids_opt = outbox_sent_mail_ids(tx, &accounts)?;
        let mut fallback_ids: Vec<String> = Vec::new();
        let mut overflow = outbox_sent_ids_opt.is_none();
        if !overflow {
            let outbox_len = outbox_sent_ids_opt.as_ref().map_or(0, Vec::len);
            let mut fstmt = tx
                .prepare_cached(
                    "SELECT mail_id FROM search_documents
                     WHERE account_id=?1 AND source_folder='Sent'
                     LIMIT 501",
                )
                .map_err(err)?;
            for acc in &accounts {
                if !accounts_with_sent_row.contains(acc) {
                    let ids: Vec<String> = fstmt
                        .query_map([acc], |r| r.get::<_, String>(0))
                        .map_err(err)?
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .map_err(err)?;
                    if fallback_ids.len() + ids.len() + outbox_len > 500 {
                        overflow = true;
                        break;
                    }
                    fallback_ids.extend(ids);
                }
            }
        }
        if overflow {
            let (cte, pred) = ctes_sent();
            helper_ctes.push(cte);
            pred
        } else {
            let mut id_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            if let Some(mut outbox_ids) = outbox_sent_ids_opt.take() {
                id_set.extend(outbox_ids.drain(..));
            }
            id_set.extend(fallback_ids.drain(..));
            let mut ors: Vec<String> = Vec::new();
            if !sent_pairs.is_empty() {
                let pairs_sql: Vec<String> = sent_pairs
                    .into_iter()
                    .map(|(acc, name)| {
                        let pa = push_param(&mut extra_params, base_param_idx, acc.into());
                        let pf = push_param(&mut extra_params, base_param_idx, name.into());
                        format!("(s.account_id={pa} AND s.folder={pf})")
                    })
                    .collect();
                ors.push(format!(
                    "EXISTS(SELECT 1 FROM sources s WHERE s.mail_id=d.mail_id AND s.account_id=d.account_id AND s.active=1 AND ({}))",
                    pairs_sql.join(" OR ")
                ));
            }
            if !id_set.is_empty() {
                let placeholders: Vec<String> = id_set
                    .into_iter()
                    .map(|id| push_param(&mut extra_params, base_param_idx, id.into()))
                    .collect();
                ors.push(format!("d.mail_id IN ({})", placeholders.join(",")));
            }
            if ors.is_empty() {
                "0".to_string()
            } else {
                format!("({})", ors.join(" OR "))
            }
        }
    } else {
        let (cte, pred) = ctes_sent();
        helper_ctes.push(cte);
        pred
    };

    let draft_sql = if !need_drafts {
        "0".to_string()
    } else if draft_pairs.len() <= 64 {
        let mut fallback_ids: Vec<String> = Vec::new();
        let mut overflow = false;
        let mut fstmt = tx
            .prepare_cached(
                "SELECT mail_id FROM search_documents
                 WHERE account_id=?1 AND source_folder='Drafts'
                 LIMIT 501",
            )
            .map_err(err)?;
        for acc in &accounts {
            if !accounts_with_draft_row.contains(acc) {
                let ids: Vec<String> = fstmt
                    .query_map([acc], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                if fallback_ids.len() + ids.len() > 500 {
                    overflow = true;
                    break;
                }
                fallback_ids.extend(ids);
            }
        }
        if overflow {
            let (cte, pred) = ctes_draft();
            helper_ctes.push(cte);
            pred
        } else {
            let id_set: std::collections::BTreeSet<String> = fallback_ids.into_iter().collect();
            let mut ors: Vec<String> = Vec::new();
            if !draft_pairs.is_empty() {
                let pairs_sql: Vec<String> = draft_pairs
                    .into_iter()
                    .map(|(acc, name)| {
                        let pa = push_param(&mut extra_params, base_param_idx, acc.into());
                        let pf = push_param(&mut extra_params, base_param_idx, name.into());
                        format!("(s.account_id={pa} AND s.folder={pf})")
                    })
                    .collect();
                ors.push(format!(
                    "EXISTS(SELECT 1 FROM sources s WHERE s.mail_id=d.mail_id AND s.account_id=d.account_id AND s.active=1 AND ({}))",
                    pairs_sql.join(" OR ")
                ));
            }
            if !id_set.is_empty() {
                let placeholders: Vec<String> = id_set
                    .into_iter()
                    .map(|id| push_param(&mut extra_params, base_param_idx, id.into()))
                    .collect();
                ors.push(format!("d.mail_id IN ({})", placeholders.join(",")));
            }
            if ors.is_empty() {
                "0".to_string()
            } else {
                format!("({})", ors.join(" OR "))
            }
        }
    } else {
        let (cte, pred) = ctes_draft();
        helper_ctes.push(cte);
        pred
    };

    Ok(ResolvedRoleFilters {
        helper_ctes,
        sent_sql,
        draft_sql,
        extra_params,
    })
}

fn append_scalar_filter_conds(
    q: &Query,
    readable_all: bool,
    sent_pred: &str,
    draft_pred: &str,
    skip_remote_folder_exists: bool,
    need_listing_join: bool,
    conds: &mut Vec<String>,
) {
    let sources_table = if readable_all {
        "sources"
    } else {
        "trusted_sources"
    };
    if !readable_all {
        conds.push(
            "(d.saved_locally=1 OR NOT EXISTS(SELECT 1 FROM sources rs JOIN folder_health rh ON rh.account_id=rs.account_id AND rh.folder=rs.folder WHERE rs.mail_id=d.mail_id AND rs.active=1) OR EXISTS(SELECT 1 FROM trusted_sources rt WHERE rt.mail_id=d.mail_id AND rt.active=1))".to_string(),
        );
    }
    conds.push("(?1='' OR d.account_id=?1)".to_string());
    conds.push("(?3='' OR d.local_folder=?3 COLLATE NOCASE OR EXISTS(SELECT 1 FROM mail_local_folders mf WHERE mf.mail_id=d.mail_id AND mf.folder=?3 COLLATE NOCASE))".to_string());
    conds.push(if q.view == "trash" {
        "d.trashed=1".to_string()
    } else {
        "d.trashed=0".to_string()
    });
    match q.view.as_str() {
        "unread" => conds.push(format!("d.is_read=0 AND NOT ({sent_pred} OR {draft_pred})")),
        "starred" => conds.push("d.starred=1".to_string()),
        "sent" => conds.push(sent_pred.to_string()),
        "local" => conds.push("d.saved_locally=1".to_string()),
        _ => {}
    }
    if q.unread_only && q.view != "unread" {
        conds.push(format!("d.is_read=0 AND NOT ({sent_pred} OR {draft_pred})"));
    }
    if q.starred_only && q.view != "starred" {
        conds.push("d.starred=1".to_string());
    }
    if q.attachments_only {
        conds.push("d.has_attachments=1".to_string());
    }
    if !skip_remote_folder_exists && !q.remote_folder.is_empty() {
        conds.push(format!(
            "EXISTS(SELECT 1 FROM {sources_table} s WHERE s.mail_id=d.mail_id AND s.account_id=d.account_id AND s.active=1 AND (s.folder=?9 OR (?13=1 AND ?14!='' AND substr(s.folder,1,length(?9||?14))=?9||?14)))"
        ));
    }
    if q.exclude_sent && q.view != "sent" && q.remote_folder.is_empty() {
        conds.push(format!("NOT ({sent_pred})"));
    }
    if need_listing_join {
        conds.push(
            "EXISTS(SELECT 1 FROM json_each(listing.data,'$.tags') WHERE value=?16 COLLATE NOCASE)".to_string(),
        );
    }
    if q.exclude_drafts {
        conds.push(format!("NOT ({draft_pred})"));
    }
    conds.push("(?11 IS NULL OR d.instant>=?11)".to_string());
    conds.push("(?12 IS NULL OR d.instant<?12)".to_string());
    // Keep unused bindings referenced cleanly so rusqlite parameter indices ?1..=?16 stay intact.
    conds.push("(?2 IS NOT NULL AND ?4 IS NOT NULL AND ?5 IS NOT NULL AND ?6 IS NOT NULL AND ?7 IS NOT NULL AND ?8 IS NOT NULL AND ?9 IS NOT NULL AND ?10 IS NOT NULL AND ?13 IS NOT NULL AND ?14 IS NOT NULL AND ?15 IS NOT NULL AND ?16 IS NOT NULL)".to_string());
}

fn role_needs(q: &Query) -> (bool, bool) {
    let need_sent = q.view == "sent"
        || q.view == "unread"
        || q.unread_only
        || (q.exclude_sent && q.remote_folder.is_empty());
    let need_drafts = q.view == "unread" || q.unread_only || q.exclude_drafts;
    (need_sent, need_drafts)
}

fn search_units_ex(
    tx: &Connection,
    request: &PageRequest,
    materialized: bool,
    readable_all: bool,
    has_unsafe_fts: bool,
    base_param_idx: usize,
) -> Result<(String, Vec<Value>)> {
    let q = &request.query;
    let indexed = search::phrase(&q.search).is_some();
    let col = search::field_column(&q.search_field);
    let exact_fts = indexed && col == "all_text" && search::fts_trigram_is_exact(&q.search);

    // Adaptive folder-first scoped search: when searching inside a single folder
    // with <= 25,000 messages, intersect folder members with FTS rowids instead
    // of scanning 358k FTS hits (e.g. "booking" / "winpax" drops 9x–27x).
    let folder_first_cap: i64 = 25_000;
    let use_folder_first = indexed
        && !has_unsafe_fts
        && readable_all
        && !q.remote_folder.is_empty()
        && !q.account_id.is_empty()
        && !q.remote_folder_tree
        && tx
            .query_row(
                "SELECT COUNT(*) FROM sources WHERE account_id=?1 AND folder=?2 AND active=1",
                params![&q.account_id, &q.remote_folder],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n <= folder_first_cap)
            .unwrap_or(false);

    // Drive directly off `search_fts` when indexed (avoiding double-scanning
    // `search_documents` via `IN (SELECT ...)` and avoiding `all_text LIKE`
    // when FTS5 trigram is mathematically exact).
    let (from_clause, mut conds, skip_remote_exists): (String, Vec<String>, bool) =
        if use_folder_first {
            let mut c = vec![
                "d.rowid IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?10)".to_string(),
            ];
            if !exact_fts {
                c.push(search::substring_match(&format!("d.{col}")));
            }
            (
                "FROM (SELECT DISTINCT s.mail_id AS mid FROM sources s WHERE s.account_id=?1 AND s.folder=?9 AND s.active=1) fm JOIN search_documents d ON d.mail_id=fm.mid".to_string(),
                c,
                true,
            )
        } else if indexed {
            if !has_unsafe_fts {
                let mut c = vec!["search_fts MATCH ?10".to_string()];
                if !exact_fts {
                    c.push(search::substring_match(&format!("d.{col}")));
                }
                (
                    "FROM search_fts f JOIN search_documents d ON d.rowid=f.rowid".to_string(),
                    c,
                    false,
                )
            } else {
                let mut c = Vec::new();
                if exact_fts {
                    c.push(format!(
                        "(d.fts_safe=1 OR {})",
                        search::substring_match("d.all_text")
                    ));
                } else {
                    c.push(search::substring_match(&format!("d.{col}")));
                }
                (
                    "FROM (SELECT rowid AS rid FROM search_fts WHERE search_fts MATCH ?10 UNION ALL SELECT rowid FROM search_documents WHERE fts_safe=0) cand JOIN search_documents d ON d.rowid=cand.rid".to_string(),
                    c,
                    false,
                )
            }
        } else {
            (
                "FROM search_documents d".to_string(),
                vec![
                    search::substring_match(&format!("d.{col}")),
                    "?10=''".to_string(),
                ],
                false,
            )
        };

    let need_listing_join = !q.tag.trim().is_empty();
    let listing_join = if need_listing_join {
        " JOIN message_listing listing ON listing.id=d.mail_id"
    } else {
        ""
    };

    let (need_sent, need_drafts) = role_needs(q);
    let role_filters =
        resolve_role_predicates(tx, readable_all, need_sent, need_drafts, base_param_idx)?;
    append_scalar_filter_conds(
        q,
        readable_all,
        &role_filters.sent_sql,
        &role_filters.draft_sql,
        skip_remote_exists,
        need_listing_join,
        &mut conds,
    );

    let where_sql = conds.join(" AND ");
    let prefix = if role_filters.helper_ctes.is_empty() {
        String::from("WITH ")
    } else {
        format!("WITH {}, ", role_filters.helper_ctes.join(", "))
    };
    let mat = if materialized { "MATERIALIZED " } else { "" };

    let sql = if q.list_mode == ListMode::Messages {
        format!(
            "{prefix}units AS {mat}(SELECT d.mail_id AS id,d.instant,d.is_read,d.starred,d.has_attachments,'' AS root,1 AS count {from_clause}{listing_join} WHERE {where_sql})"
        )
    } else {
        format!(
            "{prefix}eligible AS MATERIALIZED (SELECT d.mail_id AS id,d.instant,d.is_read,d.starred,d.has_attachments,d.trashed,cm.root {from_clause}{listing_join} JOIN conversation_members cm ON cm.mail_id=d.mail_id WHERE {where_sql}),
        grouped AS (SELECT root,MIN(is_read) AS is_read,MAX(starred) AS starred,MAX(has_attachments) AS has_attachments FROM eligible GROUP BY root),
        ranked AS (SELECT id,instant,root,trashed,ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC,id ASC) AS n FROM eligible),
        units AS {mat}(SELECT r.id,r.instant,g.is_read,g.starred,g.has_attachments,r.root,c.count FROM ranked r JOIN grouped g ON g.root=r.root JOIN conversation_counts c ON c.root=r.root AND c.trashed=r.trashed WHERE n=1)"
        )
    };
    Ok((sql, role_filters.extra_params))
}
fn units_ex(request: &PageRequest, materialized: bool, readable_all: bool) -> String {
    let indexed = search::phrase(&request.query.search).is_some();
    let draft_guard = if request.query.exclude_drafts {
        format!(" AND NOT ({})", search::draft_mail_predicate("listing"))
    } else {
        String::new()
    };
    let where_sql = format!("{}{}", filtered_where_ex(indexed, readable_all), draft_guard);
    let materialized = if materialized { "MATERIALIZED " } else { "" };
    if request.query.list_mode == ListMode::Messages {
        return format!("WITH units AS {materialized}(SELECT listing.id,d.instant,d.is_read,d.starred,d.has_attachments,'' AS root,1 AS count FROM search_documents d JOIN message_listing listing ON listing.id=d.mail_id WHERE {where_sql})");
    }
    // 全量分组后按游标分页；固定候选上限会截断历史与总数。
    format!("WITH eligible AS MATERIALIZED (SELECT listing.id,d.instant,d.is_read,d.starred,d.has_attachments,d.trashed,cm.root FROM search_documents d JOIN message_listing listing ON listing.id=d.mail_id JOIN conversation_members cm ON cm.mail_id=listing.id WHERE {}),
        grouped AS (SELECT root,MIN(is_read) AS is_read,MAX(starred) AS starred,MAX(has_attachments) AS has_attachments FROM eligible GROUP BY root),
        ranked AS (SELECT id,instant,root,trashed,ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC,id ASC) AS n FROM eligible),
        units AS {materialized}(SELECT r.id,r.instant,g.is_read,g.starred,g.has_attachments,r.root,c.count FROM ranked r JOIN grouped g ON g.root=r.root JOIN conversation_counts c ON c.root=r.root AND c.trashed=r.trashed WHERE n=1)",where_sql)
}
/// One conversation representative: the newest *eligible* mail of its root.
pub(crate) struct ConvRow {
    pub(crate) id: String,
    pub(crate) instant: Option<f64>,
    pub(crate) root: String,
}
/// Rolled-up per-conversation flags plus the materialized member count.
struct ConvAgg {
    is_read: i64,
    starred: i64,
    has_attachments: i64,
    count: i64,
}
/// `conversation_counts` is the materialized per-root total; the legacy CTE
/// inner-joins it, so a root without a row is not a unit. Mirror that here so the
/// fast path returns exactly the same set.
const CONV_COUNT_EXISTS: &str =
    "EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm.root AND cc.trashed=d.trashed)";
fn conv_where(readable_all: bool) -> String {
    filtered_where_ex(false, readable_all)
}
/// Stream newest-first candidates off the `search_time` index. `?17` toggles the
/// keyset, `?18/?19` are the previous page's (instant,id). NULL instants sort last
/// in both the ORDER BY and the keyset, matching the legacy `instant DESC` order.
fn conv_scan_sql(readable_all: bool) -> String {
    let where_sql = conv_where(readable_all);
    format!(
        "SELECT d.mail_id,d.instant,cm.root FROM search_documents d \
         JOIN message_listing listing ON listing.id=d.mail_id \
         JOIN conversation_members cm ON cm.mail_id=d.mail_id \
         WHERE {where_sql} AND {CONV_COUNT_EXISTS} \
         AND (?17=0 OR CASE WHEN ?18 IS NULL THEN d.instant IS NULL AND d.mail_id>?19 \
              ELSE d.instant<?18 OR d.instant IS NULL OR (d.instant=?18 AND d.mail_id>?19) END) \
         ORDER BY d.instant DESC,d.mail_id ASC"
    )
}
/// `(instant DESC, id ASC)` "sorts strictly before" test, evaluated under the
/// second alias set. Used only when resuming: an older member of a root whose
/// newest eligible mail is already on an earlier page must not be re-emitted.
fn conv_before_exists_sql(readable_all: bool) -> String {
    let where2 = filtered_where_alias(false, readable_all, "d2", "listing2");
    format!(
        "SELECT 1 FROM conversation_members cm2 JOIN search_documents d2 ON d2.mail_id=cm2.mail_id \
         JOIN message_listing listing2 ON listing2.id=d2.mail_id \
         WHERE cm2.root=?17 \
         AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm2.root AND cc.trashed=d2.trashed) \
         AND {where2} \
         AND (CASE WHEN ?18 IS NULL THEN d2.instant IS NOT NULL OR (d2.instant IS NULL AND d2.mail_id<?19) \
              ELSE d2.instant>?18 OR (d2.instant=?18 AND d2.mail_id<?19) END) LIMIT 1"
    )
}
fn conv_flags_sql(readable_all: bool, placeholders: usize) -> String {
    let where3 = filtered_where_alias(false, readable_all, "d3", "listing3");
    let in_list = (0..placeholders)
        .map(|i| format!("?{}", 17 + i))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "SELECT cm3.root,MIN(d3.is_read),MAX(d3.starred),MAX(d3.has_attachments) \
         FROM conversation_members cm3 JOIN search_documents d3 ON d3.mail_id=cm3.mail_id \
         JOIN message_listing listing3 ON listing3.id=d3.mail_id \
         WHERE cm3.root IN ({in_list}) \
         AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm3.root AND cc.trashed=d3.trashed) \
         AND {where3} GROUP BY cm3.root"
    )
}
/// Index-driven representative enumeration. Stops as soon as `size+1` distinct
/// conversation roots are found (the extra one signals `more`); there is no fixed
/// candidate cap. Filtering is identical to the legacy path, so "newest eligible
/// mail of the root" is the same mail in both.
fn conv_fast_reps(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    cursor: Option<&Cursor>,
    size: usize,
) -> Result<Vec<ConvRow>> {
    let resume = cursor.is_some();
    let mut values = bindings(request, from, before, false);
    values.push((resume as i64).into());
    values.push(cursor.and_then(|c| c.instant).into());
    values.push(cursor.map(|c| c.id.clone()).unwrap_or_default().into());
    let mut stmt = tx.prepare(&conv_scan_sql(readable_all)).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(values.iter())).map_err(err)?;
    let mut exists = if resume {
        Some(
            tx.prepare(&conv_before_exists_sql(readable_all))
                .map_err(err)?,
        )
    } else {
        None
    };
    let mut reps: Vec<ConvRow> = Vec::with_capacity(size + 1);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    // `decided[root]` = "this root has a newer eligible mail before the cursor".
    // Computed once per root per page; a root already emitted is short-circuited by
    // `seen`, so older members can never be re-emitted.
    let mut decided: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    while let Some(row) = rows.next().map_err(err)? {
        let id: String = row.get(0).map_err(err)?;
        let instant: Option<f64> = row.get(1).map_err(err)?;
        let root: String = row.get(2).map_err(err)?;
        if seen.contains(&root) {
            continue;
        }
        if resume {
            let better = match decided.get(&root).copied() {
                Some(v) => v,
                None => {
                    let mut ev = bindings(request, from, before, false);
                    ev.push(root.clone().into());
                    ev.push(instant.into());
                    ev.push(id.clone().into());
                    let better = exists
                        .as_mut()
                        .expect("resume prepares exists")
                        .query_row(params_from_iter(ev.iter()), |_| Ok(()))
                        .optional()
                        .map_err(err)?
                        .is_some();
                    decided.insert(root.clone(), better);
                    better
                }
            };
            if better {
                // Newest eligible mail of this root is on an earlier page.
                continue;
            }
        }
        // First page: first eligible mail of a root is its newest by scan order.
        seen.insert(root.clone());
        reps.push(ConvRow { id, instant, root });
        if reps.len() >= size + 1 {
            break;
        }
    }
    Ok(reps)
}
/// 文件夹范围（无搜索、无附加筛选、无隔离源）的候选枚举开关。
///
/// 通用路径从全库最新一封往下扫，直到凑满一页对话；老归档夹（例如整夹
/// 邮件都很旧）要扫穿几十万行才凑够 200 个对话，实测 8–30 秒。这里给出
/// 文件夹专用路径的适用条件，条件不满足就退回通用路径（语义不变）。
fn folder_scan_scope(request: &PageRequest, readable_all: bool) -> Option<(String, i64)> {
    let q = &request.query;
    if !readable_all || q.list_mode != ListMode::Conversations {
        return None;
    }
    if !q.search.trim().is_empty() || !q.folder.trim().is_empty() {
        return None;
    }
    if q.remote_folder.trim().is_empty() || q.remote_folder_tree {
        return None;
    }
    if q.account_id.trim().is_empty()
        || !q.tag.trim().is_empty()
        || q.unread_only
        || q.starred_only
        || q.attachments_only
    {
        return None;
    }
    match q.view.as_str() {
        // "remote" 就是侧栏点服务器文件夹时的视图名；trashed 只由 "trash" 决定。
        "all" | "remote" => Some((q.remote_folder.clone(), 0)),
        "trash" => Some((q.remote_folder.clone(), 1)),
        _ => None,
    }
}
/// `ORDER BY instant DESC, mail_id ASC`：NULL 时间排最后，同刻按 id 升序。
fn conv_orders_before(a: &ConvRow, b: &ConvRow) -> bool {
    match (a.instant, b.instant) {
        (Some(x), Some(y)) => {
            if x > y {
                true
            } else if x < y {
                false
            } else {
                a.id < b.id
            }
        }
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => a.id < b.id,
    }
}
/// 键集过滤的 SQL 片段：?4 开关键集，?5/?6 是上一页的 (instant,id)。
#[allow(dead_code)]
const FOLDER_KEYSET: &str =
    "AND (?4=0 OR CASE WHEN ?5 IS NULL THEN d.instant IS NULL AND d.mail_id>?6 \
     ELSE d.instant<?5 OR d.instant IS NULL OR (d.instant=?5 AND d.mail_id>?6) END)";
/// 主来源扫描：走 search_acc_folder_time 索引，按文件夹内的时间倒序流出候选。
/// 调用方 `folder_scan_scope` 已保证 `folder_health` 为空，直连 `sources` 省去逐行视图展开。
const FOLDER_PRIMARY_SQL: &str = "SELECT d.mail_id,d.instant,cm.root \
     FROM search_documents d JOIN conversation_members cm ON cm.mail_id=d.mail_id \
     WHERE d.account_id=?1 AND d.source_folder=?2 AND d.trashed=?3 \
     AND (?7 IS NULL OR d.instant>=?7) AND (?8 IS NULL OR d.instant<?8) \
     AND EXISTS(SELECT 1 FROM sources ts WHERE ts.mail_id=d.mail_id \
         AND ts.account_id=d.account_id AND ts.active=1 AND ts.folder=?2) \
     AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm.root AND cc.trashed=d.trashed) \
     AND (?4=0 OR CASE WHEN ?5 IS NULL THEN d.instant IS NULL AND d.mail_id>?6 \
       ELSE d.instant<?5 OR d.instant IS NULL OR (d.instant=?5 AND d.mail_id>?6) END) \
     ORDER BY d.instant DESC,d.mail_id ASC";
/// 同一封邮件可能同时存在于多个服务器文件夹，而 search_documents 只记一个
/// 主来源。这里补上「主来源不是本夹、但在本夹有活跃来源」的邮件，保证不漏。
/// `sources` 的复合主键是 (account_id,folder,remote_id)，必须显式指定索引，
/// 否则规划器会改用 (active) 索引全表扫 36 万行（实测 3.3 秒）。
/// 这个集合会按修订号缓存，所以不能把游标条件写进 SQL：缓存的是整个文件夹的
/// 次级候选，游标过滤在 Rust 侧做（否则第二页会命中首屏缓存、翻不动）。
/// 「主来源在别处、本夹有活跃来源」的跨夹邮件。先用 (account,folder,active,mail_id)
/// 覆盖索引把本夹 sources 与「主来源=本夹」的集合做成纯索引差集，再只对差集
/// （实测一个 18 万封的夹只有 35 封）回表取 instant/root：老写法对 18 万行逐行
/// 回表查 search_documents/conversation_members，冷缓存要 13.7 秒。
const FOLDER_SECONDARY_SQL: &str = "SELECT d.mail_id,d.instant,cm.root \
     FROM (SELECT s.mail_id AS mid FROM sources s \
             WHERE s.account_id=?1 AND s.folder=?2 AND s.active=1 \
           EXCEPT \
           SELECT d0.mail_id FROM search_documents d0 WHERE d0.account_id=?1 AND d0.source_folder=?2) cand \
     JOIN search_documents d ON d.mail_id=cand.mid \
     JOIN conversation_members cm ON cm.mail_id=cand.mid \
     WHERE d.trashed=?3 \
     AND (?4 IS NULL OR d.instant>=?4) AND (?5 IS NULL OR d.instant<?5) \
     AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm.root AND cc.trashed=d.trashed)";
/// 基于 `folder_secondary_sources` 小表的 O(跨夹数) 路径：用 EXISTS 校验活跃来源保证每个 mail_id 至多输出一次。
const FOLDER_SECONDARY_FAST_SQL: &str = "SELECT d.mail_id,d.instant,cm.root \
     FROM folder_secondary_sources fss \
     JOIN search_documents d ON d.mail_id=fss.mail_id \
     JOIN conversation_members cm ON cm.mail_id=fss.mail_id \
     WHERE fss.account_id=?1 AND fss.folder=?2 \
       AND d.account_id=?1 AND d.source_folder!=?2 AND d.trashed=?3 \
       AND (?4 IS NULL OR d.instant>=?4) AND (?5 IS NULL OR d.instant<?5) \
       AND EXISTS(SELECT 1 FROM sources s WHERE s.account_id=fss.account_id AND s.folder=fss.folder AND s.mail_id=fss.mail_id AND s.active=1) \
       AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm.root AND cc.trashed=d.trashed)";
/// 全局 `all` 视图无搜索/筛选时尝试走 `search_listing_meta` 覆盖索引快路径，跳过逐行 `message_listing` 与 `json_each`。
fn try_simple_global_conv_flags(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    roots: &[String],
) -> Result<Option<std::collections::HashMap<String, ConvAgg>>> {
    let q = &request.query;
    if !readable_all
        || q.view != "all"
        || !q.search.trim().is_empty()
        || !q.folder.is_empty()
        || !q.remote_folder.is_empty()
        || !q.tag.is_empty()
        || q.unread_only
        || q.starred_only
        || q.attachments_only
    {
        return Ok(None);
    }
    let in_list = (0..roots.len())
        .map(|i| format!("?{}", 5 + i))
        .collect::<Vec<_>>()
        .join(",");
    let mut values: Vec<Value> = vec![
        q.account_id.clone().into(),
        from.into(),
        before.into(),
    ];
    let sent_clause = if !q.exclude_sent {
        values.insert(1, Value::Null);
        String::new()
    } else {
        // outbox 里 status='sent' 通常只有几条到几十条；通过主键查找对应的 mail_id
        // 做 NOT IN 排除，避免因有少量已发送记录就整段退回 3.8 秒慢路径或全扫 sources。
        let all_accounts: Vec<String> = tx
            .prepare_cached("SELECT id FROM accounts")
            .map_err(err)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let Some(outbox_sent_ids) = outbox_sent_mail_ids(tx, &all_accounts)? else {
            return Ok(None);
        };
        let mut stmt = tx
            .prepare(
                "SELECT account_id,name,COALESCE(json_extract(data,'$.roles'),'[]') FROM remote_folders",
            )
            .map_err(err)?;
        let mut sent_pairs: Vec<(String, String)> = Vec::new();
        let mut accounts_with_sent_row: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut rows = stmt.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let acc: String = row.get(0).map_err(err)?;
            let name: String = row.get(1).map_err(err)?;
            let roles: String = row.get(2).map_err(err)?;
            if name == "Sent" {
                accounts_with_sent_row.insert(acc.clone());
            }
            let is_sent = serde_json::from_str::<Vec<String>>(&roles)
                .map(|r| r.iter().any(|x| x == "sent"))
                .unwrap_or(false);
            if is_sent && !sent_pairs.iter().any(|p| p.0 == acc && p.1 == name) {
                sent_pairs.push((acc, name));
            }
        }
        // 对于 remote_folders 中没有 'Sent' 记录的账号，通过 search_acc_folder_time 索引
        // 预先查出 source_folder='Sent' 的少量 mail_id（实库仅 9 封，<0.1ms），避免在主查询里
        // 引用 d3.source_folder 导致 SQLite 放弃 search_listing_meta 覆盖索引去回表扫 15,533 行。
        let mut excluded_sent_ids: std::collections::HashSet<String> =
            outbox_sent_ids.into_iter().collect();
        let mut fallback_accounts: Vec<String> = Vec::new();
        if let Ok(mut astmt) = tx.prepare("SELECT id FROM accounts") {
            if let Ok(arows) = astmt.query_map([], |r| r.get::<_, String>(0)) {
                for acc in arows.flatten() {
                    if !accounts_with_sent_row.contains(&acc) {
                        fallback_accounts.push(acc);
                    }
                }
            }
        }
        let mut fallback_clauses: Vec<String> = Vec::new();
        if !fallback_accounts.is_empty() {
            let mut overflowed = false;
            let mut fstmt = tx
                .prepare(
                    "SELECT mail_id FROM search_documents
                     WHERE account_id=?1 AND source_folder='Sent'
                     LIMIT 501",
                )
                .map_err(err)?;
            for acc in &fallback_accounts {
                let ids: Vec<String> = fstmt
                    .query_map([acc], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                if excluded_sent_ids.len() + ids.len() > 500 {
                    overflowed = true;
                    break;
                }
                excluded_sent_ids.extend(ids);
            }
            if overflowed {
                // 极罕见：无 Sent 远端夹但本地有 >500 封 source_folder='Sent' 时退回按列判定。
                for acc in fallback_accounts {
                    fallback_clauses.push(acc);
                }
            }
        }
        let mut clauses: Vec<String> = Vec::new();
        let base_idx = 5 + roots.len();
        let mut extra_params: Vec<Value> = Vec::new();
        for (acc, name) in sent_pairs {
            let ai = base_idx + extra_params.len();
            extra_params.push(acc.into());
            let fi = base_idx + extra_params.len();
            extra_params.push(name.into());
            clauses.push(format!("(s.account_id=?{ai} AND s.folder=?{fi})"));
        }
        let mut fallback_sql_clauses: Vec<String> = Vec::new();
        for acc in fallback_clauses {
            let ai = base_idx + extra_params.len();
            extra_params.push(acc.into());
            fallback_sql_clauses.push(format!("(d3.account_id=?{ai} AND d3.source_folder='Sent')"));
        }
        let mut excluded_list: Vec<String> = excluded_sent_ids.into_iter().collect();
        excluded_list.sort();
        let mut outbox_placeholders: Vec<String> = Vec::new();
        for mid in excluded_list {
            let pi = base_idx + extra_params.len();
            extra_params.push(mid.into());
            outbox_placeholders.push(format!("?{pi}"));
        }
        values.insert(1, Value::Null);
        let mut parts: Vec<String> = Vec::new();
        if !clauses.is_empty() {
            parts.push(format!(
                "NOT EXISTS(SELECT 1 FROM sources s WHERE s.mail_id=d3.mail_id AND s.account_id=d3.account_id AND s.active=1 AND ({}))",
                clauses.join(" OR ")
            ));
        }
        if !fallback_sql_clauses.is_empty() {
            parts.push(format!("NOT ({})", fallback_sql_clauses.join(" OR ")));
        }
        if !outbox_placeholders.is_empty() {
            parts.push(format!(
                "d3.mail_id NOT IN ({})",
                outbox_placeholders.join(",")
            ));
        }
        let clause = if parts.is_empty() {
            String::new()
        } else {
            format!(" AND {}", parts.join(" AND "))
        };
        values.extend(roots.iter().cloned().map(Value::from));
        values.extend(extra_params);
        let sql = format!(
            "SELECT cm3.root,MIN(d3.is_read),MAX(d3.starred),MAX(d3.has_attachments) \
             FROM conversation_members cm3 CROSS JOIN search_documents d3 ON d3.mail_id=cm3.mail_id \
             WHERE (?1='' OR d3.account_id=?1) AND d3.trashed=0 AND cm3.root IN ({in_list}) \
             AND (?3 IS NULL OR d3.instant>=?3) AND (?4 IS NULL OR d3.instant<?4) \
             AND (?2 IS NULL OR 1=1){clause} \
             AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm3.root AND cc.trashed=d3.trashed) \
             GROUP BY cm3.root"
        );
        let mut out: std::collections::HashMap<String, ConvAgg> = std::collections::HashMap::new();
        let mut stmt = tx.prepare(&sql).map_err(err)?;
        let mut rows = stmt.query(params_from_iter(values.iter())).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let root: String = row.get(0).map_err(err)?;
            out.insert(
                root,
                ConvAgg {
                    is_read: row.get(1).map_err(err)?,
                    starred: row.get(2).map_err(err)?,
                    has_attachments: row.get(3).map_err(err)?,
                    count: 0,
                },
            );
        }
        return Ok(Some(out));
    };
    values.extend(roots.iter().cloned().map(Value::from));
    let sql = format!(
        "SELECT cm3.root,MIN(d3.is_read),MAX(d3.starred),MAX(d3.has_attachments) \
         FROM conversation_members cm3 CROSS JOIN search_documents d3 ON d3.mail_id=cm3.mail_id \
         WHERE (?1='' OR d3.account_id=?1) AND d3.trashed=0 AND cm3.root IN ({in_list}) \
         AND (?3 IS NULL OR d3.instant>=?3) AND (?4 IS NULL OR d3.instant<?4) \
         AND (?2 IS NULL OR 1=1){sent_clause} \
         AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm3.root AND cc.trashed=d3.trashed) \
         GROUP BY cm3.root"
    );
    let mut out: std::collections::HashMap<String, ConvAgg> = std::collections::HashMap::new();
    let mut stmt = tx.prepare(&sql).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(values.iter())).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let root: String = row.get(0).map_err(err)?;
        out.insert(
            root,
            ConvAgg {
                is_read: row.get(1).map_err(err)?,
                starred: row.get(2).map_err(err)?,
                has_attachments: row.get(3).map_err(err)?,
                count: 0,
            },
        );
    }
    Ok(Some(out))
}
/// One batch query for the whole-root flags, one for the materialized member
/// counts. Both stay keyed to the exact eligible set the representative scan saw.
fn conv_aggregate(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    roots: &[String],
    trashed: i64,
) -> Result<std::collections::HashMap<String, ConvAgg>> {
    if roots.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut out: std::collections::HashMap<String, ConvAgg> =
        if let Some(fast) = try_simple_global_conv_flags(tx, request, from, before, readable_all, roots)? {
            fast
        } else if readable_all && request.query.tag.trim().is_empty() && request.query.search.trim().is_empty() {
            let q = &request.query;
            let (need_sent, need_drafts) = role_needs(q);
            let mut values = bindings(request, from, before, false);
            let role_filters = resolve_role_predicates(tx, readable_all, need_sent, need_drafts, 17)?;
            values.extend(role_filters.extra_params);
            let in_list = (0..roots.len())
                .map(|i| format!("?{}", values.len() + i + 1))
                .collect::<Vec<_>>()
                .join(",");
            values.extend(roots.iter().cloned().map(Value::from));
            let mut conds = vec![format!("cm3.root IN ({in_list})")];
            append_scalar_filter_conds(
                q,
                readable_all,
                &role_filters.sent_sql,
                &role_filters.draft_sql,
                false,
                false,
                &mut conds,
            );
            let prefix = if role_filters.helper_ctes.is_empty() {
                String::new()
            } else {
                format!("WITH {} ", role_filters.helper_ctes.join(", "))
            };
            let sql = format!(
                "{prefix}SELECT cm3.root,MIN(d.is_read),MAX(d.starred),MAX(d.has_attachments)
                 FROM conversation_members cm3
                 CROSS JOIN search_documents d ON d.mail_id=cm3.mail_id
                 WHERE {} AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm3.root AND cc.trashed=d.trashed)
                 GROUP BY cm3.root",
                conds.join(" AND ")
            );
            let mut map: std::collections::HashMap<String, ConvAgg> =
                std::collections::HashMap::new();
            let mut flags = tx.prepare(&sql).map_err(err)?;
            let mut rows = flags.query(params_from_iter(values.iter())).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                let root: String = row.get(0).map_err(err)?;
                map.insert(
                    root,
                    ConvAgg {
                        is_read: row.get(1).map_err(err)?,
                        starred: row.get(2).map_err(err)?,
                        has_attachments: row.get(3).map_err(err)?,
                        count: 0,
                    },
                );
            }
            map
        } else {
            let mut map: std::collections::HashMap<String, ConvAgg> =
                std::collections::HashMap::new();
            let mut values = bindings(request, from, before, false);
            values.extend(roots.iter().cloned().map(Value::from));
            let mut flags = tx
                .prepare(&conv_flags_sql(readable_all, roots.len()))
                .map_err(err)?;
            let mut rows = flags.query(params_from_iter(values.iter())).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                let root: String = row.get(0).map_err(err)?;
                map.insert(
                    root,
                    ConvAgg {
                        is_read: row.get(1).map_err(err)?,
                        starred: row.get(2).map_err(err)?,
                        has_attachments: row.get(3).map_err(err)?,
                        count: 0,
                    },
                );
            }
            map
        };
    let mut counts_values: Vec<Value> = vec![trashed.into()];
    counts_values.extend(roots.iter().cloned().map(Value::from));
    let in_list = (0..roots.len())
        .map(|i| format!("?{}", 2 + i))
        .collect::<Vec<_>>()
        .join(",");
    let mut counts = tx
        .prepare(&format!(
            "SELECT root,count FROM conversation_counts WHERE trashed=?1 AND root IN ({in_list})"
        ))
        .map_err(err)?;
    let mut crows = counts
        .query(params_from_iter(counts_values.iter()))
        .map_err(err)?;
    while let Some(row) = crows.next().map_err(err)? {
        let root: String = row.get(0).map_err(err)?;
        let count: i64 = row.get(1).map_err(err)?;
        out.entry(root)
            .or_insert(ConvAgg {
                is_read: 1,
                starred: 0,
                has_attachments: 0,
                count: 0,
            })
            .count = count;
    }
    Ok(out)
}
/// 文件夹专用路径的整段标记：条件只有「账号 + 本夹 + trash + 时间范围」，
/// 全部走标量列与索引，不像通用版那样逐行 `json_extract` 解析邮件 JSON。
fn folder_conv_aggregate(
    tx: &Connection,
    account: &str,
    folder: &str,
    trashed: i64,
    from: Option<f64>,
    before: Option<f64>,
    roots: &[String],
) -> Result<std::collections::HashMap<String, ConvAgg>> {
    let mut out: std::collections::HashMap<String, ConvAgg> = std::collections::HashMap::new();
    if roots.is_empty() {
        return Ok(out);
    }
    let in_list = (0..roots.len())
        .map(|i| format!("?{}", 6 + i))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT cm3.root,MIN(d3.is_read),MAX(d3.starred),MAX(d3.has_attachments) \
         FROM conversation_members cm3 CROSS JOIN search_documents d3 ON d3.mail_id=cm3.mail_id \
         WHERE d3.account_id=?1 AND d3.trashed=?2 AND cm3.root IN ({in_list}) \
         AND (?4 IS NULL OR d3.instant>=?4) AND (?5 IS NULL OR d3.instant<?5) \
         AND EXISTS(SELECT 1 FROM sources ts WHERE ts.mail_id=d3.mail_id \
             AND ts.account_id=d3.account_id AND ts.active=1 AND ts.folder=?3) \
         GROUP BY cm3.root"
    );
    let mut values: Vec<Value> = vec![
        account.to_string().into(),
        trashed.into(),
        folder.to_string().into(),
        from.into(),
        before.into(),
    ];
    values.extend(roots.iter().cloned().map(Value::from));
    let mut stmt = tx.prepare(&sql).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(values.iter())).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let root: String = row.get(0).map_err(err)?;
        out.insert(
            root,
            ConvAgg {
                is_read: row.get(1).map_err(err)?,
                starred: row.get(2).map_err(err)?,
                has_attachments: row.get(3).map_err(err)?,
                count: 0,
            },
        );
    }
    let mut counts_values: Vec<Value> = vec![trashed.into()];
    counts_values.extend(roots.iter().cloned().map(Value::from));
    let counts_in = (0..roots.len())
        .map(|i| format!("?{}", 2 + i))
        .collect::<Vec<_>>()
        .join(",");
    let mut counts = tx
        .prepare(&format!(
            "SELECT root,count FROM conversation_counts WHERE trashed=?1 AND root IN ({counts_in})"
        ))
        .map_err(err)?;
    let mut crows = counts
        .query(params_from_iter(counts_values.iter()))
        .map_err(err)?;
    while let Some(row) = crows.next().map_err(err)? {
        let root: String = row.get(0).map_err(err)?;
        let count: i64 = row.get(1).map_err(err)?;
        out.entry(root)
            .or_insert(ConvAgg {
                is_read: 1,
                starred: 0,
                has_attachments: 0,
                count: 0,
            })
            .count = count;
    }
    Ok(out)
}
/// 文件夹范围的对话总数：主来源计数直接读 `conversation_folder_index`
/// （索引计数，18 万封的夹也只要几十毫秒），再补上「主来源在别处、但在本夹
/// 有活跃来源」的跨夹对话。跨夹集合本身很小（实测一个夹 35–80 封），
/// 但它要扫一遍本夹的 sources，所以放在后台预热，不挡首屏。
fn folder_conv_total(
    tx: &Connection,
    account: &str,
    folder: &str,
    trashed: i64,
    from: Option<f64>,
    before: Option<f64>,
    use_fast_secondary: bool,
) -> Result<u64> {
    if from.is_some() || before.is_some() || trashed != 0 {
        // 时间范围/回收站：退回按本夹成员精确计数（少见，保持语义）。
        let params: Vec<Value> = vec![
            account.to_string().into(),
            folder.to_string().into(),
            trashed.into(),
            from.into(),
            before.into(),
        ];
        let sql = "SELECT COUNT(DISTINCT cm.root) FROM search_documents d \
             CROSS JOIN conversation_members cm ON cm.mail_id=d.mail_id \
             WHERE d.account_id=?1 AND d.source_folder=?2 AND d.trashed=?3 \
             AND (?4 IS NULL OR d.instant>=?4) AND (?5 IS NULL OR d.instant<?5) \
             AND EXISTS(SELECT 1 FROM sources ts WHERE ts.mail_id=d.mail_id \
                 AND ts.account_id=d.account_id AND ts.active=1 AND ts.folder=?2) \
             AND EXISTS(SELECT 1 FROM conversation_counts cc WHERE cc.root=cm.root AND cc.trashed=d.trashed)";
        let primary: i64 = tx
            .query_row(sql, params_from_iter(params.iter()), |r| r.get(0))
            .map_err(err)?;
        return Ok(primary.max(0) as u64);
    }
    let primary: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM conversation_folder_index WHERE account_id=?1 AND source_folder=?2",
            params![account, folder],
            |r| r.get(0),
        )
        .map_err(err)?;
    folder_conv_total_with_primary(tx, account, folder, primary.max(0) as u64, use_fast_secondary)
}
fn folder_conv_total_with_primary(
    tx: &Connection,
    account: &str,
    folder: &str,
    primary: u64,
    use_fast_secondary: bool,
) -> Result<u64> {
    let sec_sql = if use_fast_secondary {
        FOLDER_SECONDARY_FAST_SQL
    } else {
        FOLDER_SECONDARY_SQL
    };
    let mut secondary = tx.prepare(sec_sql).map_err(err)?;
    let params: Vec<Value> = vec![
        account.to_string().into(),
        folder.to_string().into(),
        0.into(),
        Value::Null,
        Value::Null,
    ];
    let mut rows = secondary
        .query(params_from_iter(params.iter()))
        .map_err(err)?;
    let mut extra: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut known = tx.prepare(
        "SELECT 1 FROM conversation_folder_index WHERE root=?1 AND account_id=?2 AND source_folder=?3",
    ).map_err(err)?;
    while let Some(row) = rows.next().map_err(err)? {
        let root: String = row.get(2).map_err(err)?;
        if extra.contains(&root) {
            continue;
        }
        let in_primary = known
            .query_row(params![root, account, folder], |_| Ok(()))
            .optional()
            .map_err(err)?
            .is_some();
        if !in_primary {
            extra.insert(root);
        }
    }
    Ok(primary + extra.len() as u64)
}
/// Exact count of distinct eligible conversation roots. Used only for small
/// libraries where the scan is instant, and by the background warmer for big ones.
fn is_selective_filter_scope(q: &Query, readable_all: bool) -> bool {
    readable_all
        && q.search.trim().is_empty()
        && q.tag.trim().is_empty()
        && (q.unread_only
            || q.view == "unread"
            || q.starred_only
            || q.view == "starred"
            || q.view == "trash"
            || q.view == "local"
            || q.view == "sent")
}

/// Fast concrete-predicate path for selective filtered views (`unread`,
/// `starred`, `trash`, `local`, `sent`). Emits bare `d.is_read=0 AND d.trashed=0`
/// etc. so SQLite hits partial indexes (`search_unread_active`,
/// `search_starred_active`, `search_trashed_time`, `search_local_time`) instead
/// of scanning all 358k rows with `CASE ?4 WHEN ...`. When `cursor` is `None`
/// and candidate count <= 20,000, computes exact total inline in the same pass.
#[allow(clippy::too_many_arguments)]
fn conv_filtered_reps_and_total(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    cursor: Option<&Cursor>,
    size: usize,
    unread_index_ready: bool,
) -> Result<(Vec<ConvRow>, Option<u64>)> {
    let q = &request.query;
    let resume = cursor.is_some();
    let (need_sent, need_drafts) = role_needs(q);
    let mut values = bindings(request, from, before, false);
    let role_filters = resolve_role_predicates(tx, readable_all, need_sent, need_drafts, 17)?;
    values.extend(role_filters.extra_params);
    let mut conds: Vec<String> = Vec::new();
    append_scalar_filter_conds(
        q,
        readable_all,
        &role_filters.sent_sql,
        &role_filters.draft_sql,
        false,
        false,
        &mut conds,
    );
    let use_unread_hint =
        unread_index_ready && (q.unread_only || q.view == "unread") && q.view != "trash";
    let from_clause = if use_unread_hint {
        "FROM search_documents d INDEXED BY search_unread_active JOIN conversation_members cm ON cm.mail_id=d.mail_id"
    } else {
        "FROM search_documents d JOIN conversation_members cm ON cm.mail_id=d.mail_id"
    };
    let prefix = if role_filters.helper_ctes.is_empty() {
        String::new()
    } else {
        format!("WITH {} ", role_filters.helper_ctes.join(", "))
    };
    let sql = format!(
        "{prefix}SELECT d.mail_id,d.instant,cm.root {from_clause}
         WHERE {} AND {CONV_COUNT_EXISTS}
         ORDER BY d.instant DESC,d.mail_id ASC",
        conds.join(" AND ")
    );
    let mut stmt = tx.prepare(&sql).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(values.iter())).map_err(err)?;
    let mut reps: Vec<ConvRow> = Vec::with_capacity(size + 1);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut total_scanned = 0usize;
    let inline_count_cap = 20_000usize;
    let mut count_overflow = false;
    let cursor_row = cursor.map(|c| ConvRow {
        id: c.id.clone(),
        instant: c.instant,
        root: String::new(),
    });
    while let Some(row) = rows.next().map_err(err)? {
        total_scanned += 1;
        let id: String = row.get(0).map_err(err)?;
        let instant: Option<f64> = row.get(1).map_err(err)?;
        let root: String = row.get(2).map_err(err)?;
        if !seen.insert(root.clone()) {
            continue;
        }
        let cand = ConvRow { id, instant, root };
        if let Some(cur) = cursor_row.as_ref() {
            if !conv_orders_before(cur, &cand) {
                continue;
            }
        }
        if reps.len() < size + 1 {
            reps.push(cand);
        }
        if total_scanned >= inline_count_cap {
            count_overflow = true;
            if reps.len() >= size + 1 {
                break;
            }
        }
    }
    let total = if !count_overflow && !resume {
        Some(seen.len() as u64)
    } else if !count_overflow && resume {
        Some(seen.len() as u64)
    } else {
        None
    };
    Ok((reps, total))
}

fn compute_conv_total(
    db: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
) -> Result<u64> {
    if readable_all && request.query.tag.trim().is_empty() {
        let q = &request.query;
        let (need_sent, need_drafts) = role_needs(q);
        let mut values = bindings(request, from, before, false);
        let role_filters = resolve_role_predicates(db, readable_all, need_sent, need_drafts, 17)?;
        values.extend(role_filters.extra_params);
        let mut conds: Vec<String> = Vec::new();
        append_scalar_filter_conds(
            q,
            readable_all,
            &role_filters.sent_sql,
            &role_filters.draft_sql,
            false,
            false,
            &mut conds,
        );
        let prefix = if role_filters.helper_ctes.is_empty() {
            String::new()
        } else {
            format!("WITH {} ", role_filters.helper_ctes.join(", "))
        };
        return db
            .query_row(
                &format!(
                    "{prefix}SELECT COUNT(DISTINCT cm.root) FROM search_documents d \
                     JOIN conversation_members cm ON cm.mail_id=d.mail_id \
                     WHERE {} AND {CONV_COUNT_EXISTS}",
                    conds.join(" AND ")
                ),
                params_from_iter(values.iter()),
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u64)
            .map_err(err);
    }
    let where_sql = conv_where(readable_all);
    let values = bindings(request, from, before, false);
    db.query_row(
        &format!(
            "SELECT COUNT(DISTINCT cm.root) FROM search_documents d \
             JOIN message_listing listing ON listing.id=d.mail_id \
             JOIN conversation_members cm ON cm.mail_id=d.mail_id \
             WHERE {where_sql} AND {CONV_COUNT_EXISTS}"
        ),
        params_from_iter(values.iter()),
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as u64)
    .map_err(err)
}
/// The unbounded "all conversations" scope maps exactly onto the materialized
/// `conversation_counts`, so its total is a single indexed aggregate.
fn default_conversation_scope(
    q: &Query,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
) -> bool {
    readable_all
        && from.is_none()
        && before.is_none()
        && q.account_id.is_empty()
        && q.folder.is_empty()
        && q.remote_folder.is_empty()
        && q.tag.is_empty()
        && !q.unread_only
        && !q.starred_only
        && !q.attachments_only
        && !q.exclude_sent
        && q.search.trim().is_empty()
        && (q.view == "all" || q.view == "trash")
}

static LOGGED_PAGE_ENV: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn load_pinned_mails(tx: &Connection) -> Result<Vec<(String, i64)>> {
    let mut stmt = tx
        .prepare_cached("SELECT mail_id, pinned_at FROM pinned_mails ORDER BY pinned_at DESC")
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .map_err(err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
}

fn cache_get_total(
    cache: &std::sync::Mutex<Vec<(i64, String, u64)>>,
    revision: i64,
    fingerprint: &str,
) -> Option<u64> {
    let mut list = cache.lock().ok()?;
    list.retain(|(rev, _, _)| *rev == revision);
    let idx = list.iter().position(|(_, s, _)| s == fingerprint)?;
    let entry = list.remove(idx);
    let total = entry.2;
    list.push(entry);
    Some(total)
}

fn cache_put_total(
    cache: &std::sync::Mutex<Vec<(i64, String, u64)>>,
    revision: i64,
    fingerprint: &str,
    total: u64,
) {
    if let Ok(mut list) = cache.lock() {
        list.retain(|(rev, s, _)| *rev == revision && s != fingerprint);
        list.push((revision, fingerprint.to_string(), total));
        while list.len() > crate::store::MAX_CONV_TOTAL_CACHE {
            list.remove(0);
        }
    }
}

fn cache_get_folder_candidates(
    cache: &std::sync::Mutex<Vec<(i64, String, std::sync::Arc<Vec<ConvRow>>)>>,
    revision: i64,
    key: &str,
) -> Option<std::sync::Arc<Vec<ConvRow>>> {
    let mut list = cache.lock().ok()?;
    list.retain(|(rev, _, _)| *rev == revision);
    let idx = list.iter().position(|(_, k, _)| k == key)?;
    let entry = list.remove(idx);
    let val = entry.2.clone();
    list.push(entry);
    Some(val)
}

fn cache_put_folder_candidates(
    cache: &std::sync::Mutex<Vec<(i64, String, std::sync::Arc<Vec<ConvRow>>)>>,
    revision: i64,
    key: String,
    val: std::sync::Arc<Vec<ConvRow>>,
) {
    if let Ok(mut list) = cache.lock() {
        list.retain(|(rev, k, _)| *rev == revision && k != &key);
        list.push((revision, key, val));
        while list.len() > crate::store::MAX_FOLDER_CANDIDATES_CACHE {
            list.remove(0);
        }
    }
}

fn apply_pin_order_for_conversations(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    cursor: Option<&Cursor>,
    size: usize,
    revision: i64,
    fingerprint: &str,
    messages: &mut Vec<Mail>,
    next_cursor: &mut Option<String>,
) -> Result<()> {
    let pinned = load_pinned_mails(tx)?;
    if pinned.is_empty() {
        return Ok(());
    }
    let pin_time: std::collections::HashMap<String, i64> = pinned.iter().cloned().collect();
    let mut pinned_roots: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for (mail_id, ts) in &pinned {
        let root: Option<String> = tx
            .query_row(
                "SELECT root FROM conversation_members WHERE mail_id=?1",
                [mail_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if let Some(root) = root {
            let entry = pinned_roots.entry(root).or_insert(*ts);
            if *ts > *entry {
                *entry = *ts;
            }
        }
    }
    if pinned_roots.is_empty() {
        return Ok(());
    }
    for m in messages.iter_mut() {
        if pinned_roots.contains_key(&m.conversation_id) || pin_time.contains_key(&m.id) {
            m.pinned = true;
        }
    }
    if cursor.is_some() {
        messages.retain(|m| !m.pinned);
        return Ok(());
    }
    let searching = !request.query.search.trim().is_empty();
    let q = &request.query;
    let col = search::field_column(&q.search_field);
    let need_listing_join = !q.tag.trim().is_empty();
    let listing_join = if need_listing_join {
        " JOIN message_listing listing ON listing.id=d.mail_id"
    } else {
        ""
    };
    let (need_sent, need_drafts) = role_needs(q);
    let mut vals = bindings(request, from, before, searching);
    let role_filters = resolve_role_predicates(tx, readable_all, need_sent, need_drafts, 17)?;
    vals.extend(role_filters.extra_params);
    let mut conds: Vec<String> = Vec::new();
    let root_placeholders = pinned_roots
        .keys()
        .enumerate()
        .map(|(i, _)| format!("?{}", vals.len() + i + 1))
        .collect::<Vec<_>>()
        .join(",");
    for root in pinned_roots.keys() {
        vals.push(root.clone().into());
    }
    conds.push(format!("cm.root IN ({root_placeholders})"));
    if searching {
        conds.push(search::substring_match(&format!("d.{col}")));
    }
    append_scalar_filter_conds(
        q,
        readable_all,
        &role_filters.sent_sql,
        &role_filters.draft_sql,
        false,
        need_listing_join,
        &mut conds,
    );
    let prefix = if role_filters.helper_ctes.is_empty() {
        String::from("WITH ")
    } else {
        format!("WITH {}, ", role_filters.helper_ctes.join(", "))
    };
    let where_sql = conds.join(" AND ");
    let sql = format!(
        "{prefix}eligible AS MATERIALIZED (
            SELECT d.mail_id AS id,d.instant,d.is_read,d.starred,d.has_attachments,d.trashed,cm.root
            FROM conversation_members cm
            JOIN search_documents d ON d.mail_id=cm.mail_id{listing_join}
            WHERE {where_sql}
        ),
        grouped AS (SELECT root,MIN(is_read) AS is_read,MAX(starred) AS starred,MAX(has_attachments) AS has_attachments FROM eligible GROUP BY root),
        ranked AS (SELECT id,instant,root,trashed,ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC,id ASC) AS n FROM eligible)
        SELECT listing.data,g.is_read,g.starred,g.has_attachments,r.root,c.count
        FROM ranked r
        JOIN grouped g ON g.root=r.root
        JOIN conversation_counts c ON c.root=r.root AND c.trashed=r.trashed
        JOIN message_listing listing ON listing.id=r.id
        WHERE r.n=1"
    );
    let mut stmt = tx.prepare(&sql).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(vals.iter())).map_err(err)?;
    let mut promoted: Vec<(i64, Mail)> = Vec::new();
    while let Some(row) = rows.next().map_err(err)? {
        let data: String = row.get(0).map_err(err)?;
        let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
        mail.is_read = row.get(1).map_err(err)?;
        mail.starred = row.get(2).map_err(err)?;
        mail.has_attachments = row.get(3).map_err(err)?;
        mail.conversation_id = row.get(4).map_err(err)?;
        mail.conversation_count = row.get(5).map_err(err)?;
        mail.pinned = true;
        let ts = pinned_roots.get(&mail.conversation_id).copied().unwrap_or(0);
        promoted.push((ts, mail));
    }
    if promoted.is_empty() {
        return Ok(());
    }
    promoted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.date.cmp(&a.1.date)));
    let promoted_count = promoted.len();
    let promoted_roots: std::collections::HashSet<String> =
        promoted.iter().map(|(_, m)| m.conversation_id.clone()).collect();
    messages.retain(|m| !promoted_roots.contains(&m.conversation_id));
    let has_unpinned = !messages.is_empty();
    let mut combined: Vec<Mail> = promoted.into_iter().map(|(_, m)| m).collect();
    combined.append(messages);
    let keep = if has_unpinned {
        size.max(promoted_count + 1)
    } else {
        size.max(promoted_count)
    };
    let overflowed = combined.len() > keep;
    if overflowed {
        combined.truncate(keep);
        if let Some(last_unpinned) = combined.iter().rev().find(|m| !m.pinned) {
            let instant: Option<f64> = tx
                .query_row(
                    "SELECT instant FROM search_documents WHERE mail_id=?1",
                    [&last_unpinned.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .flatten();
            let c = Cursor {
                version: 1,
                revision,
                scope: fingerprint.to_string(),
                instant,
                id: last_unpinned.id.clone(),
            };
            *next_cursor =
                Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).unwrap_or_default()));
        }
    }
    *messages = combined;
    Ok(())
}

fn apply_pin_order_for_messages(
    tx: &Connection,
    request: &PageRequest,
    from: Option<f64>,
    before: Option<f64>,
    readable_all: bool,
    cursor: Option<&Cursor>,
    size: usize,
    revision: i64,
    fingerprint: &str,
    messages: &mut Vec<Mail>,
    next_cursor: &mut Option<String>,
) -> Result<()> {
    let pinned = load_pinned_mails(tx)?;
    if pinned.is_empty() {
        return Ok(());
    }
    let pin_time: std::collections::HashMap<String, i64> = pinned.iter().cloned().collect();
    for m in messages.iter_mut() {
        if pin_time.contains_key(&m.id) {
            m.pinned = true;
        }
    }
    if cursor.is_some() {
        messages.retain(|m| !pin_time.contains_key(&m.id));
        return Ok(());
    }
    let searching = !request.query.search.trim().is_empty();
    let q = &request.query;
    let col = search::field_column(&q.search_field);
    let (need_sent, need_drafts) = role_needs(q);
    let mut vals = bindings(request, from, before, searching);
    let role_filters = resolve_role_predicates(tx, readable_all, need_sent, need_drafts, 17)?;
    vals.extend(role_filters.extra_params);
    let mut conds: Vec<String> = Vec::new();
    let id_placeholders = pinned
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", vals.len() + i + 1))
        .collect::<Vec<_>>()
        .join(",");
    for (id, _) in &pinned {
        vals.push(id.clone().into());
    }
    conds.push(format!("d.mail_id IN ({id_placeholders})"));
    if searching {
        conds.push(search::substring_match(&format!("d.{col}")));
    }
    let need_listing_join = !q.tag.trim().is_empty();
    append_scalar_filter_conds(
        q,
        readable_all,
        &role_filters.sent_sql,
        &role_filters.draft_sql,
        false,
        need_listing_join,
        &mut conds,
    );
    let prefix = if role_filters.helper_ctes.is_empty() {
        String::new()
    } else {
        format!("WITH {} ", role_filters.helper_ctes.join(", "))
    };
    let where_sql = conds.join(" AND ");
    let sql = format!(
        "{prefix}SELECT listing.data,d.is_read,d.starred,d.has_attachments,'' AS root,1 AS count \
         FROM search_documents d JOIN message_listing listing ON listing.id=d.mail_id \
         WHERE {where_sql}"
    );
    let mut stmt = tx.prepare(&sql).map_err(err)?;
    let mut rows = stmt.query(params_from_iter(vals.iter())).map_err(err)?;
    let mut promoted: Vec<(i64, Mail)> = Vec::new();
    while let Some(row) = rows.next().map_err(err)? {
        let data: String = row.get(0).map_err(err)?;
        let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
        mail.is_read = row.get(1).map_err(err)?;
        mail.starred = row.get(2).map_err(err)?;
        mail.has_attachments = row.get(3).map_err(err)?;
        mail.conversation_id = row.get(4).map_err(err)?;
        mail.conversation_count = row.get(5).map_err(err)?;
        mail.pinned = true;
        let ts = pin_time.get(&mail.id).copied().unwrap_or(0);
        promoted.push((ts, mail));
    }
    if promoted.is_empty() {
        return Ok(());
    }
    promoted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.date.cmp(&a.1.date)));
    let promoted_count = promoted.len();
    let promoted_ids: std::collections::HashSet<String> =
        promoted.iter().map(|(_, m)| m.id.clone()).collect();
    messages.retain(|m| !promoted_ids.contains(&m.id));
    let has_unpinned = !messages.is_empty();
    let mut combined: Vec<Mail> = promoted.into_iter().map(|(_, m)| m).collect();
    combined.append(messages);
    let keep = if has_unpinned {
        size.max(promoted_count + 1)
    } else {
        size.max(promoted_count)
    };
    if combined.len() > keep {
        combined.truncate(keep);
        if let Some(last_unpinned) = combined.iter().rev().find(|m| !m.pinned) {
            let instant: Option<f64> = tx
                .query_row(
                    "SELECT instant FROM search_documents WHERE mail_id=?1",
                    [&last_unpinned.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .flatten();
            let c = Cursor {
                version: 1,
                revision,
                scope: fingerprint.to_string(),
                instant,
                id: last_unpinned.id.clone(),
            };
            *next_cursor =
                Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).unwrap_or_default()));
        }
    }
    *messages = combined;
    Ok(())
}

impl Store {
    /// Jump next to the current reader without replaying every earlier page.
    /// The anchor may have left an unread filter; results still obey the current
    /// filter and never repeat the current conversation.
    pub fn mail_neighbor(
        &self,
        request: &PageRequest,
        id: &str,
        direction: &str,
    ) -> Result<Neighbor> {
        if !matches!(direction, "previous" | "next") || !request.cursor.is_empty() {
            return Err("阅读跳转参数无效".into());
        }
        let from = date_bound(&request.date_from)?;
        let before = date_bound(&request.date_before)?;
        if from.zip(before).is_some_and(|(a, b)| a >= b) {
            return Err("结束时间必须晚于开始时间".into());
        }
        let searching = !request.query.search.trim().is_empty();
        self.read_listing_opts(request.query.list_mode, searching, &mut |tx,revision| {
            let anchor:Option<(Option<f64>,Option<String>)>=tx.query_row("SELECT d.instant,cm.root FROM readable_listing listing JOIN search_documents d ON d.mail_id=listing.id LEFT JOIN conversation_members cm ON cm.mail_id=listing.id WHERE listing.id=?1 AND (?2='' OR listing.account_id=?2)",params![id,request.query.account_id],|row|Ok((row.get(0)?,row.get(1)?))).optional().map_err(err)?;
            let (instant,root)=anchor.ok_or("当前邮件已无可用来源，无法跳转")?;
            let mut values=bindings(request,from,before,true);
            values.extend([instant.into(),id.to_string().into(),if request.query.list_mode==ListMode::Conversations {root.unwrap_or_default()}else{String::new()}.into()]);
            let (condition,order)=if direction=="next" {
                ("CASE WHEN ?17 IS NULL THEN u.instant IS NULL AND u.id>?18 ELSE u.instant<?17 OR u.instant IS NULL OR (u.instant=?17 AND u.id>?18) END","u.instant DESC,u.id ASC")
            }else{
                ("CASE WHEN ?17 IS NULL THEN u.instant IS NOT NULL OR (u.instant IS NULL AND u.id<?18) ELSE u.instant>?17 OR (u.instant=?17 AND u.id<?18) END","u.instant ASC,u.id DESC")
            };
            let sql=format!("{} SELECT listing.data,u.is_read,u.starred,u.has_attachments,u.root,u.count FROM units u JOIN message_listing listing ON listing.id=u.id WHERE ({condition}) AND (?19='' OR u.root!=?19) ORDER BY {order} LIMIT 1",units(request, false));
            let mut stmt=tx.prepare(&sql).map_err(err)?;let mut rows=stmt.query(params_from_iter(values.iter())).map_err(err)?;
            let mail=if let Some(row)=rows.next().map_err(err)? {
                let mut mail:Mail=serde_json::from_str(&row.get::<_,String>(0).map_err(err)?).map_err(err)?;
                mail.is_read=row.get(1).map_err(err)?;mail.starred=row.get(2).map_err(err)?;mail.has_attachments=row.get(3).map_err(err)?;mail.conversation_id=row.get(4).map_err(err)?;mail.conversation_count=row.get(5).map_err(err)?;
                Some(mail)
            }else{None};
            Ok(Neighbor{mail,revision})
        })
    }
    /// Revision-scoped conversation total. Never runs a `COUNT(*)` over the
    /// expanded unit set on the list path:
    /// - a cache hit returns the exact count;
    /// - the unbounded "all conversations" scope reads the materialized
    ///   `conversation_counts` (one indexed aggregate, ~ms even on 330k mail);
    /// - small libraries compute the exact distinct-root count inline (instant);
    /// - otherwise a background thread warms the cache and the caller is told the
    ///   total is still pending instead of being handed a wrong or blocking number.
    fn conv_total(
        &self,
        tx: &Connection,
        request: &PageRequest,
        from: Option<f64>,
        before: Option<f64>,
        readable_all: bool,
        revision: i64,
        fingerprint: &str,
    ) -> Result<Option<u64>> {
        if let Some(total) = cache_get_total(&self.conv_total_cache, revision, fingerprint) {
            return Ok(Some(total));
        }
        let store_total = |total: u64, cache: &std::sync::Mutex<Vec<(i64, String, u64)>>| {
            cache_put_total(cache, revision, fingerprint, total);
            total
        };
        if default_conversation_scope(&request.query, from, before, readable_all) {
            let trashed = if request.query.view == "trash" { 1 } else { 0 };
            let total: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM conversation_counts WHERE trashed=?1",
                    [trashed],
                    |r| r.get(0),
                )
                .map_err(err)?;
            return Ok(Some(store_total(
                total.max(0) as u64,
                &self.conv_total_cache,
            )));
        }
        let fss_ready = self
            .secondary_sources_ready
            .load(std::sync::atomic::Ordering::Acquire);
        if fss_ready && from.is_none() && before.is_none() {
            if let Some((folder, 0)) = folder_scan_scope(request, readable_all) {
                let conv_rev: i64 = tx
                    .query_row(
                        "SELECT version FROM conversation_revision WHERE id=1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let cached_primary = self
                    .folder_cfi_count_cache
                    .lock()
                    .ok()
                    .and_then(|mut list| {
                        list.retain(|(rev, _, _, _)| *rev == conv_rev);
                        let pos = list
                            .iter()
                            .position(|(_, a, f, _)| a == &request.query.account_id && f == &folder)?;
                        let entry = list.remove(pos);
                        let val = entry.3;
                        list.push(entry);
                        Some(val)
                    });
                let primary = match cached_primary {
                    Some(v) => v,
                    None => {
                        let count: i64 = tx
                            .query_row(
                                "SELECT COUNT(*) FROM conversation_folder_index WHERE account_id=?1 AND source_folder=?2",
                                params![&request.query.account_id, &folder],
                                |r| r.get(0),
                            )
                            .map_err(err)?;
                        let v = count.max(0) as u64;
                        if let Ok(mut list) = self.folder_cfi_count_cache.lock() {
                            list.retain(|(rev, a, f, _)| {
                                *rev == conv_rev
                                    && !(a == &request.query.account_id && f == &folder)
                            });
                            list.push((
                                conv_rev,
                                request.query.account_id.clone(),
                                folder.clone(),
                                v,
                            ));
                            while list.len() > crate::store::MAX_FOLDER_CANDIDATES_CACHE {
                                list.remove(0);
                            }
                        }
                        v
                    }
                };
                let total = folder_conv_total_with_primary(
                    tx,
                    &request.query.account_id,
                    &folder,
                    primary,
                    true,
                )?;
                return Ok(Some(store_total(total, &self.conv_total_cache)));
            }
        }
        // Small libraries: the distinct-root count is cheap enough to keep the
        // total exact synchronously, which also keeps the test fixtures faithful.
        let is_large = if self
            .large_library
            .load(std::sync::atomic::Ordering::Acquire)
        {
            true
        } else {
            let check: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM search_documents LIMIT 1 OFFSET 20000)",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if check {
                self.large_library
                    .store(true, std::sync::atomic::Ordering::Release);
            }
            check
        };
        if !is_large {
            let total = compute_conv_total(tx, request, from, before, readable_all)?;
            return Ok(Some(store_total(total, &self.conv_total_cache)));
        }
        // Big filtered library: warm in the background, report "pending" now.
        {
            let mut inflight = self.conv_total_inflight.lock().map_err(err)?;
            // 只认范围指纹：同步/读信会让 revision 频繁变化，按 revision 判重
            // 会为每一版都起一个全量计数线程，把前台查询挤死。
            let already = inflight.as_ref().is_some_and(|(_, s)| s == fingerprint);
            if !already {
                *inflight = Some((revision, fingerprint.to_string()));
                let store = self.clone();
                let req = request.clone();
                let scope = fingerprint.to_string();
                std::thread::spawn(move || {
                    if let Ok(db) = store.db() {
                        let computed = match folder_scan_scope(&req, readable_all) {
                            Some((folder, trashed)) => folder_conv_total(
                                &db,
                                &req.query.account_id,
                                &folder,
                                trashed,
                                from,
                                before,
                                store
                                    .secondary_sources_ready
                                    .load(std::sync::atomic::Ordering::Acquire),
                            ),
                            None => compute_conv_total(&db, &req, from, before, readable_all),
                        };
                        if let Ok(total) = computed {
                            cache_put_total(&store.conv_total_cache, revision, &scope, total);
                        }
                    }
                    if let Ok(mut inflight) = store.conv_total_inflight.lock() {
                        *inflight = None;
                    }
                });
            }
        }
        Ok(None)
    }
    /// 文件夹范围的对话候选：主来源索引流 + 「次级来源」小集合，合并成
    /// 与通用路径完全一致的 (instant DESC, id ASC) 顺序，再按 root 去重。
    /// 只被 `folder_scan_scope` 放行的请求调用，语义与通用路径一致。
    fn folder_conv_reps(
        &self,
        tx: &Connection,
        request: &PageRequest,
        folder: &str,
        trashed: i64,
        from: Option<f64>,
        before: Option<f64>,
        cursor: Option<&Cursor>,
        size: usize,
        revision: i64,
    ) -> Result<Vec<ConvRow>> {
        let resume = cursor.is_some();
        let params: Vec<Value> = vec![
            request.query.account_id.clone().into(),
            folder.to_string().into(),
            trashed.into(),
            (resume as i64).into(),
            cursor.and_then(|c| c.instant).into(),
            cursor.map(|c| c.id.clone()).unwrap_or_default().into(),
            from.into(),
            before.into(),
        ];
        let mut primary = tx.prepare(FOLDER_PRIMARY_SQL).map_err(err)?;
        let mut rows = primary
            .query(params_from_iter(params.iter()))
            .map_err(err)?;
        let fetch = |rows: &mut rusqlite::Rows<'_>| -> Result<Option<ConvRow>> {
            let Some(row) = rows.next().map_err(err)? else {
                return Ok(None);
            };
            Ok(Some(ConvRow {
                id: row.get(0).map_err(err)?,
                instant: row.get(1).map_err(err)?,
                root: row.get(2).map_err(err)?,
            }))
        };
        // 次级来源集合按 (revision,文件夹,trash,时间范围) 缓存：它最多几千行，
        // 但大文件夹扫一遍要 0.7 秒，翻页时不该重复付这个代价。
        let key = format!(
            "{}\u{1}{folder}\u{1}{trashed}\u{1}{from:?}\u{1}{before:?}",
            request.query.account_id
        );
        let cached = cache_get_folder_candidates(&self.folder_candidates_cache, revision, &key);
        let secondary = match cached {
            Some(list) => list,
            None => {
                let sec_sql = if self
                    .secondary_sources_ready
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    FOLDER_SECONDARY_FAST_SQL
                } else {
                    FOLDER_SECONDARY_SQL
                };
                let mut stmt = tx.prepare(sec_sql).map_err(err)?;
                let scoped_params: Vec<Value> = vec![
                    request.query.account_id.clone().into(),
                    folder.to_string().into(),
                    trashed.into(),
                    from.into(),
                    before.into(),
                ];
                let mut found: Vec<ConvRow> = Vec::new();
                let mut srows = stmt
                    .query(params_from_iter(scoped_params.iter()))
                    .map_err(err)?;
                while let Some(row) = srows.next().map_err(err)? {
                    found.push(ConvRow {
                        id: row.get(0).map_err(err)?,
                        instant: row.get(1).map_err(err)?,
                        root: row.get(2).map_err(err)?,
                    });
                }
                found.sort_by(|a, b| {
                    if conv_orders_before(a, b) {
                        std::cmp::Ordering::Less
                    } else if conv_orders_before(b, a) {
                        std::cmp::Ordering::Greater
                    } else {
                        std::cmp::Ordering::Equal
                    }
                });
                let list = std::sync::Arc::new(found);
                cache_put_folder_candidates(&self.folder_candidates_cache, revision, key, list.clone());
                list
            }
        };
        let mut exists = if resume {
            Some(tx.prepare(&conv_before_exists_sql(true)).map_err(err)?)
        } else {
            None
        };
        let mut reps: Vec<ConvRow> = Vec::with_capacity(size + 1);
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut decided: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        let mut head = fetch(&mut rows)?;
        let mut index = 0usize;
        let cursor_row = cursor.map(|c| ConvRow {
            id: c.id.clone(),
            instant: c.instant,
            root: String::new(),
        });
        loop {
            if let (Some(cur), Some(side)) = (cursor_row.as_ref(), secondary.get(index)) {
                if !conv_orders_before(cur, side) {
                    index += 1;
                    continue;
                }
            }
            let side = secondary.get(index);
            let take_primary = match (&head, side) {
                (None, None) => break,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (Some(p), Some(s)) => conv_orders_before(p, s),
            };
            let candidate = if take_primary {
                let current = head.take();
                head = fetch(&mut rows)?;
                current.expect("primary candidate")
            } else {
                let current = side.expect("secondary candidate");
                index += 1;
                ConvRow {
                    id: current.id.clone(),
                    instant: current.instant,
                    root: current.root.clone(),
                }
            };
            if seen.contains(&candidate.root) {
                continue;
            }
            if resume {
                let better = match decided.get(&candidate.root).copied() {
                    Some(v) => v,
                    None => {
                        let mut ev = bindings(request, from, before, false);
                        ev.push(candidate.root.clone().into());
                        ev.push(candidate.instant.into());
                        ev.push(candidate.id.clone().into());
                        let better = exists
                            .as_mut()
                            .expect("resume prepares exists")
                            .query_row(params_from_iter(ev.iter()), |_| Ok(()))
                            .optional()
                            .map_err(err)?
                            .is_some();
                        decided.insert(candidate.root.clone(), better);
                        better
                    }
                };
                if better {
                    continue;
                }
            }
            seen.insert(candidate.root.clone());
            reps.push(candidate);
            if reps.len() >= size + 1 {
                break;
            }
        }
        Ok(reps)
    }
    /// Index-driven first/continuation page for conversations with no search term.
    #[allow(clippy::too_many_arguments)]
    fn mail_page_conversations_fast(
        &self,
        tx: &Connection,
        request: &PageRequest,
        from: Option<f64>,
        before: Option<f64>,
        readable_all: bool,
        cursor: Option<&Cursor>,
        size: usize,
        revision: i64,
        fingerprint: &str,
        reset: bool,
    ) -> Result<Page> {
        let t0 = std::time::Instant::now();
        let scope = folder_scan_scope(request, readable_all);
        let (total, t_total, mut reps) = if scope.is_none()
            && is_selective_filter_scope(&request.query, readable_all)
        {
            let unread_ready = self
                .unread_index_ready
                .load(std::sync::atomic::Ordering::Acquire);
            let (filtered_reps, inline_total) = conv_filtered_reps_and_total(
                tx,
                request,
                from,
                before,
                readable_all,
                cursor,
                size,
                unread_ready,
            )?;
            let tot = match inline_total {
                Some(t) => {
                    cache_put_total(&self.conv_total_cache, revision, fingerprint, t);
                    Some(t)
                }
                None => self.conv_total(
                    tx,
                    request,
                    from,
                    before,
                    readable_all,
                    revision,
                    fingerprint,
                )?,
            };
            (tot, t0.elapsed().as_millis(), filtered_reps)
        } else {
            let tot = self.conv_total(
                tx,
                request,
                from,
                before,
                readable_all,
                revision,
                fingerprint,
            )?;
            let t_tot = t0.elapsed().as_millis();
            let r = match &scope {
                Some((folder, trashed)) => self.folder_conv_reps(
                    tx, request, folder, *trashed, from, before, cursor, size, revision,
                )?,
                None => conv_fast_reps(tx, request, from, before, readable_all, cursor, size)?,
            };
            (tot, t_tot, r)
        };
        let t_reps = t0.elapsed().as_millis();
        let more = reps.len() > size;
        if more {
            reps.truncate(size);
        }
        let roots: Vec<String> = reps.iter().map(|r| r.root.clone()).collect();
        let trashed = if request.query.view == "trash" { 1 } else { 0 };
        let mut aggs = match &scope {
            Some((folder, _)) => folder_conv_aggregate(
                tx,
                &request.query.account_id,
                folder,
                trashed,
                from,
                before,
                &roots,
            )?,
            None => conv_aggregate(tx, request, from, before, readable_all, &roots, trashed)?,
        };
        let t_agg = t0.elapsed().as_millis();
        let mut listing_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::with_capacity(reps.len());
        if !reps.is_empty() {
            let placeholders = (0..reps.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let id_values: Vec<Value> = reps.iter().map(|r| Value::from(r.id.clone())).collect();
            let mut stmt = tx
                .prepare(&format!(
                    "SELECT id,data FROM message_listing WHERE id IN ({placeholders})"
                ))
                .map_err(err)?;
            let mut lrows = stmt.query(params_from_iter(id_values.iter())).map_err(err)?;
            while let Some(row) = lrows.next().map_err(err)? {
                listing_map.insert(row.get(0).map_err(err)?, row.get(1).map_err(err)?);
            }
        }
        let mut messages = Vec::with_capacity(reps.len());
        let mut last: Option<Cursor> = None;
        for rep in &reps {
            let Some(data) = listing_map.remove(&rep.id) else {
                continue;
            };
            let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
            if let Some(agg) = aggs.remove(&rep.root) {
                mail.is_read = agg.is_read != 0;
                mail.starred = agg.starred != 0;
                mail.has_attachments = agg.has_attachments != 0;
                mail.conversation_count = agg.count.max(0) as usize;
            }
            mail.conversation_id = rep.root.clone();
            last = Some(Cursor {
                version: 1,
                revision,
                scope: fingerprint.to_string(),
                instant: rep.instant,
                id: mail.id.clone(),
            });
            messages.push(mail);
        }
        let mut next_cursor = if more {
            last.map(|c| URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).unwrap_or_default()))
        } else {
            None
        };
        apply_pin_order_for_conversations(
            tx,
            request,
            from,
            before,
            readable_all,
            cursor,
            size,
            revision,
            fingerprint,
            &mut messages,
            &mut next_cursor,
        )?;
        if request.query.view != "sent" && request.query.view != "drafts" {
            apply_latest_conversation_previews(tx, &mut messages, trashed)?;
        }
        let matched = total.unwrap_or(0);
        let t_data = t0.elapsed().as_millis();
        let snapshot = self.snapshot_metadata(tx, messages, matched, false)?;
        let total_ms = t0.elapsed().as_millis();
        if total_ms >= 150 || std::env::var("ANSER_SQL_DEBUG").is_ok() {
            let _ = self.log_diagnostic(
                "INFO",
                "perf",
                &format!(
                    "mail_page.fast path={} total={}ms reps={}ms agg={}ms data={}ms snapshot={}ms pending={} reps_n={}",
                    if scope.is_some() { "folder" } else { "global" },
                    t_total,
                    t_reps,
                    t_agg,
                    t_data,
                    total_ms,
                    total.is_none(),
                    reps.len(),
                ),
            );
        }
        Ok(Page {
            snapshot,
            next_cursor,
            revision,
            reset,
            total_pending: total.is_none(),
            body_coverage: Coverage {
                known: 0,
                unknown: 0,
            },
        })
    }
    pub(crate) fn read_mail_page<T>(
        &self,
        request: &PageRequest,
        mut finish: impl FnMut(&Connection, PageRows) -> Result<T>,
    ) -> Result<T> {
        let page = self.mail_page(request)?;
        let db = self.db()?;
        finish(
            &db,
            PageRows {
                messages: page.snapshot.messages,
                matched: page.snapshot.matched,
                next_cursor: page.next_cursor,
                revision: page.revision,
                reset: page.reset,
                body_coverage: page.body_coverage,
            },
        )
    }
    pub fn mail_page(&self, request: &PageRequest) -> Result<Page> {
        let started = std::time::Instant::now();
        let page = self.mail_page_inner(request);
        // 后端耗时落盘：前端测到 24 秒时，得能一眼分出是查询慢还是
        // 等锁/等 IPC 慢。只写诊断文件。
        if !request.query.search.trim().is_empty() {
            self.log_diagnostic(
                "INFO",
                "perf",
                &format!(
                    "mail_page q=\"{}\" {:.0}ms ok={}",
                    request.query.search.trim(),
                    started.elapsed().as_secs_f64() * 1000.0,
                    page.is_ok()
                ),
            );
        }
        page
    }
    fn mail_page_inner(&self, request: &PageRequest) -> Result<Page> {
        let from = date_bound(&request.date_from)?;
        let before = date_bound(&request.date_before)?;
        if from.zip(before).is_some_and(|(a, b)| a >= b) {
            return Err("结束时间必须晚于开始时间".into());
        }
        let old = decode(&request.cursor)?;
        let fingerprint = scope(request)?;
        if old.as_ref().is_some_and(|c| c.scope != fingerprint) {
            return Err("分页范围已变化，请重新搜索".into());
        }
        let searching = !request.query.search.trim().is_empty();
        self.read_listing_opts(request.query.list_mode, searching, &mut |tx, revision| {
            let reset = old.as_ref().is_some_and(|c| c.revision != revision);
            let cursor = old.as_ref().filter(|_| !reset);
            let t_start = std::time::Instant::now();
            // 一次查询决定要不要生成「源可信」谓词，别让 SQL 逐行算子查询。
            let readable_all: bool = tx
                .query_row("SELECT NOT EXISTS(SELECT 1 FROM folder_health)", [], |r| {
                    r.get(0)
                })
                .unwrap_or(false);
            if !LOGGED_PAGE_ENV.swap(true, std::sync::atomic::Ordering::Relaxed)
                || std::env::var("ANSER_SQL_DEBUG").is_ok()
            {
                let diag_pragmas: String = tx
                    .query_row(
                        "SELECT 'temp_store='||(SELECT * FROM pragma_temp_store())||',cache='||(SELECT * FROM pragma_cache_size())",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|e| format!("pragma err {e}"));
                self.log_diagnostic(
                    "INFO",
                    "perf",
                    &format!("mail_page.env readable_all={readable_all} {diag_pragmas}"),
                );
            }
            let (cte, role_extra_params) = if searching {
                let has_unsafe_fts: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM search_documents WHERE fts_safe=0)",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(true);
                search_units_ex(&tx, request, true, readable_all, has_unsafe_fts, 21)?
            } else {
                (units_ex(request, true, readable_all), Vec::new())
            };
            let size = request.query.limit.clamp(1, 200) as usize;
            if !searching
                && !request.query.exclude_drafts
                && request.query.list_mode == ListMode::Conversations
            {
                return self.mail_page_conversations_fast(
                    &tx,
                    request,
                    from,
                    before,
                    readable_all,
                    cursor,
                    size,
                    revision,
                    &fingerprint,
                    reset,
                );
            }
            let mut page_values = bindings(request, from, before, true);
            page_values.extend([
                (cursor.is_some() as i64).into(),
                cursor.and_then(|c| c.instant).into(),
                cursor.map(|c| c.id.clone()).unwrap_or_default().into(),
                ((size + 1) as i64).into(),
            ]);
            page_values.extend(role_extra_params);
            // Evaluate the expensive scope/grouping once. The summary row
            // survives an empty page so it still validates the anchor and total.
            let sql = format!("{cte},
                summary AS (
                    SELECT COUNT(*) AS total,COALESCE(MAX(id=?19 AND instant IS ?18),0) AS anchor
                    FROM units
                ),
                page_ids AS MATERIALIZED (
                    SELECT * FROM units
                    WHERE ?17=0 OR CASE WHEN ?18 IS NULL THEN instant IS NULL AND id>?19
                        ELSE instant<?18 OR instant IS NULL OR (instant=?18 AND id>?19) END
                    ORDER BY instant DESC,id ASC LIMIT ?20
                )
                SELECT listing.data,p.instant,p.is_read,p.starred,p.has_attachments,p.root,p.count,
                    summary.total,summary.anchor
                FROM summary LEFT JOIN page_ids p ON 1
                LEFT JOIN message_listing listing ON listing.id=p.id
                ORDER BY p.instant DESC,p.id ASC");
            let t_prepare = std::time::Instant::now();
            // 冷缓存排查用：ANSER_SQL_DEBUG 置位时把真实 SQL 与执行计划写进日志，
            // 只含 SQL 结构，不含邮件内容；默认关闭。
            if std::env::var("ANSER_SQL_DEBUG").is_ok() {
                let plan: String = tx
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                    .and_then(|mut st| {
                        let mut out = String::new();
                        let mut rows = st.query(params_from_iter(page_values.iter()))?;
                        while let Some(row) = rows.next()? {
                            out.push_str(&format!("{}; ", row.get::<_, String>(3)?));
                        }
                        Ok(out)
                    })
                    .unwrap_or_else(|e| format!("plan err {e}"));
                let _ = self.log_diagnostic(
                    "INFO",
                    "perf",
                    &format!("mail_page.sql plan=[{plan}]"),
                );
                let _ = self.log_diagnostic("INFO", "perf", &format!("mail_page.sqltext {sql}"));
            }
            let mut stmt = tx.prepare(&sql).map_err(err)?;
            let mut rows = stmt.query(params_from_iter(page_values.iter())).map_err(err)?;
            let first = rows.next().map_err(err)?.ok_or("分页内部状态无效")?;
            let t_query = std::time::Instant::now();
            let matched: u64 = first.get(7).map_err(err)?;
            if cursor.is_some() && !first.get::<_, bool>(8).map_err(err)? {
                return Err("分页位置无效，请重新搜索".into());
            }
            let mut messages = Vec::with_capacity(size);
            let mut last = None;
            let mut more = false;
            let mut current = Some(first);
            while let Some(row) = current {
                let Some(data) = row.get::<_, Option<String>>(0).map_err(err)? else {
                    break;
                };
                if messages.len() == size {
                    more = true;
                    break;
                }
                let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
                mail.is_read = row.get(2).map_err(err)?;
                mail.starred = row.get(3).map_err(err)?;
                mail.has_attachments = row.get(4).map_err(err)?;
                mail.conversation_id = row.get(5).map_err(err)?;
                mail.conversation_count = row.get(6).map_err(err)?;
                last = Some(Cursor {
                    version: 1,
                    revision,
                    scope: fingerprint.clone(),
                    instant: row.get(1).map_err(err)?,
                    id: mail.id.clone(),
                });
                messages.push(mail);
                current = rows.next().map_err(err)?;
            }
            let mut next_cursor = if more {
                Some(
                    URL_SAFE_NO_PAD
                        .encode(serde_json::to_vec(&last.ok_or("分页内部状态无效")?).map_err(err)?),
                )
            } else {
                None
            };
            if request.query.list_mode == ListMode::Conversations {
                apply_pin_order_for_conversations(
                    &tx,
                    request,
                    from,
                    before,
                    readable_all,
                    cursor,
                    size,
                    revision,
                    &fingerprint,
                    &mut messages,
                    &mut next_cursor,
                )?;
                if request.query.view != "sent" && request.query.view != "drafts" {
                    let trashed = if request.query.view == "trash" { 1 } else { 0 };
                    apply_latest_conversation_previews(&tx, &mut messages, trashed)?;
                }
            } else {
                apply_pin_order_for_messages(
                    &tx,
                    request,
                    from,
                    before,
                    readable_all,
                    cursor,
                    size,
                    revision,
                    &fingerprint,
                    &mut messages,
                    &mut next_cursor,
                )?;
            }
            let body_coverage = if !request.query.search.trim().is_empty()
                && (request.query.search_field.is_empty()
                    || request.query.search_field == "body")
            {
                // 覆盖率描述「本次搜索范围」：同一个范围翻到第几页答案都一样，
                // 也不能只数当前页（那样第一页永远看着"完整"）。范围里正文
                // 不全的邮件即使没命中正文检索，也要计入 unknown。
                let cov_key = coverage_scope(request)?;
                self.body_coverage(&tx, request, from, before, readable_all, revision, &cov_key)?
            } else {
                Coverage {
                    known: 0,
                    unknown: 0,
                }
            };
            let t_rows = std::time::Instant::now();
            let _searching = !request.query.search.trim().is_empty();
            // Sidebar counts stay exact with current revision now that
            // `local_folders::merged_names` (0.06ms), `totals_cache`, and
            // `search_unread_active` (<2ms) make `snapshot_metadata` fast.
            let snapshot = self.snapshot_metadata(&tx, messages, matched, false)?;
            // 搜索分段计时：一次 13 秒的搜索到底花在「分组 CTE / 主查询 /
            // 逐行解析 / 侧栏统计」哪一段，靠这个分辨，不靠推断。
            // 切文件夹也要记：以前只有搜索打点，切文件夹一直是瞎的。
            if true {
                let t_snap = std::time::Instant::now();
                // 范围一律脱敏：文件夹名、搜索词都不落盘，只留哈希与布尔标记。
                let folder_tag = if request.query.folder.is_empty() {
                    "none".to_string()
                } else {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    request.query.folder.hash(&mut hasher);
                    format!("{:08x}", hasher.finish() as u32)
                };
                let search_tag = if request.query.search.trim().is_empty() {
                    "none"
                } else {
                    "set"
                };
                let _ = self.log_diagnostic(
                    "INFO",
                    "perf",
                    &format!(
                        "mail_page.seg q={} folder={} mode={:?} view={} limit={} cursor={} account={} pending={} prepare={}ms query={}ms rows={}ms snapshot={}ms",
                        search_tag,
                        folder_tag,
                        request.query.list_mode,
                        request.query.view,
                        request.query.limit,
                        !request.cursor.is_empty(),
                        if request.query.account_id.is_empty() { "all" } else { "one" },
                        false,
                        t_prepare.duration_since(t_start).as_millis(),
                        t_query.duration_since(t_prepare).as_millis(),
                        t_rows.duration_since(t_query).as_millis(),
                        t_snap.duration_since(t_rows).as_millis(),
                    ),
                );
            }
            return Ok(Page {
                snapshot,
                next_cursor,
                revision,
                reset,
                total_pending: false,
                body_coverage,
            })
        })
    }
    /// 正文覆盖率只跟「范围 + revision」有关，跟页码无关：同一个搜索条件翻页
    /// 不该重复全量统计。缓存键用范围指纹（已含日期边界、limit 归零）和
    /// query_revision；读写标志/归档正文一变 revision 就变，旧值不会冒充实时。
    fn body_coverage(
        &self,
        db: &Connection,
        request: &PageRequest,
        from: Option<f64>,
        before: Option<f64>,
        readable_all: bool,
        revision: i64,
        cov_key: &str,
    ) -> Result<Coverage> {
        if let Some((key, cached_revision, coverage)) =
            self.coverage_cache.lock().map_err(err)?.as_ref()
        {
            if *cached_revision == revision && key.as_str() == cov_key {
                return Ok(coverage.clone());
            }
        }
        // 覆盖率描述的是范围里"本机有没有正文"，不跟着检索词走：正文缺失的
        // 邮件本来就不可能命中正文检索，把它排除会让 unknown 永远为 0。
        // 因此这里用 searching=false 的绑定（?2/?10 为空）只保留其它筛选。
        // 只查询 search_documents（优先走 search_listing_meta 覆盖索引），
        // 避免无意义地 JOIN 6GB 的 message_listing 做逐行 json_extract。
        let q = &request.query;
        let need_listing_join = !q.tag.trim().is_empty();
        let (need_sent, need_drafts) = role_needs(q);
        let role_filters = resolve_role_predicates(db, readable_all, need_sent, need_drafts, 17)?;
        // Subtraction fast path for default `view=all` + `exclude_sent=true`:
        // compute `(all_known, all_count) - (sent_known, sent_count)` via the
        // `search_listing_meta` covering index instead of running `NOT EXISTS`
        // across 358k rows (391–2,113ms -> ~21ms).
        if readable_all
            && q.view == "all"
            && q.exclude_sent
            && q.remote_folder.is_empty()
            && q.folder.is_empty()
            && q.tag.is_empty()
            && !q.unread_only
            && !q.starred_only
            && !q.attachments_only
            && !q.exclude_drafts
            && role_filters.helper_ctes.is_empty()
        {
            let mut base_params: Vec<Value> = vec![q.account_id.clone().into(), from.into(), before.into()];
            let (all_known, all_total): (u64, u64) = db
                .query_row(
                    "SELECT COALESCE(SUM(d.body_known),0), COUNT(*)
                     FROM search_documents d
                     WHERE d.trashed=0
                       AND (?1='' OR d.account_id=?1)
                       AND (?2 IS NULL OR d.instant>=?2)
                       AND (?3 IS NULL OR d.instant<?3)",
                    params_from_iter(base_params.iter()),
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(err)?;
            let mut sent_sql_expr = role_filters.sent_sql.clone();
            let (sent_known, sent_total): (u64, u64) = if sent_sql_expr == "0" {
                (0, 0)
            } else {
                // Rebind `resolve_role_predicates` params (?17..) after `bindings(false)` (?1..=?16)
                // by querying all matching `d.mail_id` rows using `sent_sql_expr`? Even faster:
                // check `sent_pairs` + `outbox`/`fallback` IDs via indexed UNION!
                let mut sent_vals: Vec<Value> =
                    vec![q.account_id.clone().into(), from.into(), before.into()];
                let mut union_parts: Vec<String> = Vec::new();
                let mut p_idx = 4usize;
                let rf_rows: Vec<(String, String)> = db
                    .prepare_cached(
                        "SELECT account_id,name FROM remote_folders WHERE EXISTS(SELECT 1 FROM json_each(data,'$.roles') WHERE value='sent')",
                    )
                    .map_err(err)?
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                for (acc, name) in rf_rows {
                    let pa = format!("?{p_idx}");
                    sent_vals.push(acc.into());
                    p_idx += 1;
                    let pf = format!("?{p_idx}");
                    sent_vals.push(name.into());
                    p_idx += 1;
                    union_parts.push(format!(
                        "SELECT s.mail_id FROM sources s WHERE s.account_id={pa} AND s.folder={pf} AND s.active=1"
                    ));
                }
                let accounts: Vec<String> = db
                    .prepare_cached("SELECT id FROM accounts")
                    .map_err(err)?
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                let has_sent_row: std::collections::HashSet<String> = db
                    .prepare_cached("SELECT DISTINCT account_id FROM remote_folders WHERE name='Sent'")
                    .map_err(err)?
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<_, _>>()
                    .map_err(err)?;
                let mut extra_ids: std::collections::BTreeSet<String> =
                    std::collections::BTreeSet::new();
                match outbox_sent_mail_ids(db, &accounts)? {
                    Some(ob_ids) => extra_ids.extend(ob_ids),
                    None => sent_sql_expr.clear(),
                }
                if !sent_sql_expr.is_empty() {
                    for acc in &accounts {
                        if !has_sent_row.contains(acc) {
                            let ids: Vec<String> = db
                                .prepare_cached(
                                    "SELECT mail_id FROM search_documents WHERE account_id=?1 AND source_folder='Sent' LIMIT 501",
                                )
                                .map_err(err)?
                                .query_map([acc], |r| r.get::<_, String>(0))
                                .map_err(err)?
                                .collect::<std::result::Result<Vec<_>, _>>()
                                .map_err(err)?;
                            if ids.len() <= 500 && extra_ids.len() + ids.len() <= 500 {
                                extra_ids.extend(ids);
                            } else {
                                sent_sql_expr.clear();
                                break;
                            }
                        }
                    }
                }
                if !extra_ids.is_empty() && !sent_sql_expr.is_empty() {
                    let ph: Vec<String> = extra_ids
                        .into_iter()
                        .map(|id| {
                            let pi = format!("?{p_idx}");
                            sent_vals.push(id.into());
                            p_idx += 1;
                            pi
                        })
                        .collect();
                    union_parts.push(format!(
                        "SELECT d2.mail_id FROM search_documents d2 WHERE d2.mail_id IN ({})",
                        ph.join(",")
                    ));
                }
                if union_parts.is_empty() || sent_sql_expr.is_empty() {
                    (0, 0)
                } else {
                    let _ = &mut base_params;
                    db.query_row(
                        &format!(
                            "SELECT COALESCE(SUM(d.body_known),0), COUNT(*)
                             FROM ({}) sm
                             JOIN search_documents d ON d.mail_id=sm.mail_id
                             WHERE d.trashed=0
                               AND (?1='' OR d.account_id=?1)
                               AND (?2 IS NULL OR d.instant>=?2)
                               AND (?3 IS NULL OR d.instant<?3)",
                            union_parts.join(" UNION ")
                        ),
                        params_from_iter(sent_vals.iter()),
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(err)?
                }
            };
            if !sent_sql_expr.is_empty() {
                let known = all_known.saturating_sub(sent_known);
                let total = all_total.saturating_sub(sent_total);
                let coverage = Coverage {
                    known,
                    unknown: total.saturating_sub(known),
                };
                *self.coverage_cache.lock().map_err(err)? =
                    Some((cov_key.to_string(), revision, coverage.clone()));
                return Ok(coverage);
            }
        }
        let mut values = bindings(request, from, before, false);
        values.extend(role_filters.extra_params);
        let folder_scope = !q.remote_folder.trim().is_empty()
            && !q.account_id.trim().is_empty()
            && readable_all;
        let members_folder =
            if q.remote_folder_tree && !q.remote_folder_delimiter.is_empty() {
                "(s.folder=?9 OR substr(s.folder,1,length(?9||?14))=?9||?14)"
            } else {
                "s.folder=?9"
            };
        let listing_join = if need_listing_join {
            " JOIN message_listing listing ON listing.id=d.mail_id"
        } else {
            ""
        };
        let from_sql = if folder_scope {
            format!(
                "(SELECT DISTINCT s.mail_id AS mid FROM sources s WHERE s.account_id=?1 AND s.active=1 \
                  AND {members_folder}) m \
                 JOIN search_documents d ON d.mail_id=m.mid{listing_join}"
            )
        } else {
            format!("search_documents d{listing_join}")
        };
        let mut conds: Vec<String> = Vec::new();
        append_scalar_filter_conds(
            q,
            readable_all,
            &role_filters.sent_sql,
            &role_filters.draft_sql,
            folder_scope,
            need_listing_join,
            &mut conds,
        );
        let prefix = if role_filters.helper_ctes.is_empty() {
            String::new()
        } else {
            format!("WITH {} ", role_filters.helper_ctes.join(", "))
        };
        let where_sql = conds.join(" AND ");
        let coverage = db
            .query_row(
                &format!(
                    "{prefix}SELECT COALESCE(SUM(d.body_known),0),COUNT(*)-COALESCE(SUM(d.body_known),0)
                     FROM {from_sql}
                     WHERE {where_sql}"
                ),
                params_from_iter(values.iter()),
                |row| {
                    Ok(Coverage {
                        known: row.get(0)?,
                        unknown: row.get(1)?,
                    })
                },
            )
            .map_err(err)?;
        *self.coverage_cache.lock().map_err(err)? =
            Some((cov_key.to_string(), revision, coverage.clone()));
        Ok(coverage)
    }
    #[allow(dead_code)]
    fn read_listing<T>(
        &self,
        mode: ListMode,
        mut read: impl FnMut(&Connection, i64) -> Result<T>,
    ) -> Result<T> {
        self.read_listing_opts(mode, false, &mut read)
    }
    /// `skip_graph_rebuild` 给搜索用。同步一边写一边改 graph_revision，搜索每次
    /// 进来都会看到「投影过期」→ 删掉 27 万行 conversation_members 再全量重插，
    /// 还要抢写锁，实测把一次搜索拖到 4 秒以上。搜索结果用旧投影分组就够，
    /// 顶多新到的那几封暂时单独成组，不该为一个词的检索重建整张图。
    fn read_listing_opts<T>(
        &self,
        mode: ListMode,
        skip_graph_rebuild: bool,
        read: &mut impl FnMut(&Connection, i64) -> Result<T>,
    ) -> Result<T> {
        let mut db = self.db()?;
        // No write lock during filtering/counting/reading. If topology changed,
        // materialize once separately and then pin a new coherent WAL snapshot.
        for _ in 0..4 {
            let tx = db.transaction().map_err(err)?;
            let revision: i64 = tx
                .query_row("SELECT version FROM query_revision WHERE id=1", [], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            // 同步正在跑（或补历史）时也不重建：删 27 万行 conversation_members
            // 再全量重插要抢写锁，会把任何一次列表/搜索拖到几十秒。新到的几封
            // 暂时各自成组无所谓，同步停下之后自然会建一次。
            // 用 sweep_active 而不是 sync_progress().active：后者在每批之间被
            // 清空（clear_folder_progress 置 None），默认值是 active=false，
            // 于是批间那一瞬间进来的搜索会看到「不同步」，正好触发一次
            // 27 万行重建——实测就是这么等了 13 秒。
            // 启动后 90 秒内不重建对话图：同步还没开跑的那段时间
            // sweep_active() 是 false，首屏这一下就会被判定成「可以建」，
            // 于是 27 万行删了重插，用户面对 29 秒空白窗口（实测
            // boot.first-refresh 到 mail_page 之间整整 29 秒没有任何输出）。
            // 首屏先用现有投影渲染，重建交给同步结束后的后台。
            let warm = startup_warm();
            let graph_rev = graph_revision(&tx)?;
            let proj_rev = projection_revision(&tx)?;
            if !skip_graph_rebuild && mode == ListMode::Conversations {
                if graph_rev != proj_rev {
                    let small: bool = tx
                        .query_row("SELECT COUNT(*)<=5000 FROM messages", [], |r| r.get(0))
                        .unwrap_or(false);
                    if !crate::network::sweep_active() && !(warm && !small) {
                        drop(tx);
                        materialize_graph(&db)?;
                        continue;
                    }
                }
                // 即使处于启动预热期、全夹同步期，或旧版曾因 long_references>3 把某封回信
                // 存成孤立单封，每个修订号做一次亚毫秒级自愈，确保列表立刻显示真实会话数。
                if self
                    .healed_graph_revision
                    .load(std::sync::atomic::Ordering::Acquire)
                    != proj_rev
                {
                    drop(tx);
                    if self.heal_recent_unlinked_singletons(proj_rev)? {
                        continue;
                    }
                    let tx = db.transaction().map_err(err)?;
                    return read(&tx, revision);
                }
            }
            return read(&tx, revision);
        }
        Err("邮件列表持续变化，请刷新后重试".into())
    }
}

fn apply_latest_conversation_previews(
    tx: &Connection,
    messages: &mut [Mail],
    trashed: i64,
) -> Result<()> {
    let mut roots: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for m in messages.iter() {
        if m.conversation_count > 1
            && !m.conversation_id.is_empty()
            && seen.insert(m.conversation_id.clone())
        {
            roots.push(m.conversation_id.clone());
        }
    }
    if roots.is_empty() {
        return Ok(());
    }
    let mut stmt = tx
        .prepare_cached(
            "SELECT COALESCE(json_extract(ml.data,'$.preview'),'')
             FROM conversation_members cm
             JOIN message_listing ml ON ml.id=cm.mail_id
             WHERE cm.root=?1
               AND cm.trashed=?2
               AND lower(cm.source_folder) != 'drafts'
               AND NOT EXISTS (
                 SELECT 1 FROM remote_folders rf,
                   json_each(COALESCE(json_extract(rf.data,'$.roles'),'[]')) r
                 WHERE rf.account_id=cm.account_id
                   AND rf.name=cm.source_folder
                   AND r.value='drafts'
               )
             ORDER BY cm.instant DESC, cm.mail_id DESC
             LIMIT 3",
        )
        .map_err(err)?;
    let mut latest_by_root: std::collections::HashMap<String, String> =
        std::collections::HashMap::with_capacity(roots.len());
    for root in roots {
        let mut rows = stmt.query(params![root, trashed]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let preview: String = row.get(0).map_err(err)?;
            let clean = Store::tidy_preview(&preview);
            if !clean.is_empty() {
                latest_by_root.insert(root, clean);
                break;
            }
        }
    }
    for m in messages.iter_mut() {
        if m.conversation_count > 1 {
            if let Some(latest) = latest_by_root.get(&m.conversation_id) {
                m.preview = latest.clone();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 无头基准：拿真实库的副本跑 mail_page，不碰任何窗口。
    /// 用法：ANSER_BENCH_DIR=<副本目录> cargo test --release bench_real_search -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_real_search() {
        let root = std::path::PathBuf::from(
            std::env::var("ANSER_BENCH_DIR").expect("需要 ANSER_BENCH_DIR"),
        );
        let store = Store::new(root).expect("打开库");
        // 先把投影建好（老库的 last_instant 是空的，否则快路径不生效）。
        if let Ok(db) = store.db() {
            let _ = materialize_graph(&db);
        }
        // 具体文件夹路径：爹地点 Jevon 走的就是这条。
        // ANSER_BENCH_REMOTE_FOLDER = 侧栏服务器文件夹（快路径只看 remote_folder）；
        // ANSER_BENCH_FOLDER 是本地文件夹，走的是通用路径，别拿来冒充服务器夹。
        if let Ok(folder) = std::env::var("ANSER_BENCH_FOLDER") {
            for round in 0..2 {
                let mut fq = crate::tests::query();
                if let Ok(remote) = std::env::var("ANSER_BENCH_REMOTE_FOLDER") {
                    // 侧栏服务器文件夹：folder 必须为空，否则 folder_scan_scope
                    // 直接拒绝（那是本地文件夹的维度）。
                    fq.folder = String::new();
                    fq.remote_folder = remote;
                    fq.view = "remote".into();
                } else {
                    fq.folder = folder.clone();
                }
                // App 里切文件夹是带账号的（选中某个账号），bench 必须照抄，
                // 否则测的是「全部账号」这个 App 永远不会走的路径。
                if let Ok(acc) = std::env::var("ANSER_BENCH_ACCOUNT") {
                    fq.account_id = acc;
                }
                let freq = PageRequest {
                    query: fq,
                    cursor: String::new(),
                    date_from: String::new(),
                    date_before: String::new(),
                };
                // 打出实际走的分支：folder_fast_path=true 才是侧栏点文件夹走的
                // 专用路径（top_roots 是通用会话路径，两者不是一回事）。
                let sql = units(&freq, true);
                println!(
                    "BENCH folder#{round} folder_fast_path={} sql_has_top_roots={}",
                    folder_scan_scope(&freq, true).is_some(),
                    sql.contains("top_roots")
                );
                if std::env::var("ANSER_BENCH_SQL").is_ok() {
                    println!("SQL>>>{sql}<<<");
                }
                let started = std::time::Instant::now();
                let result = store.mail_page(&freq);
                match &result {
                    Ok(_) => println!("BENCH folder#{round} {:?} ok", started.elapsed()),
                    Err(e) => println!("BENCH folder#{round} {:?} ERR {e}", started.elapsed()),
                }
            }
        }
        // 空词 = 全部邮件（无搜索、无筛选）。
        let words =
            std::env::var("ANSER_BENCH_WORDS").unwrap_or_else(|_| ",Nor,MERSIN,terramar".into());
        // 每项跑两轮：第一轮含冷启动（页缓存空），第二轮才是稳态。
        // ANSER_BENCH_VIEW 默认 local（测试夹具口径）；爹地实际搜索走 all，
        // 复跑真实慢查询必须显式传 all，否则测到的是筛选后的 25k 行。
        let view = std::env::var("ANSER_BENCH_VIEW").unwrap_or_else(|_| "local".into());
        for word in words.split(',').flat_map(|w| [w, w]) {
            let mut q = crate::tests::query();
            q.view = view.clone();
            // 复跑「在某个服务器文件夹里搜索」时必须带上同一范围：探针测到的
            // 8.8 秒就是夹内搜索（0 行），不带 remote_folder 只是全局搜索。
            if let Ok(remote) = std::env::var("ANSER_BENCH_REMOTE_FOLDER") {
                q.remote_folder = remote;
                if let Ok(acc) = std::env::var("ANSER_BENCH_ACCOUNT") {
                    q.account_id = acc;
                }
            }
            q.search = word.to_string();
            let request = PageRequest {
                query: q,
                cursor: String::new(),
                date_from: String::new(),
                date_before: String::new(),
            };
            let started = std::time::Instant::now();
            let result = store.mail_page(&request);
            match &result {
                Ok(page) => println!(
                    "BENCH [{}] {} {:?} matched={} rows={} ok",
                    view,
                    word,
                    started.elapsed(),
                    page.snapshot.matched,
                    page.snapshot.messages.len()
                ),
                Err(e) => println!("BENCH [{}] {} {:?} ERR {e}", view, word, started.elapsed()),
            }
        }
    }
    use crate::{
        archive,
        tests::{account, query, raw},
    };
    use std::collections::HashSet;

    fn seed(size: usize) -> (tempfile::TempDir, Store) {
        seed_with_distribution(size, false)
    }
    fn seed_with_distribution(size: usize, realistic: bool) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        let (base, _, _) = archive::parse(&raw(), &a, "INBOX").unwrap();
        let mut db = store.db().unwrap();
        let tx = db.transaction().unwrap();
        {
            let mut insert=tx.prepare("INSERT INTO messages(id,account_id,hash,data,parser_version) VALUES(?1,?2,?3,?4,?5)").unwrap();
            let mut source=tx.prepare("INSERT INTO sources(account_id,folder,remote_id,mail_id) VALUES(?1,'INBOX',?2,?3)").unwrap();
            for i in 0..size {
                let mut m = base.clone();
                m.id = format!("fictional-{i:05}");
                m.hash = format!("synthetic-{i}");
                m.message_id = format!("<row-{i}@example.com>");
                m.references = if i > 0 && i % 10 == 0 {
                    vec![format!("<row-{}@example.com>", i - 1)]
                } else {
                    vec![]
                };
                m.date = if i == size - 1 {
                    String::new()
                } else {
                    "2026-10-10T19:53:37.001+08:00".into()
                };
                m.is_read = i % 3 == 0;
                m.starred = i % 5 == 0;
                m.has_attachments = i % 7 == 0;
                m.local_folder = if i % 2 == 0 { "Keep" } else { "全部存档" }.into();
                if realistic {
                    m.saved_locally = i % 3 != 0;
                    m.subject = if i % 1000 == 0 {
                        format!("稀有预算审核 {i}")
                    } else {
                        format!("项目通知 {i}")
                    };
                    m.sender = format!("Example {} <person{}@example.com>", i % 20, i % 20);
                    m.body =
                        if m.saved_locally {
                            "仅用于性能测量的虚构项目说明，不含真实邮箱内容。"
                                .repeat(if i % 100 == 1 { 500 } else { 25 })
                        } else {
                            String::new()
                        };
                    if i % 1000 == 0 && m.saved_locally {
                        m.body.push_str(" 稀有正文检索标记");
                    }
                    m.size = m.body.len() as u64 + 400 + if m.has_attachments { 512000 } else { 0 };
                    m.date = if i % 97 == 0 {
                        String::new()
                    } else {
                        (chrono::DateTime::parse_from_rfc3339("2026-10-10T19:53:37+08:00").unwrap()
                            - chrono::Duration::minutes(i as i64))
                        .to_rfc3339()
                    };
                }
                insert
                    .execute(params![
                        m.id,
                        a.id,
                        m.hash,
                        serde_json::to_string(&m).unwrap(),
                        archive::PARSER_VERSION
                    ])
                    .unwrap();
                source
                    .execute(params![a.id, format!("7:{i}"), m.id])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        // 夹具代表「同步已完成」的库：显式建好对话图，避免分页测试依赖
        // 进程启动 90 秒的预热窗口（那会让同一批测试随运行时长时红时绿）。
        materialize_graph(&store.db().unwrap()).unwrap();
        (dir, store)
    }
    fn request(mode: ListMode, size: u32) -> PageRequest {
        PageRequest {
            query: Query {
                list_mode: mode,
                limit: size,
                ..query()
            },
            cursor: String::new(),
            date_from: String::new(),
            date_before: String::new(),
        }
    }
    #[test]
    fn cursor_instant_json_round_trips_without_losing_a_ulp() {
        // 真实库里存在 2461376.6283680555 这类 instant。serde_json 默认的
        // 快速浮点解析会差 1 ULP，解码后的游标锚点就和 SQLite 里的 REAL
        // 对不上，翻到第 7 页报「分页位置无效」。Cargo 已启用
        // float_roundtrip，这里把边界值钉死。
        for value in [
            2461376.6283680555_f64,
            2461376.6283680554,
            1796629486.1234567,
            1.0000000000000002,
            0.1,
        ] {
            let encoded = serde_json::to_vec(&Some(value)).unwrap();
            let decoded: Option<f64> = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(
                decoded.unwrap().to_bits(),
                value.to_bits(),
                "json round trip changed {value:?}"
            );
        }
    }
    #[test]
    fn awkward_instants_page_across_cursor_boundaries() {
        let (_dir, store) = seed(3);
        let db = store.db().unwrap();
        db.execute_batch(
            "UPDATE search_documents SET instant=2461376.6283680555
                 WHERE mail_id=(SELECT id FROM message_listing ORDER BY id LIMIT 1);
             UPDATE search_documents SET instant=2461376.6283680554
                 WHERE mail_id=(SELECT id FROM message_listing ORDER BY id LIMIT 1 OFFSET 1);
             UPDATE search_documents SET instant=2461376.6283680556
                 WHERE mail_id=(SELECT id FROM message_listing ORDER BY id LIMIT 1 OFFSET 2);",
        )
        .unwrap();
        materialize_graph(&db).unwrap();
        let expected: Vec<String> = independent_ids(
            &db,
            "SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
             WHERE d.trashed=0 ORDER BY d.instant DESC,ml.id ASC",
        );
        assert_eq!(expected.len(), 3);
        for limit in [1, 2] {
            assert_full_page_matches(&store, request(ListMode::Messages, limit), expected.clone());
        }
    }
    #[test]
    fn stats_cache_tracks_multi_account_folder_read_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        let mut b = a.clone();
        b.id = "fictional-second".into();
        b.email = "second@example.com".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        for acc in [&a, &b] {
            store
                .save_remote_folders(&acc.id, &[folder(acc, "INBOX")])
                .unwrap();
        }
        store.ingest(&a, "INBOX", "7:1", &raw(), false).unwrap();
        let other = String::from_utf8(raw())
            .unwrap()
            .replace("Project invoice", "Second fictional invoice")
            .into_bytes();
        store.ingest(&b, "INBOX", "8:1", &other, false).unwrap();
        let r = request(ListMode::Messages, 20);
        let count = |page: &Page, acc: &str| {
            page.snapshot
                .remote_folder_unread
                .iter()
                .find(|v| v.account_id == acc && v.name == "INBOX")
                .unwrap()
                .tree
        };
        let first = store.mail_page(&r).unwrap();
        assert_eq!((count(&first, &a.id), count(&first, &b.id)), (1, 1));
        let mail = first
            .snapshot
            .messages
            .iter()
            .find(|m| m.account_id == a.id)
            .unwrap();
        store.change_mail(&mail.id, "read", "true").unwrap();
        let second = store.mail_page(&r).unwrap();
        assert_eq!((count(&second, &a.id), count(&second, &b.id)), (0, 1));
        store.change_mail(&mail.id, "read", "false").unwrap();
        let third = store.mail_page(&r).unwrap();
        assert_eq!((count(&third, &a.id), count(&third, &b.id)), (1, 1));
    }
    #[test]
    fn stats_cache_tracks_quarantine_and_remote_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        let mut b = a.clone();
        b.id = "fictional-second".into();
        b.email = "second@example.com".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        for acc in [&a, &b] {
            store
                .save_remote_folders(&acc.id, &[folder(acc, "INBOX")])
                .unwrap();
        }
        store.ingest(&a, "INBOX", "7:1", &raw(), false).unwrap();
        let other = String::from_utf8(raw())
            .unwrap()
            .replace("Project invoice", "Second fictional invoice")
            .into_bytes();
        store.ingest(&b, "INBOX", "8:1", &other, false).unwrap();
        let r = request(ListMode::Messages, 20);
        let count = |page: &Page, acc: &str| {
            page.snapshot
                .remote_folder_unread
                .iter()
                .find(|v| v.account_id == acc && v.name == "INBOX")
                .unwrap()
                .tree
        };
        let first = store.mail_page(&r).unwrap();
        assert_eq!((count(&first, &a.id), count(&first, &b.id)), (1, 1));
        let db = store.db().unwrap();
        db.execute(
            "INSERT INTO folder_health VALUES(?1,'INBOX','fictional-identity','fictional isolation','now','{}')",
            [&a.id],
        )
        .unwrap();
        let isolated = store.mail_page(&r).unwrap();
        assert_eq!(
            (count(&isolated, &a.id), count(&isolated, &b.id)),
            (0, 1),
            "quarantine must affect only the selected account"
        );
        db.execute(
            "DELETE FROM folder_health WHERE account_id=?1 AND folder='INBOX'",
            [&a.id],
        )
        .unwrap();
        let restored = store.mail_page(&r).unwrap();
        assert_eq!((count(&restored, &a.id), count(&restored, &b.id)), (1, 1));
        store.reconcile_folder(&a.id, "INBOX", &[]).unwrap();
        let removed = store.mail_page(&r).unwrap();
        assert_eq!(
            (count(&removed, &a.id), count(&removed, &b.id)),
            (0, 1),
            "remote deletion must preserve the other account"
        );
    }
    /// 一条命令复跑的独立全集对照：先用纯 SQL 重建「全文/分页都不设上限」
    /// 的期望集合，再实际调用 Store::mail_page 翻到 next_cursor=None 逐项比对。
    fn independent_ids(db: &rusqlite::Connection, sql: &str) -> Vec<String> {
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }
    fn assert_full_page_matches(store: &Store, request: PageRequest, expected: Vec<String>) {
        let actual: Vec<String> = all(store, request.clone())
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(actual.len(), expected.len(), "paged count differs");
        assert_eq!(actual, expected, "paged ordered ids differ");
    }
    #[test]
    fn every_scope_pages_the_complete_independent_projection() {
        let (_dir, store) = seed(401);
        let db = store.db().unwrap();
        materialize_graph(&db).unwrap();
        // 全局消息模式：同样 401 封，全部导出。
        let messages = independent_ids(
            &db,
            "SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
             WHERE d.trashed=0 ORDER BY d.instant DESC,ml.id ASC",
        );
        assert!(messages.len() > 300);
        assert_full_page_matches(&store, request(ListMode::Messages, 37), messages);
        // 账号范围（消息模式）。
        let account_messages = independent_ids(
            &db,
            "SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
             WHERE d.account_id='test-account' AND d.trashed=0 ORDER BY d.instant DESC,ml.id ASC",
        );
        let mut by_account = request(ListMode::Messages, 41);
        by_account.query.account_id = "test-account".into();
        assert_full_page_matches(&store, by_account, account_messages);
        // 本地文件夹范围（消息 + 对话两种模式）。
        let folder_messages = independent_ids(
            &db,
            "SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
             WHERE d.local_folder='Keep' AND d.trashed=0 ORDER BY d.instant DESC,ml.id ASC",
        );
        let mut by_folder = request(ListMode::Messages, 29);
        by_folder.query.folder = "Keep".into();
        assert!(folder_messages.len() > 100);
        assert_full_page_matches(&store, by_folder.clone(), folder_messages);
        let folder_conversations = independent_ids(
            &db,
            "WITH eligible AS (
                 SELECT listing.id,d.instant,cm.root FROM search_documents d
                 JOIN message_listing listing ON listing.id=d.mail_id
                 JOIN conversation_members cm ON cm.mail_id=listing.id
                 WHERE d.local_folder='Keep' AND d.trashed=0)
             SELECT e.id FROM eligible e WHERE e.id=(SELECT e2.id FROM eligible e2
                 WHERE e2.root=e.root ORDER BY e2.instant DESC,e2.id ASC LIMIT 1)
             ORDER BY e.instant DESC,e.id ASC",
        );
        by_folder.query.list_mode = ListMode::Conversations;
        assert!(folder_conversations.len() > 100);
        assert_full_page_matches(&store, by_folder, folder_conversations);
        // 筛选组合：未读、星标、附件（消息模式）。
        for (label, column) in [
            ("unread", "d.is_read=0"),
            ("starred", "d.starred=1"),
            ("attachments", "d.has_attachments=1"),
        ] {
            let expected = independent_ids(
                &db,
                &format!("SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
                          WHERE {column} AND d.trashed=0 ORDER BY d.instant DESC,ml.id ASC"),
            );
            assert!(expected.len() > 30, "{label} fixture too small");
            let mut filtered = request(ListMode::Messages, 23);
            if column.contains("is_read") {
                filtered.query.unread_only = true;
            } else if column.contains("starred") {
                filtered.query.starred_only = true;
            } else {
                filtered.query.attachments_only = true;
            }
            assert_full_page_matches(&store, filtered, expected);
        }
    }
    #[test]
    fn multi_account_same_folder_and_cross_folder_threads_page_the_full_projection() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        let mut b = a.clone();
        b.id = "fictional-second".into();
        b.email = "second@example.com".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        for acc in [&a, &b] {
            store
                .save_remote_folders(&acc.id, &[folder(acc, "INBOX"), folder(acc, "Archive")])
                .unwrap();
        }
        let thread_first = b"From: alice@example.com\r\nTo: test@example.com\r\nSubject: Thread root\r\nMessage-ID: <thread-root@example.com>\r\nDate: Thu, 1 Oct 2026 08:00:00 +0800\r\n\r\nRoot";
        let thread_reply = b"From: alice@example.com\r\nTo: test@example.com\r\nSubject: Re: Thread root\r\nMessage-ID: <thread-reply@example.com>\r\nIn-Reply-To: <thread-root@example.com>\r\nReferences: <thread-root@example.com>\r\nDate: Thu, 1 Oct 2026 09:00:00 +0800\r\n\r\nReply";
        store
            .ingest(&a, "INBOX", "1:1", thread_first, false)
            .unwrap();
        store
            .ingest(&a, "Archive", "1:2", thread_reply, false)
            .unwrap();
        for i in 0..320 {
            let bytes = String::from_utf8(raw())
                .unwrap()
                .replace(
                    "Project invoice",
                    &format!(
                        "Fictional {} invoice {i}",
                        if i % 2 == 0 { "second" } else { "first" }
                    ),
                )
                .into_bytes();
            let acc = if i % 2 == 0 { &b } else { &a };
            store
                .ingest(
                    acc,
                    "INBOX",
                    &format!("{}:{i}", acc.id.len()),
                    &bytes,
                    false,
                )
                .unwrap();
        }
        let db = store.db().unwrap();
        materialize_graph(&db).unwrap();
        let thread_root: String = db
            .query_row(
                "SELECT id FROM message_listing WHERE json_extract(data,'$.messageId')='<thread-root@example.com>'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // 两个账号的同名 INBOX：全局页必须同时覆盖两个账号，不能只取最近 300。
        let expected = independent_ids(
            &db,
            "SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id
             WHERE d.saved_locally=1 AND d.trashed=0 AND EXISTS(
                 SELECT 1 FROM sources s WHERE s.mail_id=ml.id AND s.folder='INBOX' AND s.active=1
                 AND NOT EXISTS(SELECT 1 FROM folder_health h WHERE h.account_id=s.account_id AND h.folder=s.folder))
             ORDER BY d.instant DESC,ml.id ASC",
        );
        let mut remote = request(ListMode::Messages, 64);
        remote.query.view = "all".into();
        remote.query.remote_folder = "INBOX".into();
        assert!(expected.len() > 300);
        assert_full_page_matches(&store, remote.clone(), expected);
        // 同一对话横跨 INBOX 与 Archive：切 INBOX 仍要保留这个对话，
        // 并且只出现一次（最新一封作为代表）。
        let thread_expected = independent_ids(
            &db,
            "WITH eligible AS (
                 SELECT listing.id,d.instant,cm.root FROM search_documents d
                 JOIN message_listing listing ON listing.id=d.mail_id
                 JOIN conversation_members cm ON cm.mail_id=listing.id
                 WHERE d.trashed=0 AND EXISTS(
                     SELECT 1 FROM sources s WHERE s.mail_id=listing.id AND s.folder='INBOX' AND s.active=1))
             SELECT e.id FROM eligible e WHERE e.id=(SELECT e2.id FROM eligible e2
                 WHERE e2.root=e.root ORDER BY e2.instant DESC,e2.id ASC LIMIT 1)
             ORDER BY e.instant DESC,e.id ASC",
        );
        remote.query.list_mode = ListMode::Conversations;
        assert_full_page_matches(&store, remote, thread_expected.clone());
        assert!(
            thread_expected.contains(&thread_root),
            "cross-folder thread representative must survive the INBOX scope"
        );
    }
    /// 老归档夹（本夹邮件整体很旧）在通用路径上要从全库最新一封往下扫穿
    /// 几十万行才凑够 200 个对话；文件夹专用路径必须给出同一份有序全集。
    /// 这里同时覆盖：跨夹对话（主来源在别处、次级来源在本夹）与多页游标。
    #[test]
    fn archive_folder_fast_path_matches_independent_projection() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        store
            .save_remote_folders(&a.id, &[folder(&a, "INBOX"), folder(&a, "ArchiveOld")])
            .unwrap();
        let inbox_base = archive::parse(&raw(), &a, "INBOX").unwrap().0;
        let mut db = store.db().unwrap();
        let tx = db.transaction().unwrap();
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO messages(id,account_id,hash,data,parser_version) \
                     VALUES(?1,?2,?3,?4,?5)",
                )
                .unwrap();
            let mut source = tx
                .prepare(
                    "INSERT INTO sources(account_id,folder,remote_id,mail_id) \
                     VALUES(?1,?2,?3,?4)",
                )
                .unwrap();
            let mut put = |seq: usize, folder: &str, date: String, extra_source: Option<&str>| {
                let mut m = inbox_base.clone();
                m.id = format!("fictional-archive-{seq:05}");
                m.hash = format!("synthetic-archive-{seq}");
                m.message_id = format!("<archive-{seq}@example.com>");
                m.references = vec![];
                m.date = date;
                m.saved_locally = true;
                m.subject = format!("虚构归档通知 {seq}");
                insert
                    .execute(params![
                        m.id,
                        a.id,
                        m.hash,
                        serde_json::to_string(&m).unwrap(),
                        archive::PARSER_VERSION
                    ])
                    .unwrap();
                source
                    .execute(params![a.id, folder, format!("9:{seq}"), m.id])
                    .unwrap();
                if let Some(other) = extra_source {
                    source
                        .execute(params![a.id, other, format!("8:{seq}"), m.id])
                        .unwrap();
                }
            };
            // 400 封近期 INBOX，320 封 2025 年的 ArchiveOld，另有一封跨夹邮件
            // （主来源 INBOX、次级来源 ArchiveOld）插在两个区间之间。
            for i in 0..400 {
                put(
                    i,
                    "INBOX",
                    format!("2026-10-{:02}T{:02}:30:00+08:00", 1 + i / 24, i % 24),
                    None,
                );
            }
            for i in 0..320 {
                put(
                    400 + i,
                    "ArchiveOld",
                    format!("2025-01-{:02}T{:02}:00:00+08:00", 1 + i / 24, i % 24),
                    None,
                );
            }
            put(
                900,
                "INBOX",
                "2025-06-01T09:00:00+08:00".into(),
                Some("ArchiveOld"),
            );
        }
        tx.commit().unwrap();
        materialize_graph(&store.db().unwrap()).unwrap();
        let db = store.db().unwrap();
        let mut scoped = request(ListMode::Conversations, 37);
        scoped.query.account_id = a.id.clone();
        scoped.query.remote_folder = "ArchiveOld".into();
        scoped.query.view = "all".into();
        assert!(
            folder_scan_scope(&scoped, true).is_some(),
            "fixture must exercise the folder fast path"
        );
        let expected = independent_ids(
            &db,
            "WITH eligible AS (\n                 SELECT listing.id,d.instant,cm.root FROM search_documents d\n                 JOIN message_listing listing ON listing.id=d.mail_id\n                 JOIN conversation_members cm ON cm.mail_id=listing.id\n                 WHERE d.trashed=0 AND d.saved_locally=1 AND EXISTS(\n                     SELECT 1 FROM sources s WHERE s.mail_id=listing.id AND s.folder='ArchiveOld' AND s.active=1\n                     AND NOT EXISTS(SELECT 1 FROM folder_health h WHERE h.account_id=s.account_id AND h.folder=s.folder)))\n             SELECT e.id FROM eligible e WHERE e.id=(SELECT e2.id FROM eligible e2\n                 WHERE e2.root=e.root ORDER BY e2.instant DESC,e2.id ASC LIMIT 1)\n             ORDER BY e.instant DESC,e.id ASC",
        );
        assert_eq!(expected.len(), 321, "fixture projection size");
        assert_full_page_matches(&store, scoped.clone(), expected.clone());
        // 跨夹那一封必须在 ArchiveOld 范围里露面，且只出现一次。
        assert!(expected.contains(&"fictional-archive-00900".to_string()));
        // 时间范围叠加也不能破坏有序全集。
        let mut ranged = scoped.clone();
        ranged.date_from = "2025-01-02T00:00:00+08:00".into();
        ranged.date_before = "2025-01-10T00:00:00+08:00".into();
        let ranged_expected = independent_ids(
            &db,
            "WITH eligible AS (\n                 SELECT listing.id,d.instant,cm.root FROM search_documents d\n                 JOIN message_listing listing ON listing.id=d.mail_id\n                 JOIN conversation_members cm ON cm.mail_id=listing.id\n                 WHERE d.trashed=0 AND d.saved_locally=1 AND d.instant>=2460677.1666666665 AND d.instant<2460685.1666666665\n                 AND EXISTS(SELECT 1 FROM sources s WHERE s.mail_id=listing.id AND s.folder='ArchiveOld' AND s.active=1))\n             SELECT e.id FROM eligible e WHERE e.id=(SELECT e2.id FROM eligible e2\n                 WHERE e2.root=e.root ORDER BY e2.instant DESC,e2.id ASC LIMIT 1)\n             ORDER BY e.instant DESC,e.id ASC",
        );
        assert!(ranged_expected.len() > 50);
        assert_full_page_matches(&store, ranged, ranged_expected);
    }
    #[test]
    fn conversation_fast_path_orders_cross_folder_ties_and_null_instant() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        let mut b = a.clone();
        b.id = "fictional-second".into();
        b.email = "second@example.com".into();
        store.save_account(&a).unwrap();
        store.save_account(&b).unwrap();
        for acc in [&a, &b] {
            store
                .save_remote_folders(&acc.id, &[folder(acc, "INBOX"), folder(acc, "Archive")])
                .unwrap();
        }
        // One thread split across INBOX (older root) and Archive (newer reply).
        let thread_first = b"From: alice@example.com\r\nTo: test@example.com\r\nSubject: Split thread\r\nMessage-ID: <split-root@example.com>\r\nDate: Thu, 1 Oct 2026 08:00:00 +0800\r\n\r\nRoot";
        let thread_reply = b"From: alice@example.com\r\nTo: test@example.com\r\nSubject: Re: Split thread\r\nMessage-ID: <split-reply@example.com>\r\nIn-Reply-To: <split-root@example.com>\r\nReferences: <split-root@example.com>\r\nDate: Thu, 1 Oct 2026 09:00:00 +0800\r\n\r\nReply";
        store
            .ingest(&a, "INBOX", "1:1", thread_first, false)
            .unwrap();
        store
            .ingest(&a, "Archive", "1:2", thread_reply, false)
            .unwrap();
        // Fillers across two accounts sharing the folder name INBOX.
        for i in 0..300 {
            let bytes = String::from_utf8(raw())
                .unwrap()
                .replace("Project invoice", &format!("Fictional filler {i}"))
                .into_bytes();
            let acc = if i % 2 == 0 { &b } else { &a };
            store
                .ingest(
                    acc,
                    "INBOX",
                    &format!("{}:{i}", acc.id.len()),
                    &bytes,
                    false,
                )
                .unwrap();
        }
        let db = store.db().unwrap();
        // 30 exact ties and one NULL date exercise the ordering edge cases.
        db.execute_batch(
            // 只给填充邮件制造同 instant 的撞车，别把跨文件夹线程的两封
                 // 也压成同一个时间戳——那样代表邮件由 id 决定，测不到线程语义。
                 "UPDATE search_documents SET instant=2460100.5
                 WHERE rowid IN (SELECT rowid FROM search_documents
                     WHERE mail_id NOT IN (SELECT id FROM message_listing
                         WHERE json_extract(data,'$.messageId') IN ('<split-root@example.com>','<split-reply@example.com>'))
                     ORDER BY rowid LIMIT 30);
             UPDATE search_documents SET instant=NULL
                 WHERE mail_id=(SELECT mail_id FROM search_documents ORDER BY rowid DESC LIMIT 1);",
        )
        .unwrap();
        materialize_graph(&db).unwrap();
        let expected: Vec<String> = independent_ids(
            &db,
            "WITH eligible AS (
                 SELECT listing.id,d.instant,cm.root FROM search_documents d
                 JOIN message_listing listing ON listing.id=d.mail_id
                 JOIN conversation_members cm ON cm.mail_id=d.mail_id
                 WHERE d.trashed=0),
             ranked AS (SELECT id,instant,root,
                 ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC,id ASC) AS n FROM eligible)
             SELECT r.id FROM ranked r JOIN conversation_counts c ON c.root=r.root AND c.trashed=0
             WHERE n=1 ORDER BY r.instant DESC,r.id ASC",
        );
        assert!(
            expected.len() > 200,
            "fixture too small: {}",
            expected.len()
        );
        let mut r = request(ListMode::Conversations, 37);
        r.query.view = "all".into();
        let first = store.mail_page(&r).unwrap();
        assert!(
            !first.total_pending,
            "all-conversations total is materialized"
        );
        assert_eq!(first.snapshot.matched, expected.len() as u64);
        let actual: Vec<String> = all(&store, r).into_iter().map(|m| m.id).collect();
        assert_eq!(
            actual, expected,
            "fast path must match the legacy projection"
        );
        // The cross-folder thread appears once, represented by its newest mail.
        let reply_id: String = db
            .query_row(
                "SELECT id FROM message_listing WHERE json_extract(data,'$.messageId')='<split-reply@example.com>'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(actual.contains(&reply_id));
        let mut roots = HashSet::new();
        for mail in all(&store, request(ListMode::Conversations, 37)) {
            assert!(
                roots.insert(mail.conversation_id.clone()),
                "root appeared twice"
            );
        }
    }
    #[test]
    fn conversation_cursor_pages_every_root_once_without_repeats() {
        let (_dir, store) = seed(900);
        let db = store.db().unwrap();
        materialize_graph(&db).unwrap();
        let expected: Vec<String> = independent_ids(
            &db,
            "WITH eligible AS (
                 SELECT listing.id,d.instant,cm.root FROM search_documents d
                 JOIN message_listing listing ON listing.id=d.mail_id
                 JOIN conversation_members cm ON cm.mail_id=d.mail_id
                 WHERE d.trashed=0),
             ranked AS (SELECT id,instant,root,
                 ROW_NUMBER() OVER(PARTITION BY root ORDER BY instant DESC,id ASC) AS n FROM eligible)
             SELECT r.id FROM ranked r JOIN conversation_counts c ON c.root=r.root AND c.trashed=0
             WHERE n=1 ORDER BY r.instant DESC,r.id ASC",
        );
        let mut r = request(ListMode::Conversations, 11);
        r.query.view = "all".into();
        let mut seen_roots = HashSet::new();
        let mut ids = Vec::new();
        let mut pages = 0;
        loop {
            let page = store.mail_page(&r).unwrap();
            pages += 1;
            for mail in &page.snapshot.messages {
                assert!(
                    seen_roots.insert(mail.conversation_id.clone()),
                    "conversation root {} repeated on page {}",
                    mail.conversation_id,
                    pages
                );
                ids.push(mail.id.clone());
            }
            match page.next_cursor {
                Some(cursor) => r.cursor = cursor,
                None => break,
            }
        }
        assert!(pages > 10, "expected deep pagination, got {pages} pages");
        assert_eq!(
            ids, expected,
            "deep cursor pagination must not miss or repeat"
        );
    }
    #[test]
    fn quarantine_change_bumps_revision_and_resets_conversation_cursor() {
        let (_dir, store) = seed(200);
        let mut r = request(ListMode::Conversations, 40);
        r.query.view = "all".into();
        let first = store.mail_page(&r).unwrap();
        assert!(!first.total_pending);
        let before_revision = first.revision;
        let before_total = first.snapshot.matched;
        r.cursor = first.next_cursor.clone().unwrap_or_default();
        let a = account();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO folder_health VALUES(?1,'INBOX','fid','isolation','now','{}')",
                [&a.id],
            )
            .unwrap();
        let after = store.mail_page(&r).unwrap();
        assert!(after.revision > before_revision, "revision must advance");
        assert!(after.reset, "a cursor from before quarantine must reset");
        assert!(after.snapshot.matched <= before_total);
    }
    #[test]
    #[ignore = "manual real-library measurement; ANSER_BENCH_DIR points at a .backup copy"]
    fn bench_real_store_scale() {
        let root = std::path::PathBuf::from(
            std::env::var("ANSER_BENCH_DIR").expect("需要 ANSER_BENCH_DIR"),
        );
        let opened = std::time::Instant::now();
        let store = Store::new(root).expect("打开库");
        println!("real open={}ms", opened.elapsed().as_millis());
        let mut db = store.db().unwrap();
        let (messages, docs, members, threads): (i64, i64, i64, i64) = db
            .query_row(
                "SELECT (SELECT COUNT(*) FROM messages),(SELECT COUNT(*) FROM search_documents),
                        (SELECT COUNT(*) FROM conversation_members),(SELECT COUNT(*) FROM conversation_counts)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        let (graph_rev, projection_rev): (i64, i64) = db
            .query_row(
                "SELECT (SELECT version FROM conversation_revision WHERE id=1),
                        (SELECT revision FROM graph_projection WHERE id=1)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        println!(
            "real messages={messages} docs={docs} members={members} conversations={threads} graph_rev={graph_rev} projection_rev={projection_rev}"
        );
        for mode in [ListMode::Messages, ListMode::Conversations] {
            let mut r = request(mode, 200);
            r.query.view = "all".into();
            for round in 1..=3 {
                let started = std::time::Instant::now();
                let page = store.mail_page(&r).unwrap();
                println!(
                    "real {mode:?} page#{round}={}ms returned={} matched={} total={} coverage=({},{})",
                    started.elapsed().as_millis(),
                    page.snapshot.messages.len(),
                    page.snapshot.matched,
                    page.snapshot.stats.total,
                    page.body_coverage.known,
                    page.body_coverage.unknown
                );
            }
        }
        let mut r = request(ListMode::Conversations, 200);
        r.query.view = "all".into();
        let first = store.mail_page(&r).unwrap();
        r.cursor = first.next_cursor.clone().unwrap_or_default();
        let started = std::time::Instant::now();
        let second = store.mail_page(&r).unwrap();
        println!(
            "real Conversations page2={}ms returned={} matched={}",
            started.elapsed().as_millis(),
            second.snapshot.messages.len(),
            second.snapshot.matched
        );
        let mut search = request(ListMode::Messages, 200);
        search.query.view = "all".into();
        search.query.search = "invoice".into();
        search.query.search_field = "body".into();
        let started = std::time::Instant::now();
        let page = store.mail_page(&search).unwrap();
        println!(
            "real search invoice first={}ms matched={} coverage=({},{})",
            started.elapsed().as_millis(),
            page.snapshot.matched,
            page.body_coverage.known,
            page.body_coverage.unknown
        );
        for iteration in 1..=3 {
            db.execute("UPDATE query_revision SET version=version+1 WHERE id=1", [])
                .unwrap();
            let tx = db.transaction().unwrap();
            let started = std::time::Instant::now();
            let snap = store.snapshot_metadata(&tx, vec![], 0, false).unwrap();
            println!(
                "real counter_compute#{iteration}={}ms total={} unread={}",
                started.elapsed().as_millis(),
                snap.stats.total,
                snap.stats.unread
            );
            let started = std::time::Instant::now();
            let _ = store.snapshot_metadata(&tx, vec![], 0, false).unwrap();
            println!(
                "real counter_cached#{iteration}={}us",
                started.elapsed().as_micros()
            );
            tx.commit().unwrap();
        }
    }
    /// Index-driven conversation paging benchmark on the real library copy.
    /// Prints first page, page 2, deep pages, plus the Messages-mode baseline so a
    /// regression there is visible in the same run.
    #[test]
    #[ignore = "manual real-library paging benchmark; ANSER_BENCH_DIR points at a copy"]
    fn bench_real_conversations_paged() {
        let root = std::path::PathBuf::from(
            std::env::var("ANSER_BENCH_DIR").expect("需要 ANSER_BENCH_DIR"),
        );
        let store = Store::new(root).expect("打开库");
        if let Ok(db) = store.db() {
            if graph_revision(&db).unwrap_or(0) != projection_revision(&db).unwrap_or(-1) {
                let _ = materialize_graph(&db);
            }
        }
        // Conversations: first / second / deep pages.
        let mut r = request(ListMode::Conversations, 200);
        r.query.view = "all".into();
        let started = std::time::Instant::now();
        let first = store.mail_page(&r).unwrap();
        println!(
            "bench conv page1={}ms returned={} matched={} pending={}",
            started.elapsed().as_millis(),
            first.snapshot.messages.len(),
            first.snapshot.matched,
            first.total_pending,
        );
        let mut cursor = first.next_cursor.clone();
        let mut page_no = 1;
        while let Some(c) = cursor {
            r.cursor = c;
            let started = std::time::Instant::now();
            let page = store.mail_page(&r).unwrap();
            page_no += 1;
            if page_no == 2 || page_no % 5 == 0 {
                println!(
                    "bench conv page{page_no}={}ms returned={}",
                    started.elapsed().as_millis(),
                    page.snapshot.messages.len()
                );
            }
            cursor = page.next_cursor.clone();
            if page_no >= 20 {
                break;
            }
        }
        // Messages mode stays on the legacy path; confirm it did not regress.
        for mode in [ListMode::Messages] {
            let mut m = request(mode, 200);
            m.query.view = "all".into();
            let started = std::time::Instant::now();
            let page = store.mail_page(&m).unwrap();
            println!(
                "bench {mode:?} page1={}ms matched={}",
                started.elapsed().as_millis(),
                page.snapshot.matched
            );
            if let Some(c) = page.next_cursor {
                m.cursor = c;
                let started = std::time::Instant::now();
                let p2 = store.mail_page(&m).unwrap();
                println!(
                    "bench {mode:?} page2={}ms matched={}",
                    started.elapsed().as_millis(),
                    p2.snapshot.matched
                );
            }
        }
    }
    #[test]
    #[ignore = "manual real-library full projection; ANSER_BENCH_DIR points at a .backup copy"]
    fn bench_real_full_projection() {
        let root = std::path::PathBuf::from(
            std::env::var("ANSER_BENCH_DIR").expect("需要 ANSER_BENCH_DIR"),
        );
        let store = Store::new(root).expect("打开库");
        let db = store.db().unwrap();
        let (graph_rev, projection_rev): (i64, i64) = db
            .query_row(
                "SELECT (SELECT version FROM conversation_revision WHERE id=1),
                        (SELECT revision FROM graph_projection WHERE id=1)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        if graph_rev != projection_rev {
            let started = std::time::Instant::now();
            materialize_graph(&db).unwrap();
            println!(
                "real_projection materialize={}ms (was {graph_rev} vs {projection_rev})",
                started.elapsed().as_millis()
            );
        }
        let started = std::time::Instant::now();
        let mut stmt = db
            .prepare(
                "WITH ranked AS (
                     SELECT cm.root,d.instant,cm.mail_id,
                            ROW_NUMBER() OVER(PARTITION BY cm.root ORDER BY d.instant DESC,cm.mail_id ASC) AS n
                     FROM conversation_members cm JOIN search_documents d ON d.mail_id=cm.mail_id
                     WHERE d.trashed=0)
                 SELECT mail_id FROM ranked WHERE n=1 ORDER BY instant DESC,mail_id ASC",
            )
            .unwrap();
        let expected: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        println!(
            "real_projection expected={} query={}ms",
            expected.len(),
            started.elapsed().as_millis()
        );
        let expected_set: HashSet<&String> = expected.iter().collect();
        let mut r = request(ListMode::Conversations, 200);
        r.query.view = "all".into();
        let started = std::time::Instant::now();
        let mut actual: Vec<String> = Vec::new();
        let mut page_no = 0;
        loop {
            page_no += 1;
            let page = match store.mail_page(&r) {
                Ok(page) => page,
                Err(error) => {
                    let decoded = decode(&r.cursor).ok().flatten();
                    if let Some(cursor) = &decoded {
                        let stored: Option<(Option<f64>, String)> = db
                            .query_row(
                                "SELECT instant,typeof(instant) FROM search_documents WHERE mail_id=?1",
                                [&cursor.id],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )
                            .ok();
                        println!(
                            "anchor id={} cursor_bits={:?} stored={:?} stored_bits={:?}",
                            cursor.id,
                            cursor.instant.map(f64::to_bits),
                            stored,
                            stored.as_ref().and_then(|s| s.0).map(f64::to_bits)
                        );
                    }
                    panic!(
                        "page {page_no} failed: {error}; cursor={:?}; collected={}",
                        decoded.map(|c| (c.instant, c.id)),
                        actual.len()
                    );
                }
            };
            assert!(
                !page.reset,
                "page {page_no} reset with cursor {:?}",
                r.cursor
            );
            for mail in &page.snapshot.messages {
                if !expected_set.contains(&mail.id) {
                    println!(
                        "page {page_no} id not in projection: {} subject_len={}",
                        mail.id,
                        mail.subject.chars().count()
                    );
                }
            }
            actual.extend(page.snapshot.messages.iter().map(|m| m.id.clone()));
            match page.next_cursor {
                Some(cursor) => r.cursor = cursor,
                None => break,
            }
        }
        println!("real_projection pages={page_no}");
        let seen: HashSet<&String> = actual.iter().collect();
        let expected_set: HashSet<&String> = expected.iter().collect();
        let missing = expected.iter().filter(|id| !seen.contains(id)).count();
        let extra = actual
            .iter()
            .filter(|id| !expected_set.contains(id))
            .count();
        println!(
            "real_projection actual={} pages_done={}ms missing={missing} extra={extra}",
            actual.len(),
            started.elapsed().as_millis()
        );
        assert_eq!(actual, expected, "real pagination must match projection");
    }
    #[test]
    #[ignore = "manual 260k-row scale timing on fictional data"]
    fn synthetic_260000_scale_timing() {
        let (_dir, store) = seed_with_distribution(260000, false);
        let mut db = store.db().unwrap();
        for mode in [ListMode::Messages, ListMode::Conversations] {
            let mut r = request(mode, 200);
            r.query.view = "all".into();
            let start = std::time::Instant::now();
            let page = store.mail_page(&r).unwrap();
            println!(
                "260k {mode:?} first page={}ms returned={} matched={}",
                start.elapsed().as_millis(),
                page.snapshot.messages.len(),
                page.snapshot.matched
            );
        }
        // 新加的覆盖率走独立范围统计：量一次带正文检索、翻第二页的耗时。
        let mut search = request(ListMode::Messages, 200);
        search.query.view = "all".into();
        search.query.search = "invoice".into();
        search.query.search_field = "body".into();
        let start = std::time::Instant::now();
        let first = store.mail_page(&search).unwrap();
        println!(
            "260k search first page={}ms matched={} coverage={:?}",
            start.elapsed().as_millis(),
            first.snapshot.matched,
            (first.body_coverage.known, first.body_coverage.unknown)
        );
        let mut second = search.clone();
        second.cursor = first.next_cursor.clone().unwrap_or_default();
        let start = std::time::Instant::now();
        let _ = store.mail_page(&second).unwrap();
        println!("260k search second page={}ms", start.elapsed().as_millis());
        // 旧快照路径（预览用）在 26 万行上的远程文件夹过滤耗时。
        let mut q = query();
        q.view = "all".into();
        q.remote_folder = "INBOX".into();
        q.limit = 200;
        let start = std::time::Instant::now();
        let snap = store.snapshot(&q).unwrap();
        println!(
            "260k legacy snapshot remote={}ms matched={}",
            start.elapsed().as_millis(),
            snap.matched
        );
        for iteration in 1..=3 {
            db.execute("UPDATE query_revision SET version=version+1 WHERE id=1", [])
                .unwrap();
            let tx = db.transaction().unwrap();
            let start = std::time::Instant::now();
            let snap = store.snapshot_metadata(&tx, vec![], 0, false).unwrap();
            println!(
                "260k counter_recompute iteration={iteration} elapsed_ms={} total={} unread={}",
                start.elapsed().as_millis(),
                snap.stats.total,
                snap.stats.unread
            );
            tx.commit().unwrap();
        }
    }
    #[test]
    #[ignore = "manual counter timing on a fictional 50000-message database"]
    fn synthetic_50000_counter_timing() {
        let (_dir, store) = seed_with_distribution(50000, true);
        let mut db = store.db().unwrap();
        for iteration in 1..=3 {
            db.execute("UPDATE query_revision SET version=version+1 WHERE id=1", [])
                .unwrap();
            let tx = db.transaction().unwrap();
            let start = std::time::Instant::now();
            let snap = store.snapshot_metadata(&tx, vec![], 0, false).unwrap();
            println!(
                "counter_recompute iteration={iteration} elapsed_ms={} total={} unread={}",
                start.elapsed().as_millis(),
                snap.stats.total,
                snap.stats.unread
            );
            let start = std::time::Instant::now();
            store.snapshot_metadata(&tx, vec![], 0, false).unwrap();
            println!(
                "counter_cached iteration={iteration} elapsed_us={}",
                start.elapsed().as_micros()
            );
            tx.commit().unwrap();
        }
    }
    #[test]
    fn parent_folder_scope_and_unread_counts_use_trusted_descendants_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let account = account();
        store.save_account(&account).unwrap();
        let folder = |name: &str| RemoteFolder {
            account_id: account.id.clone(),
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            selectable: true,
            sync_error: None,
            roles: vec![],
            detected_roles: None,
        };
        store
            .save_remote_folders(
                &account.id,
                &[
                    folder("其他文件夹"),
                    folder("其他文件夹/恰饭"),
                    folder("其他文件夹/归档"),
                    folder("其他文件夹X"),
                ],
            )
            .unwrap();
        let first = raw();
        let second = String::from_utf8(raw())
            .unwrap()
            .replace("Project invoice", "Second invoice")
            .into_bytes();
        let sibling = String::from_utf8(raw())
            .unwrap()
            .replace("Project invoice", "Sibling invoice")
            .into_bytes();
        store
            .ingest_with_flags(&account, "其他文件夹/恰饭", "1:1", &first, false, true)
            .unwrap();
        store
            .ingest(&account, "其他文件夹/归档", "2:1", &first, false)
            .unwrap();
        store
            .ingest(&account, "其他文件夹/归档", "2:2", &second, false)
            .unwrap();
        store
            .ingest(&account, "其他文件夹X", "3:1", &sibling, false)
            .unwrap();
        store.db().unwrap().execute(
            "INSERT INTO folder_health VALUES(?1,'其他文件夹','test-identity','目录响应不可靠','now','{}')",
            [&account.id],
        ).unwrap();
        let mut scoped = request(ListMode::Messages, 20);
        scoped.query.view = "remote".into();
        scoped.query.account_id = account.id.clone();
        scoped.query.remote_folder = "其他文件夹".into();
        scoped.query.remote_folder_tree = true;
        scoped.query.remote_folder_delimiter = "/".into();
        let page = store.mail_page(&scoped).unwrap();
        assert_eq!(page.snapshot.matched, 2);
        let parent = page
            .snapshot
            .remote_folder_unread
            .iter()
            .find(|c| c.name == "其他文件夹")
            .unwrap();
        assert_eq!((parent.direct, parent.tree), (0, 2));
        assert_eq!(
            page.snapshot
                .account_starred_unread
                .iter()
                .find(|c| c.account_id == account.id)
                .unwrap()
                .unread,
            1
        );
        scoped.query.remote_folder = "其他文件夹/归档".into();
        scoped.query.remote_folder_tree = false;
        assert_eq!(store.mail_page(&scoped).unwrap().snapshot.matched, 2);
        scoped.query.remote_folder = "其他文件夹/恰饭".into();
        assert_eq!(store.mail_page(&scoped).unwrap().snapshot.matched, 1);
        let mut mail = store.mail(&page.snapshot.messages[0].id).unwrap();
        mail.is_read = true;
        store.update_mail(&mail).unwrap();
        let refreshed = store.mail_page(&scoped).unwrap();
        assert_eq!(
            refreshed
                .snapshot
                .remote_folder_unread
                .iter()
                .find(|c| c.name == "其他文件夹")
                .unwrap()
                .tree,
            1
        );
    }
    #[test]
    fn folder_mark_read_covers_all_trusted_descendants_without_touching_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let account = account();
        store.save_account(&account).unwrap();
        let folder = |name: &str| RemoteFolder {
            account_id: account.id.clone(),
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            selectable: true,
            sync_error: None,
            roles: vec![],
            detected_roles: None,
        };
        store
            .save_remote_folders(
                &account.id,
                &[
                    folder("其他文件夹/归档"),
                    folder("其他文件夹/恰饭"),
                    folder("其他文件夹X"),
                ],
            )
            .unwrap();
        for (name, remote_id, subject) in [
            ("其他文件夹/归档", "1:1", "First invoice"),
            ("其他文件夹/恰饭", "2:1", "Second invoice"),
            ("其他文件夹X", "3:1", "Sibling invoice"),
        ] {
            let bytes = String::from_utf8(raw())
                .unwrap()
                .replace("Project invoice", subject)
                .into_bytes();
            store
                .ingest_with_flags(
                    &account,
                    name,
                    remote_id,
                    &bytes,
                    false,
                    name == "其他文件夹X",
                )
                .unwrap();
        }
        assert!(store
            .mark_folder_read(&account.id, "其他文件夹/不存在", false, "", false)
            .is_err());
        assert_eq!(
            store
                .mark_folder_read(&account.id, "其他文件夹", true, "/", false)
                .unwrap(),
            2
        );
        assert_eq!(
            store
                .mark_folder_read(&account.id, "其他文件夹", true, "/", false)
                .unwrap(),
            0
        );
        let mut scoped = request(ListMode::Messages, 20);
        scoped.query.view = "remote".into();
        scoped.query.account_id = account.id.clone();
        scoped.query.remote_folder = "其他文件夹X".into();
        assert!(!store.mail_page(&scoped).unwrap().snapshot.messages[0].is_read);
        scoped.query.remote_folder = "其他文件夹/归档".into();
        assert!(store.mail_page(&scoped).unwrap().snapshot.messages[0].is_read);
        assert_eq!(
            store
                .mark_folder_read(&account.id, "", false, "", true)
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .mark_folder_read(&account.id, "其他文件夹X", false, "", false)
                .unwrap(),
            0
        );
    }
    fn all(store: &Store, mut r: PageRequest) -> Vec<Mail> {
        let mut list = vec![];
        let mut cursors = HashSet::new();
        loop {
            let page = store.mail_page(&r).unwrap();
            assert!(!page.reset);
            assert!(page.snapshot.messages.len() <= r.query.limit.min(200) as usize);
            assert!(page.snapshot.messages.iter().all(|m| m.body.is_empty()));
            list.extend(page.snapshot.messages);
            if let Some(c) = page.next_cursor {
                assert!(cursors.insert(c.clone()));
                r.cursor = c;
            } else {
                assert_eq!(list.len() as u64, page.snapshot.matched);
                break;
            }
        }
        assert_eq!(
            list.len(),
            list.iter().map(|m| &m.id).collect::<HashSet<_>>().len()
        );
        list
    }
    #[test]
    fn initialized_graph_pagination_matches_independent_full_projection() {
        let (_dir, store) = seed(401);
        let db = store.db().unwrap();
        materialize_graph(&db).unwrap();
        let expected: Vec<String> = {
            let mut stmt = db.prepare("SELECT ml.id FROM message_listing ml JOIN search_documents d ON d.mail_id=ml.id JOIN conversation_members cm ON cm.mail_id=ml.id WHERE d.trashed=0 AND cm.mail_id=(SELECT cm2.mail_id FROM conversation_members cm2 JOIN search_documents d2 ON d2.mail_id=cm2.mail_id WHERE cm2.root=cm.root AND d2.trashed=0 ORDER BY d2.instant DESC,cm2.mail_id ASC LIMIT 1) ORDER BY d.instant DESC,ml.id ASC").unwrap();
            stmt.query_map([], |row| row.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap()
        };
        assert!(
            expected.len() > 300,
            "fixture projection has only {} conversations",
            expected.len()
        );
        let actual: Vec<String> = all(&store, request(ListMode::Conversations, 100))
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(
            actual, expected,
            "pagination must match independent full projection"
        );
    }
    #[test]
    fn both_modes_page_past_5000_with_ties_unknown_dates_and_no_duplicate_threads() {
        let (_dir, store) = seed(6103);
        for mode in [ListMode::Messages, ListMode::Conversations] {
            let r = request(mode, 197);
            let list = all(&store, r.clone());
            assert!(list.len() > 5000);
            assert!(list.last().unwrap().date.is_empty());
            let old = store
                .snapshot(&Query {
                    limit: 5000,
                    list_mode: mode,
                    ..query()
                })
                .unwrap();
            assert_eq!(old.matched, list.len() as u64);
            assert_eq!(
                old.messages.iter().map(|m| &m.id).collect::<Vec<_>>(),
                list[..5000].iter().map(|m| &m.id).collect::<Vec<_>>()
            );
            if mode == ListMode::Conversations {
                assert_eq!(
                    list.len(),
                    list.iter()
                        .map(|m| &m.conversation_id)
                        .collect::<HashSet<_>>()
                        .len()
                );
                assert!(list.iter().any(|m| m.conversation_count == 2));
            }
        }
    }
    #[test]
    fn sql_group_state_and_scoped_search_match_legacy_before_limits() {
        let (_dir, store) = seed(31);
        for mode in [ListMode::Messages, ListMode::Conversations] {
            for filter in [
                "none",
                "unread",
                "starred",
                "attachments",
                "folder",
                "body",
                "sender",
                "remote",
            ] {
                let mut r = request(mode, 2);
                match filter {
                    "unread" => r.query.unread_only = true,
                    "starred" => r.query.starred_only = true,
                    "attachments" => r.query.attachments_only = true,
                    "folder" => r.query.folder = "Keep".into(),
                    "remote" => {
                        r.query.view = "all".into();
                        r.query.remote_folder = "INBOX".into();
                    }
                    "body" => {
                        r.query.search = "invoice".into();
                        r.query.search_field = "body".into();
                    }
                    "sender" => {
                        r.query.search = "alice".into();
                        r.query.search_field = "sender".into();
                    }
                    _ => {}
                }
                let paged = all(&store, r.clone());
                r.query.limit = 200;
                let old = store.snapshot(&r.query).unwrap();
                assert_eq!(
                    serde_json::to_value(&paged).unwrap(),
                    serde_json::to_value(&old.messages).unwrap(),
                    "mode={mode:?} filter={filter}"
                );
            }
        }
    }
    #[test]
    fn exclude_sent_filters_sent_messages_except_in_sent_view_and_remote_folder_scope() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        let inbox_raw = b"From: alice@example.com\r\nTo: test@example.com\r\nSubject: Inbox message\r\nMessage-ID: <inbox@example.com>\r\nDate: Thu, 1 Oct 2026 08:00:00 +0800\r\n\r\nInbox";
        let sent_raw = b"From: test@example.com\r\nTo: alice@example.com\r\nSubject: Sent message\r\nMessage-ID: <sent@example.com>\r\nDate: Thu, 1 Oct 2026 09:00:00 +0800\r\n\r\nSent";
        store.ingest(&a, "INBOX", "1", inbox_raw, false).unwrap();
        store.ingest(&a, "Sent", "2", sent_raw, true).unwrap();
        let mut r = request(ListMode::Messages, 20);
        r.query.view = "all".into();
        r.query.exclude_sent = true;
        let filtered_page = store.mail_page(&r).unwrap();
        assert_eq!(filtered_page.snapshot.matched, 1);
        assert_eq!(filtered_page.snapshot.messages[0].subject, "Inbox message");
        assert_eq!(store.snapshot(&r.query).unwrap().matched, 1);

        r.query.exclude_sent = false;
        let all_page = store.mail_page(&r).unwrap();
        assert_eq!(all_page.snapshot.matched, 2);
        assert_eq!(store.snapshot(&r.query).unwrap().matched, 2);

        r.query.exclude_sent = true;
        r.query.view = "sent".into();
        assert_eq!(store.mail_page(&r).unwrap().snapshot.matched, 1);
        assert_eq!(store.snapshot(&r.query).unwrap().matched, 1);
    }
    #[test]
    fn stale_cursor_resets_read_changes_without_rebuilding_topology_and_rejects_wrong_scopes() {
        let (_dir, store) = seed(21);
        let mut r = request(ListMode::Conversations, 2);
        let first = store.mail_page(&r).unwrap();
        r.cursor = first.next_cursor.unwrap();
        let db = store.db().unwrap();
        let topology = graph_revision(&db).unwrap();
        let materialized = projection_revision(&db).unwrap();
        let mut m = store.mail("fictional-00001").unwrap();
        m.is_read = true;
        store.update_mail(&m).unwrap();
        assert_eq!(graph_revision(&db).unwrap(), topology);
        assert_eq!(projection_revision(&db).unwrap(), materialized);
        let reset = store.mail_page(&r).unwrap();
        assert!(reset.reset);
        assert!(reset.revision > first.revision);
        assert_ne!(reset.next_cursor.as_ref(), Some(&r.cursor));
        r.query.folder = "Keep".into();
        assert!(store.mail_page(&r).unwrap_err().contains("范围已变化"));
        r.cursor = "invalid".into();
        assert!(store.mail_page(&r).unwrap_err().contains("游标无效"));
        m.references.push("<row-3@example.com>".into());
        store.update_mail(&m).unwrap();
        assert!(graph_revision(&db).unwrap() > topology);
    }
    #[test]
    fn date_boundaries_are_inclusive_exclusive_across_offsets_and_cursor_unknown_anchor_is_rejected(
    ) {
        let (_dir, store) = seed(6);
        let mut r = request(ListMode::Messages, 2);
        r.date_from = "2026-10-10T11:53:37.001Z".into();
        r.date_before = "2026-10-10T11:53:37.002Z".into();
        assert_eq!(all(&store, r.clone()).len(), 5);
        r.date_before = r.date_from.clone();
        assert!(store.mail_page(&r).unwrap_err().contains("结束时间"));
        r.date_from = "invalid".into();
        assert!(store.mail_page(&r).unwrap_err().contains("时间筛选"));
        r.date_from.clear();
        r.date_before.clear();
        let page = store.mail_page(&r).unwrap();
        let mut c = decode(&page.next_cursor.unwrap()).unwrap().unwrap();
        c.id = "no-such-anchor".into();
        r.cursor = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).unwrap());
        assert!(store.mail_page(&r).unwrap_err().contains("分页位置"));
    }
    #[test]
    fn coverage_and_trusted_visibility_share_filter_snapshot_and_source_changes_reset() {
        let (_dir, store) = seed(7);
        store
            .save_remote_folders(
                &account().id,
                &[RemoteFolder {
                    account_id: account().id,
                    name: "INBOX".into(),
                    display_name: "INBOX".into(),
                    delimiter: Some("/".into()),
                    selectable: true,
                    sync_error: None,
                    roles: vec![],
                    detected_roles: None,
                }],
            )
            .unwrap();
        let mut m = store.mail("fictional-00001").unwrap();
        m.saved_locally = false;
        m.body.clear();
        store.update_mail(&m).unwrap();
        let mut r = request(ListMode::Messages, 2);
        r.query.view = "all".into();
        r.query.remote_folder = "INBOX".into();
        r.query.search = "invoice".into();
        r.query.search_field = "body".into();
        let page = store.mail_page(&r).unwrap();
        assert_eq!(
            (page.body_coverage.known, page.body_coverage.unknown),
            (6, 1)
        );
        // 同一封邮件在同一文件夹有两条活跃来源（重下/重复 UID）时，覆盖率
        // 只算一次：文件夹范围的成员集合必须先 DISTINCT，否则计数翻倍。
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES(?1,'INBOX','duplicate-uid','fictional-00002',1)",
                [&account().id],
            )
            .unwrap();
        let duplicate = store.mail_page(&r).unwrap();
        assert_eq!(
            (
                duplicate.body_coverage.known,
                duplicate.body_coverage.unknown
            ),
            (6, 1)
        );
        assert_eq!(
            (
                page.snapshot.stats.total,
                page.snapshot.stats.unread,
                page.snapshot.stats.saved
            ),
            (7, 4, 6)
        );
        assert_eq!(
            page.snapshot
                .account_starred_unread
                .iter()
                .find(|count| count.account_id == account().id)
                .map(|count| count.unread),
            Some(1)
        );
        assert_eq!(
            page.snapshot
                .remote_folder_unread
                .iter()
                .find(|count| count.name == "INBOX")
                .map(|count| count.tree),
            Some(4)
        );
        let mut read = store.mail("fictional-00005").unwrap();
        read.is_read = true;
        store.update_mail(&read).unwrap();
        let changed = store.mail_page(&r).unwrap();
        assert_eq!(changed.snapshot.stats.unread, 3);
        assert_eq!(
            changed
                .snapshot
                .account_starred_unread
                .iter()
                .find(|count| count.account_id == account().id)
                .map(|count| count.unread)
                .unwrap_or(0),
            0
        );
        assert_eq!(
            changed
                .snapshot
                .remote_folder_unread
                .iter()
                .find(|count| count.name == "INBOX")
                .map(|count| count.tree),
            Some(3)
        );
        r.cursor = changed.next_cursor.unwrap();
        store
            .isolate_folder(
                &account(),
                "INBOX",
                "fictional invalid directory",
                &Default::default(),
            )
            .unwrap();
        let new = store.mail_page(&r).unwrap();
        assert!(new.reset);
        assert_eq!(new.snapshot.matched, 0);
        assert!(new.snapshot.messages.is_empty());
        assert_eq!(new.body_coverage.known + new.body_coverage.unknown, 0);
        assert_eq!(new.snapshot.stats.unread, 2);
        assert!(new
            .snapshot
            .remote_folder_unread
            .iter()
            .all(|count| count.tree == 0));
    }

    fn folder(account: &Account, name: &str) -> RemoteFolder {
        RemoteFolder {
            account_id: account.id.clone(),
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            selectable: true,
            sync_error: None,
            roles: vec![],
            detected_roles: None,
        }
    }

    #[test]
    fn unchanged_uid_reconciliation_preserves_both_revisions_and_cursor() {
        let (_dir, store) = seed(6);
        let a = account();
        let db = store.db().unwrap();
        // Run the online-only orphan check even with an unchanged UID set.
        let mut online = store.mail("fictional-00000").unwrap();
        online.saved_locally = false;
        store.update_mail(&online).unwrap();
        let mut request = request(ListMode::Conversations, 2);
        request.query.view = "all".into();
        let first = store.mail_page(&request).unwrap();
        request.cursor = first.next_cursor.unwrap();
        let graph = graph_revision(&db).unwrap();
        let mut ids: Vec<_> = (0..6).rev().map(|i| format!("7:{i}")).collect();
        store.reconcile_folder(&a.id, "INBOX", &ids).unwrap();
        let next = store.mail_page(&request).unwrap();
        assert!(!next.reset);
        assert_eq!(next.revision, first.revision);
        assert_eq!(graph_revision(&db).unwrap(), graph);
        assert_eq!(next.snapshot.matched, 6);
        assert_ne!(next.snapshot.messages[0].id, first.snapshot.messages[0].id);

        // Removing the online-only source deletes the orphan. A saved message
        // survives deactivation and regains its source when the UID reappears.
        ids.retain(|id| id != "7:0" && id != "7:1");
        store.reconcile_folder(&a.id, "INBOX", &ids).unwrap();
        assert!(store.mail(&online.id).is_err());
        let source_active = || {
            db.query_row("SELECT active FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id='7:1'", [&a.id], |row| row.get::<_, bool>(0)).unwrap()
        };
        assert!(!source_active());
        assert!(store.mail_page(&request).unwrap().reset);
        ids.push("7:1".into());
        store.reconcile_folder(&a.id, "INBOX", &ids).unwrap();
        assert!(source_active());
        assert!(graph_revision(&db).unwrap() > graph);
    }

    #[test]
    fn equivalent_normalized_remote_folders_preserve_both_revisions_and_cursor() {
        let (_dir, store) = seed(6);
        let a = account();
        let folders = [folder(&a, "INBOX"), folder(&a, "Other")];
        store.save_remote_folders(&a.id, &folders).unwrap();
        let db = store.db().unwrap();
        let mut request = request(ListMode::Conversations, 2);
        let first = store.mail_page(&request).unwrap();
        request.cursor = first.next_cursor.unwrap();
        let graph = graph_revision(&db).unwrap();
        let mut reordered = folders.clone();
        reordered[0].display_name = "A different server label".into();
        reordered.reverse();
        store.save_remote_folders(&a.id, &reordered).unwrap();
        let next = store.mail_page(&request).unwrap();
        assert!(!next.reset);
        assert_eq!(next.revision, first.revision);
        assert_eq!(graph_revision(&db).unwrap(), graph);
        assert_ne!(next.snapshot.messages[0].id, first.snapshot.messages[0].id);

        reordered[0].selectable = false;
        store.save_remote_folders(&a.id, &reordered).unwrap();
        assert!(store.mail_page(&request).unwrap().reset);
    }

    #[test]
    fn startup_repairs_empty_and_partial_listing_without_rewriting_complete_projection() {
        let (dir, store) = seed(3);
        let db = store.db().unwrap();
        for filter in ["WHERE id='fictional-00001'", ""] {
            db.execute(&format!("DELETE FROM message_listing {filter}"), [])
                .unwrap();
            Store::new(dir.path().into()).unwrap();
            let count: u32 = db
                .query_row(
                    "SELECT COUNT(*) FROM message_listing WHERE json_extract(data,'$.body')=''",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 3);
        }
        let revision = graph_revision(&db).unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_unneeded_listing_insert BEFORE INSERT ON message_listing
             BEGIN SELECT RAISE(ABORT,'complete projection should not be backfilled'); END;",
        )
        .unwrap();
        Store::new(dir.path().into()).unwrap();
        assert_eq!(graph_revision(&db).unwrap(), revision);
    }

    #[test]
    fn folder_mark_read_is_atomic_with_related_messages_and_server_operations() {
        let (_dir, store) = seed(5);
        let a = account();
        let db = store.db().unwrap();
        store
            .save_remote_folders(&a.id, &[folder(&a, "INBOX")])
            .unwrap();
        db.execute(
            "UPDATE sources SET folder='Other',remote_id='7:5' WHERE mail_id='fictional-00000'",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE sources SET folder='Other' WHERE mail_id='fictional-00004'",
            [],
        )
        .unwrap();
        let mut related = store.mail("fictional-00000").unwrap();
        related.is_read = false;
        related.message_id = store.mail("fictional-00001").unwrap().message_id;
        store.update_mail(&related).unwrap();
        let mut related_by_server_id = store.mail("fictional-00004").unwrap();
        related_by_server_id.server_message_id = store.mail("fictional-00002").unwrap().message_id;
        store.update_mail(&related_by_server_id).unwrap();

        db.execute_batch(
            "CREATE TRIGGER fail_later_read BEFORE UPDATE OF data ON messages
             WHEN OLD.id='fictional-00002'
             BEGIN SELECT RAISE(ABORT,'injected late failure'); END;",
        )
        .unwrap();
        assert!(store
            .mark_folder_read(&a.id, "INBOX", false, "", false)
            .unwrap_err()
            .contains("injected late failure"));
        for id in [0, 1, 2, 4] {
            assert!(!store.mail(&format!("fictional-{id:05}")).unwrap().is_read);
        }
        let operation_count = || {
            db.query_row(
            "SELECT COUNT(*) FROM server_operations WHERE action='read' AND status='queued' AND json_extract(data,'$.value')=1 AND revision=1",
            [],
            |row| row.get::<_, u32>(0),
        ).unwrap()
        };
        assert_eq!(operation_count(), 0);
        db.execute("DROP TRIGGER fail_later_read", []).unwrap();
        assert_eq!(
            store
                .mark_folder_read(&a.id, "INBOX", false, "", false)
                .unwrap(),
            2
        );
        assert_eq!(operation_count(), 4);
        for id in [0, 1, 2, 4] {
            let mail = store.mail(&format!("fictional-{id:05}")).unwrap();
            assert!(mail.is_read);
            assert_eq!(mail.local_read_override, None);
        }
    }

    #[test]
    fn valid_anchor_at_end_keeps_total_on_an_empty_continuation() {
        let (_dir, store) = seed(4);
        let mut request = request(ListMode::Messages, 3);
        let first = store.mail_page(&request).unwrap();
        let mut cursor = decode(&first.next_cursor.unwrap()).unwrap().unwrap();
        cursor.id = "fictional-00003".into();
        cursor.instant = None;
        request.cursor = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).unwrap());
        let page = store.mail_page(&request).unwrap();
        assert!(page.snapshot.messages.is_empty());
        assert_eq!(page.snapshot.matched, 4);
        assert!(!page.reset);
        assert!(page.next_cursor.is_none());
    }

    #[test]
    fn identical_sources_and_background_status_do_not_reset_a_valid_cursor() {
        let (_dir, store) = seed(12);
        let mut r = request(ListMode::Conversations, 2);
        let first = store.mail_page(&r).unwrap();
        r.cursor = first.next_cursor.unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "UPDATE sources SET active=active,mail_id=mail_id,remote_id=remote_id",
                [],
            )
            .unwrap();
        let mut a = account();
        a.last_sync = Some("2026-10-10T23:01:00+08:00".into());
        a.error = Some("fictional status".into());
        store.save_sync_status(&a).unwrap();
        let next = store.mail_page(&r).unwrap();
        assert!(!next.reset);
        assert_eq!(next.revision, first.revision);
        assert!(next.snapshot.messages.iter().all(|m| !first
            .snapshot
            .messages
            .iter()
            .any(|old| old.id == m.id)));
    }

    #[test]
    fn page_filters_counts_and_metadata_remain_on_one_wal_snapshot_while_writer_commits() {
        let (_dir, store) = seed(21);
        let r = request(ListMode::Messages, 3);
        let mut db = store.db().unwrap();
        let tx = db.transaction().unwrap();
        let revision: i64 = tx
            .query_row("SELECT version FROM query_revision WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        // A writer can commit without waiting for the reader's WAL snapshot.
        let mut changed = store.mail("fictional-00000").unwrap();
        changed.starred = false;
        store.update_mail(&changed).unwrap();
        let cte = units(&r, false);
        let vals = bindings(&r, None, None, true);
        let count: i64 = tx
            .query_row(
                &format!("{cte} SELECT COUNT(*) FROM units"),
                params_from_iter(vals.iter()),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 21);
        let old_star: bool = tx
            .query_row(
                &format!("{cte} SELECT starred FROM units WHERE id='fictional-00000'"),
                params_from_iter(vals.iter()),
                |row| row.get(0),
            )
            .unwrap();
        assert!(old_star);
        let page = store.mail_page(&r).unwrap();
        assert!(page.revision > revision);
        assert!(!page.snapshot.messages[0].starred);
        assert_eq!(
            tx.query_row("SELECT version FROM query_revision WHERE id=1", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            revision
        );
    }
    #[test]
    fn reader_neighbors_seek_far_anchors_left_by_unread_filter_without_prefix_loading_or_same_thread(
    ) {
        let (_dir, store) = seed(6103);
        for mode in [ListMode::Messages, ListMode::Conversations] {
            let r = request(mode, 2);
            assert_eq!(
                store
                    .mail_neighbor(&r, "fictional-05000", "next")
                    .unwrap()
                    .mail
                    .unwrap()
                    .id,
                "fictional-05001"
            );
            let previous = store
                .mail_neighbor(&r, "fictional-05000", "previous")
                .unwrap()
                .mail
                .unwrap();
            assert_eq!(
                previous.id,
                if mode == ListMode::Conversations {
                    "fictional-04998"
                } else {
                    "fictional-04999"
                }
            );
            assert!(previous.body.is_empty());
        }
        let mut r = request(ListMode::Conversations, 2);
        r.query.unread_only = true;
        let mut anchor = store.mail("fictional-05000").unwrap();
        anchor.is_read = true;
        store.update_mail(&anchor).unwrap();
        let next = store
            .mail_neighbor(&r, &anchor.id, "next")
            .unwrap()
            .mail
            .unwrap();
        assert_eq!(next.id, "fictional-05002");
        assert!(!next.is_read);
        assert_eq!(
            store
                .mail_neighbor(&r, &anchor.id, "previous")
                .unwrap()
                .mail
                .unwrap()
                .id,
            "fictional-04997"
        );
        r.query.unread_only = false;
        assert!(store
            .mail_neighbor(&r, "fictional-06102", "next")
            .unwrap()
            .mail
            .is_none());
        assert_eq!(
            store
                .mail_neighbor(&r, "fictional-06102", "previous")
                .unwrap()
                .mail
                .unwrap()
                .id,
            "fictional-06101"
        );
        r.query.account_id = "different-account".into();
        assert!(store.mail_neighbor(&r, &anchor.id, "next").is_err());
        assert!(store
            .mail_neighbor(&r, &anchor.id, "invalid-direction")
            .is_err());
    }
    #[test]
    fn directory_health_writes_invalidate_persisted_members_even_outside_store_helpers() {
        let (_dir, store) = seed(7);
        let mut m = store.mail("fictional-00000").unwrap();
        m.saved_locally = false;
        m.body.clear();
        store.update_mail(&m).unwrap();
        let r = request(ListMode::Conversations, 2);
        store.mail_page(&r).unwrap();
        let db = store.db().unwrap();
        db.execute("INSERT INTO folder_health VALUES(?1,'INBOX','fictional-identity','fictional isolation','now','{}')",[account().id]).unwrap();
        store.mail_page(&r).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM conversation_members WHERE mail_id=?1",
                [&m.id],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        db.execute("DELETE FROM folder_health", []).unwrap();
        let mut all = r;
        all.query.view = "all".into();
        assert_eq!(store.mail_page(&all).unwrap().snapshot.matched, 7);
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM conversation_members WHERE mail_id=?1",
                [&m.id],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }
    #[test]
    #[ignore = "manual release-mode performance gate on a fictional 50000-message database"]
    fn actual_store_50000_pages_and_search_measurement() {
        let (dir, store) = seed_with_distribution(50000, true);
        store
            .db()
            .unwrap()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        drop(store);
        let start = std::time::Instant::now();
        let store = Store::new(dir.path().into()).unwrap();
        println!("50000 fictional records: 2/3 saved, 1800/36000-byte synthetic text mix, 20 sender identities, 34 days, unknown dates, linked pairs; reopen={}ms (OS cache not cleared)",start.elapsed().as_millis());
        for mode in [ListMode::Messages, ListMode::Conversations] {
            let mut r = request(mode, 200);
            r.query.view = "all".into();
            for temperature in ["connection/graph cold", "hot"] {
                let start = std::time::Instant::now();
                let page = store.mail_page(&r).unwrap();
                let elapsed = start.elapsed();
                println!(
                    "{mode:?} {temperature} first page={}ms returned={} matched={}",
                    elapsed.as_millis(),
                    page.snapshot.messages.len(),
                    page.snapshot.matched
                );
                assert_eq!(page.snapshot.messages.len(), 200);
                assert!(elapsed.as_secs_f64() <= 3.0, "first page exceeds 3 seconds");
            }
            for (field, term) in [
                ("subject", "稀有预算审核"),
                ("body", "稀有正文检索标记"),
                ("body", "虚构"),
            ] {
                r.query.search_field = field.into();
                r.query.search = term.into();
                for temperature in ["new query", "hot"] {
                    let start = std::time::Instant::now();
                    let page = store.mail_page(&r).unwrap();
                    let elapsed = start.elapsed();
                    println!("{mode:?} {temperature} {field} literal chars={} first={}ms returned={} matched={}",term.chars().count(),elapsed.as_millis(),page.snapshot.messages.len(),page.snapshot.matched);
                    assert!(page.snapshot.matched > 0);
                    assert!(
                        elapsed.as_secs_f64() <= 1.0,
                        "search first page exceeds 1 second"
                    );
                }
            }
        }
    }

    #[test]
    fn pinned_mails_promote_to_top_paginate_without_dupes_and_unpin_cleanly() {
        let (_dir, store) = seed(6);
        let db = store.db().unwrap();
        // Give each message a distinct strictly decreasing instant so order is deterministic.
        for i in 0..6 {
            let id = format!("fictional-{i:05}");
            let instant = 2461400.0 - (i as f64) * 0.01;
            db.execute(
                "UPDATE search_documents SET instant=?1 WHERE mail_id=?2",
                params![instant, id],
            )
            .unwrap();
        }
        materialize_graph(&db).unwrap();
        drop(db);

        let all_chrono = |mode: ListMode| -> Vec<String> {
            let mut req = request(mode, 2);
            req.query.view = "all".into();
            let mut ids = Vec::new();
            let mut cursor = String::new();
            for _ in 0..10 {
                req.cursor = cursor.clone();
                let page = store.mail_page(&req).unwrap();
                ids.extend(page.snapshot.messages.into_iter().map(|m| m.id));
                match page.next_cursor {
                    Some(c) if !c.is_empty() => cursor = c,
                    _ => break,
                }
            }
            ids
        };

        for mode in [ListMode::Conversations, ListMode::Messages] {
            let baseline = all_chrono(mode);
            assert_eq!(baseline.len(), 6, "mode={mode:?} baseline");
            let oldest = baseline.last().unwrap().clone();
            let second_oldest = baseline[baseline.len() - 2].clone();

            // Pin the oldest mail -> must jump to index 0 on page 1.
            store.change_mail(&oldest, "pin", "true").unwrap();
            let pinned_ids = all_chrono(mode);
            assert_eq!(pinned_ids.len(), 6, "mode={mode:?} len after pin");
            assert_eq!(pinned_ids[0], oldest, "mode={mode:?} promoted oldest");
            let unique: HashSet<&String> = pinned_ids.iter().collect();
            assert_eq!(unique.len(), 6, "mode={mode:?} zero duplicates after pin");

            // Check pinned flag is surfaced on the returned Mail DTO.
            let mut req = request(mode, 2);
            req.query.view = "all".into();
            let p1 = store.mail_page(&req).unwrap();
            assert!(p1.snapshot.messages[0].pinned);

            // Pin a second older mail -> most recently pinned sits first, zero dupes across pages.
            std::thread::sleep(std::time::Duration::from_millis(20));
            store.change_mail(&second_oldest, "pin", "true").unwrap();
            let two_pinned = all_chrono(mode);
            assert_eq!(two_pinned.len(), 6, "mode={mode:?} len with 2 pinned");
            let unique2: HashSet<&String> = two_pinned.iter().collect();
            assert_eq!(unique2.len(), 6, "mode={mode:?} zero dupes with 2 pinned");
            assert!(two_pinned[..2].contains(&oldest));
            assert!(two_pinned[..2].contains(&second_oldest));

            // Unpin both -> exact chronological order restored.
            store.change_mail(&oldest, "pin", "false").unwrap();
            store.change_mail(&second_oldest, "pin", "false").unwrap();
            let restored = all_chrono(mode);
            assert_eq!(restored, baseline, "mode={mode:?} restored after unpin");
        }
    }

    #[test]
    fn folder_candidates_cache_retains_multiple_folders_lru() {
        let cache: std::sync::Mutex<Vec<(i64, String, std::sync::Arc<Vec<ConvRow>>)>> =
            std::sync::Mutex::new(Vec::new());
        let make_row = |id: &str| {
            std::sync::Arc::new(vec![ConvRow {
                id: id.into(),
                instant: Some(1.0),
                root: id.into(),
            }])
        };
        cache_put_folder_candidates(&cache, 7, "INBOX".into(), make_row("inbox"));
        cache_put_folder_candidates(&cache, 7, "Work".into(), make_row("work"));
        cache_put_folder_candidates(&cache, 7, "Reports".into(), make_row("reports"));

        assert_eq!(
            cache_get_folder_candidates(&cache, 7, "INBOX")
                .unwrap()
                .first()
                .unwrap()
                .id,
            "inbox"
        );
        assert_eq!(
            cache_get_folder_candidates(&cache, 7, "Work")
                .unwrap()
                .first()
                .unwrap()
                .id,
            "work"
        );
        assert_eq!(
            cache_get_folder_candidates(&cache, 7, "Reports")
                .unwrap()
                .first()
                .unwrap()
                .id,
            "reports"
        );
        // Revision bump invalidates stale entries.
        assert!(cache_get_folder_candidates(&cache, 8, "INBOX").is_none());
    }

    #[test]
    fn ingest_preserves_pinned_flag() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        let raw_bytes = raw();
        assert!(store.ingest(&a, "INBOX", "10:1", &raw_bytes, false).unwrap());
        let mut req = request(ListMode::Messages, 10);
        req.query.view = "all".into();
        let mail_id = store.mail_page(&req).unwrap().snapshot.messages[0].id.clone();

        store.change_mail(&mail_id, "pin", "true").unwrap();
        // Re-ingest same message payload (e.g., from another folder / flag sync).
        let _ = store.ingest(&a, "INBOX", "10:1", &raw_bytes, true).unwrap();
        let after = store.mail_page(&req).unwrap().snapshot.messages;
        let updated = after.iter().find(|m| m.id == mail_id).unwrap();
        assert!(updated.pinned, "re-ingest must preserve pinned flag");
    }

    #[test]
    fn folder_secondary_sources_tracks_cross_folder_copies_deactivation_and_matches_except() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        let msg = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Cross folder\r\nDate: Thu, 24 Dec 2026 10:00:00 +0800\r\nMessage-ID: <cross-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello cross folder.\r\n";
        assert!(store.ingest(&a, "INBOX", "1:10", msg, false).unwrap());
        // Same mail appears in Archive folder as secondary source.
        let _ = store.ingest(&a, "Archive", "2:20", msg, false).unwrap();
        store.ensure_conversation_graph().unwrap();

        let db = store.db().unwrap();
        let collect = |sql: &str| -> Vec<String> {
            let mut st = db.prepare(sql).unwrap();
            let mut out: Vec<String> = st
                .query_map(
                    params![a.id, "Archive", 0i64, Value::Null, Value::Null],
                    |r| r.get::<_, String>(0),
                )
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            out.sort();
            out
        };
        let legacy = collect(FOLDER_SECONDARY_SQL);
        let fast = collect(FOLDER_SECONDARY_FAST_SQL);
        assert_eq!(legacy.len(), 1);
        assert_eq!(fast, legacy);

        // folder_conv_total agrees synchronously on fast vs legacy.
        let t_legacy = folder_conv_total(&db, &a.id, "Archive", 0, None, None, false).unwrap();
        let t_fast = folder_conv_total(&db, &a.id, "Archive", 0, None, None, true).unwrap();
        assert_eq!(t_fast, t_legacy);
        assert_eq!(t_fast, 1);

        // Deactivating the secondary source hides it identically in both queries.
        db.execute(
            "UPDATE sources SET active=0 WHERE account_id=?1 AND folder='Archive' AND remote_id='2:20'",
            params![a.id],
        )
        .unwrap();
        assert_eq!(collect(FOLDER_SECONDARY_SQL), Vec::<String>::new());
        assert_eq!(collect(FOLDER_SECONDARY_FAST_SQL), Vec::<String>::new());
        assert_eq!(
            folder_conv_total(&db, &a.id, "Archive", 0, None, None, true).unwrap(),
            0
        );
    }

    #[test]
    fn simple_global_conv_aggregate_matches_legacy_with_and_without_exclude_sent() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        let inbox_msg = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Thread S\r\nDate: Thu, 24 Dec 2026 09:00:00 +0800\r\nMessage-ID: <s-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nFirst.\r\n";
        let sent_msg = b"From: bob@example.com\r\nTo: alice@example.com\r\nSubject: Re: Thread S\r\nDate: Thu, 24 Dec 2026 10:00:00 +0800\r\nMessage-ID: <s-2@example.com>\r\nIn-Reply-To: <s-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nReply from sent.\r\n";
        assert!(store.ingest(&a, "INBOX", "1:1", inbox_msg, false).unwrap());
        assert!(store.ingest(&a, "Sent", "2:1", sent_msg, true).unwrap());
        store.ensure_conversation_graph().unwrap();

        let db = store.db().unwrap();
        let root: String = db
            .query_row("SELECT root FROM conversation_counts LIMIT 1", [], |r| r.get(0))
            .unwrap();
        for exclude_sent in [false, true] {
            let mut req = request(ListMode::Conversations, 10);
            req.query.view = "all".into();
            req.query.exclude_sent = exclude_sent;
            let fast = try_simple_global_conv_flags(&db, &req, None, None, true, &[root.clone()])
                .unwrap()
                .expect("fast path must trigger");
            let mut values = bindings(&req, None, None, false);
            values.push(Value::from(root.clone()));
            let legacy: (i64, i64, i64) = db
                .query_row(
                    &conv_flags_sql(true, 1),
                    params_from_iter(values.iter()),
                    |r| Ok((r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            let got = fast.get(&root).unwrap();
            assert_eq!(
                (got.is_read, got.starred, got.has_attachments),
                legacy,
                "exclude_sent={exclude_sent}"
            );
        }
    }

    #[test]
    fn simple_global_conv_aggregate_handles_sent_outbox_and_remove_live_updates_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        // Account has a remote_folders row named 'Sent' without 'sent' role, plus a sent outbox row.
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO remote_folders(account_id,name,data) VALUES(?1,'Sent',?2)",
                params![
                    a.id,
                    r#"{"accountId":"acc","name":"Sent","displayName":"Sent","delimiter":"/","selectable":true,"roles":[]}"#
                ],
            )
            .unwrap();
        let inbox_msg = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Outbox T\r\nDate: Thu, 24 Dec 2026 09:00:00 +0800\r\nMessage-ID: <ob-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nFirst.\r\n";
        let sent_msg = b"From: bob@example.com\r\nTo: alice@example.com\r\nSubject: Re: Outbox T\r\nDate: Thu, 24 Dec 2026 10:00:00 +0800\r\nMessage-ID: <ob-2@example.com>\r\nIn-Reply-To: <ob-1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSent reply.\r\n";
        assert!(store.ingest(&a, "INBOX", "1:1", inbox_msg, true).unwrap());
        assert!(store.ingest(&a, "Sent", "outbox-uuid-1", sent_msg, false).unwrap());
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO outbox(id,status,data,raw) VALUES('outbox-uuid-1','sent','{}',X'')",
                [],
            )
            .unwrap();
        store.ensure_conversation_graph().unwrap();

        let db = store.db().unwrap();
        let root: String = db
            .query_row("SELECT root FROM conversation_counts LIMIT 1", [], |r| r.get(0))
            .unwrap();
        for exclude_sent in [false, true] {
            let mut req = request(ListMode::Conversations, 10);
            req.query.view = "all".into();
            req.query.exclude_sent = exclude_sent;
            let fast = try_simple_global_conv_flags(&db, &req, None, None, true, &[root.clone()])
                .unwrap()
                .expect("fast path must trigger even with sent outbox rows");
            let mut values = bindings(&req, None, None, false);
            values.push(Value::from(root.clone()));
            let legacy: (i64, i64, i64) = db
                .query_row(
                    &conv_flags_sql(true, 1),
                    params_from_iter(values.iter()),
                    |r| Ok((r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            let got = fast.get(&root).unwrap();
            assert_eq!(
                (got.is_read, got.starred, got.has_attachments),
                legacy,
                "outbox exclude_sent={exclude_sent}"
            );
        }

        // Incremental remove_message_live_in decrements conversation_counts accurately.
        let sent_id: String = db
            .query_row(
                "SELECT mail_id FROM sources WHERE remote_id='outbox-uuid-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conversation::remove_message_live_in(&db, &sent_id).unwrap();
        let cnt: i64 = db
            .query_row(
                "SELECT count FROM conversation_counts WHERE root=?1 AND trashed=0",
                [&root],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cnt, 1);

        // save_rules error includes offending rule name.
        let bad = Rule {
            id: "bad-admin".into(),
            name: "admin".into(),
            account_id: a.id.clone(),
            enabled: true,
            mode: "all".into(),
            conditions: vec![Condition {
                field: "sender".into(),
                operator: "contains".into(),
                value: "admin@example.com".into(),
            }],
            actions: vec![RuleAction {
                action: "serverMove".into(),
                destination: "INBOX".into(),
                source_folder: "INBOX".into(),
            }],
            action: "serverMove".into(),
            destination: "INBOX".into(),
            source_folder: "INBOX".into(),
            stop: true,
        };
        let err_msg = store.save_rules(&[bad]).unwrap_err();
        assert!(err_msg.contains("admin"), "err_msg={err_msg}");
    }

    #[test]
    fn pinned_items_promote_only_when_matching_active_search() {
        let (_dir, store) = seed_with_distribution(40, true);
        let db = store.db().unwrap();
        let target_id: String = db
            .query_row(
                "SELECT id FROM message_listing WHERE json_extract(data,'$.subject') LIKE '稀有预算审核%' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let nonmatch_id: String = db
            .query_row(
                "SELECT id FROM message_listing WHERE id!=?1 ORDER BY json_extract(data,'$.date') ASC LIMIT 1",
                [&target_id],
                |r| r.get(0),
            )
            .unwrap();
        store.change_mail(&target_id, "pin", "true").unwrap();
        store.change_mail(&nonmatch_id, "pin", "true").unwrap();

        for mode in [ListMode::Conversations, ListMode::Messages] {
            // Unfiltered page promotes both pinned items to the top.
            let mut req = request(mode, 10);
            req.query.view = "all".into();
            let page = store.mail_page(&req).unwrap();
            assert!(
                page.snapshot.messages.iter().take(2).all(|m| m.pinned),
                "expected pinned items at top in mode={mode:?}"
            );

            // Searching for a term that matches only target_id must NOT promote nonmatch_id.
            let mut sreq = request(mode, 10);
            sreq.query.view = "all".into();
            sreq.query.search = "稀有预算审核".into();
            let spage = store.mail_page(&sreq).unwrap();
            assert_eq!(spage.snapshot.messages.len(), 1, "mode={mode:?}");
            assert_eq!(spage.snapshot.messages[0].id, target_id, "mode={mode:?}");
            assert!(spage.snapshot.messages[0].pinned, "mode={mode:?}");
        }
    }

    #[test]
    fn body_coverage_matches_scopes_and_reuses_cache_across_keywords() {
        let (_dir, store) = seed_with_distribution(60, true);
        let mut req1 = request(ListMode::Conversations, 20);
        req1.query.view = "all".into();
        req1.query.search = "稀有预算审核".into();
        let page1 = store.mail_page(&req1).unwrap();
        assert_eq!(
            (page1.body_coverage.known, page1.body_coverage.unknown),
            (40, 20)
        );
        let cache_key_1 = store
            .coverage_cache
            .lock()
            .unwrap()
            .as_ref()
            .map(|(k, _, _)| k.clone())
            .unwrap();

        // Changing only the search keyword hits the exact same coverage_scope key.
        let mut req2 = request(ListMode::Conversations, 20);
        req2.query.view = "all".into();
        req2.query.search = "项目通知".into();
        let page2 = store.mail_page(&req2).unwrap();
        assert_eq!(
            (page2.body_coverage.known, page2.body_coverage.unknown),
            (40, 20)
        );
        let cache_key_2 = store
            .coverage_cache
            .lock()
            .unwrap()
            .as_ref()
            .map(|(k, _, _)| k.clone())
            .unwrap();
        assert_eq!(cache_key_1, cache_key_2);

        // Local view contains only saved_locally=1 rows.
        let mut lreq = request(ListMode::Conversations, 20);
        lreq.query.view = "local".into();
        lreq.query.search = "项目通知".into();
        let lpage = store.mail_page(&lreq).unwrap();
        assert_eq!(
            (lpage.body_coverage.known, lpage.body_coverage.unknown),
            (40, 0)
        );
    }

    #[test]
    fn selective_filtered_views_and_body_coverage_subtraction_match_legacy() {
        let (_dir, store) = seed_with_distribution(80, true);
        let db = store.db().unwrap();
        // Verify unread, starred, trash, local, and unread_only return exact counts immediately.
        for (view, unread_only) in [
            ("unread", false),
            ("all", true),
            ("starred", false),
            ("local", false),
            ("trash", false),
            ("sent", false),
        ] {
            let mut req = request(ListMode::Conversations, 20);
            req.query.view = view.into();
            req.query.unread_only = unread_only;
            let page = store.mail_page(&req).unwrap();
            let expected = compute_conv_total(&db, &req, None, None, true).unwrap();
            assert!(!page.total_pending, "view={view} unread_only={unread_only}");
            assert_eq!(
                page.snapshot.matched, expected,
                "view={view} unread_only={unread_only}"
            );
            assert_eq!(
                page.snapshot.messages.len() as u64,
                expected.min(20),
                "view={view} unread_only={unread_only}"
            );
        }
        // Verify body_coverage subtraction with exclude_sent=true and a sent folder.
        let a = account();
        store
            .save_remote_folders(
                &a.id,
                &[
                    folder(&a, "INBOX"),
                    RemoteFolder {
                        account_id: a.id.clone(),
                        detected_roles: None,
                        name: "SentBox".into(),
                        display_name: "SentBox".into(),
                        delimiter: None,
                        selectable: true,
                        sync_error: None,
                        roles: vec![FolderRole::Sent],
                    },
                ],
            )
            .unwrap();
        let sent_id: String = db
            .query_row("SELECT id FROM message_listing LIMIT 1", [], |r| r.get(0))
            .unwrap();
        db.execute(
            "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES(?1,'SentBox','1:99',?2,1)",
            params![a.id, sent_id],
        )
        .unwrap();
        let mut sreq = request(ListMode::Conversations, 20);
        sreq.query.view = "all".into();
        sreq.query.exclude_sent = true;
        sreq.query.search = "项目通知".into();
        let spage = store.mail_page(&sreq).unwrap();
        assert_eq!(
            spage.body_coverage.known + spage.body_coverage.unknown,
            79,
            "subtraction must exclude the 1 sent message"
        );
    }

    #[test]
    fn folder_first_scoped_search_matches_full_scan() {
        let (_dir, store) = seed_with_distribution(50, true);
        let a = account();
        store.save_remote_folders(&a.id, &[folder(&a, "INBOX")]).unwrap();
        let mut req = request(ListMode::Conversations, 50);
        req.query.account_id = a.id.clone();
        req.query.remote_folder = "INBOX".into();
        req.query.view = "remote".into();
        req.query.search = "稀有预算审核".into();
        let page = store.mail_page(&req).unwrap();
        assert_eq!(page.snapshot.matched, 1);
        assert!(page.snapshot.messages[0].subject.contains("稀有预算审核"));
    }

    #[test]
    fn conversation_row_preview_uses_latest_cross_folder_non_draft_reply() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = account();
        store.save_account(&a).unwrap();
        store
            .save_remote_folders(&a.id, &[folder(&a, "INBOX"), folder(&a, "Team")])
            .unwrap();

        let original = b"From: Alice <alice@example.com>\r\nTo: test@example.com\r\nSubject: Shipment 42\r\nDate: Tue, 29 Sep 2026 10:00:00 +0800\r\nMessage-ID: <ship-42-1@example.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThis is a much longer original inquiry message in INBOX asking about shipping schedule and container details.\r\n";
        let reply = b"From: Bob <bob@example.com>\r\nTo: alice@example.com\r\nSubject: Re: Shipment 42\r\nDate: Tue, 29 Sep 2026 11:00:00 +0800\r\nMessage-ID: <ship-42-2@example.com>\r\nIn-Reply-To: <ship-42-1@example.com>\r\nReferences: <ship-42-1@example.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nOK confirmed!\r\n";
        store.ingest(&a, "INBOX", "1:1", original, false).unwrap();
        store.ingest(&a, "Team", "2:1", reply, false).unwrap();

        let mut req = request(ListMode::Conversations, 20);
        req.query.account_id = a.id.clone();
        req.query.remote_folder = "INBOX".into();
        req.query.view = "remote".into();
        let page = store.mail_page(&req).unwrap();
        assert_eq!(page.snapshot.messages.len(), 1);
        assert_eq!(page.snapshot.messages[0].conversation_count, 2);
        assert_eq!(page.snapshot.messages[0].preview, "OK confirmed!");
    }
}
