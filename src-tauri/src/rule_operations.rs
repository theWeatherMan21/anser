//! Rules schedule existing durable directory operations. A match and its task
//! are committed together; repeats cannot replay COPY/MOVE, including failures.
use crate::{archive, models::*, rules, store::Store};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleExecution {
    pub id: String,
    #[serde(default)]
    pub rule_id: String,
    pub rule_name: String,
    #[serde(default)]
    pub mail_id: String,
    pub account_email: String,
    #[serde(default)]
    pub sender: String,
    pub subject: String,
    pub action: String,
    pub source: String,
    pub target: String,
    pub status: String,
    pub error: String,
    pub operation_id: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleHistorySummary {
    pub rule_id: String,
    pub total: u64,
    pub completed: u64,
    #[serde(default)]
    pub completed_24h: u64,
    pub pending: u64,
    pub attention: u64,
    pub last_at: String,
    #[serde(default)]
    pub top_error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleBlockReason {
    pub source: String,
    pub code: String,
    pub raw_error: String,
    pub count: u64,
    pub affected_rules: Vec<String>,
    pub sample_folders: Vec<String>,
    pub latest_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleRunPerRuleCount {
    pub rule_id: String,
    pub rule_name: String,
    pub queued: u64,
    pub blocked: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDiagnostics {
    pub runs_queued: u64,
    pub runs_running: u64,
    pub runs_paused: u64,
    pub runs_blocked: u64,
    pub runs_completed_24h: u64,
    pub dir_ops_queued: u64,
    pub dir_ops_blocked: u64,
    pub dir_ops_completed_24h: u64,
    pub exec_blocked: u64,
    pub active_run_step: String,
    pub active_run_folder: String,
    pub blocked_reasons: Vec<RuleBlockReason>,
    pub per_rule_runs: Vec<RuleRunPerRuleCount>,
}

fn classify_block_reason(raw_error: &str) -> &'static str {
    let lower = raw_error.to_ascii_lowercase();
    if raw_error.contains("内容已变化") || raw_error.contains("原件") {
        "content_changed"
    } else if raw_error.contains("多个来源")
        || raw_error.contains("多个邮件来源")
        || raw_error.contains("多个邮件编号")
    {
        "duplicate_source"
    } else if raw_error.contains("已指向其他本地记录") || raw_error.contains("已关联其他邮件") {
        "target_conflict"
    } else if raw_error.contains("TLS")
        || raw_error.contains("连接")
        || lower.contains("timeout")
        || lower.contains("temporarily unavailable")
        || lower.contains("network")
        || lower.contains("disconnected")
    {
        "network"
    } else if raw_error.contains("隔离") {
        "folder_isolated"
    } else if raw_error.contains("配置已变化")
        || raw_error.contains("已删除")
        || raw_error.contains("停用")
    {
        "config_changed"
    } else if raw_error.contains("解码") {
        "decode_error"
    } else {
        "other"
    }
}

pub(crate) fn base_rule_id(id: &str) -> String {
    id.split('#').next().unwrap_or(id).to_string()
}

pub(crate) fn ensure_history_tables(db: &rusqlite::Connection) -> Result<()> {
    let has_local_table: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='rule_local_history')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    let has_rule_recent_index: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_index_list('rule_executions') WHERE name='rule_execution_rule_recent')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if has_local_table && has_rule_recent_index {
        return Ok(());
    }
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS rule_execution_rule_recent ON rule_executions(rule_id, updated_at DESC);
        CREATE TABLE IF NOT EXISTS rule_local_history(
          id TEXT PRIMARY KEY,
          rule_id TEXT NOT NULL,
          rule_name TEXT NOT NULL,
          mail_id TEXT NOT NULL,
          account_email TEXT NOT NULL DEFAULT '',
          sender TEXT NOT NULL DEFAULT '',
          subject TEXT NOT NULL DEFAULT '',
          action TEXT NOT NULL,
          source TEXT NOT NULL DEFAULT '',
          target TEXT NOT NULL DEFAULT '',
          status TEXT NOT NULL DEFAULT 'completed',
          error TEXT NOT NULL DEFAULT '',
          updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS rule_local_history_rule ON rule_local_history(rule_id, updated_at DESC);
        CREATE INDEX IF NOT EXISTS rule_local_history_recent ON rule_local_history(updated_at DESC);",
    )
    .map_err(err)
}

pub fn initialize(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS rule_executions(
        id TEXT PRIMARY KEY,rule_id TEXT NOT NULL,mail_id TEXT NOT NULL,
        fingerprint TEXT NOT NULL,rule_data TEXT NOT NULL,data TEXT NOT NULL,
        operation_id TEXT,status TEXT NOT NULL,error TEXT NOT NULL DEFAULT '',
        updated_at TEXT NOT NULL,UNIQUE(rule_id,mail_id,fingerprint));
        CREATE INDEX IF NOT EXISTS rule_execution_recent ON rule_executions(updated_at);",
    )
    .map_err(err)?;
    ensure_history_tables(db)
}
fn fingerprint(rule: &Rule) -> Result<String> {
    // Renaming/enabling a rule doesn't create a new remote action.
    let mut frozen = rule.clone();
    frozen.name.clear();
    frozen.enabled = true;
    Ok(archive::digest(&serde_json::to_vec(&frozen).map_err(err)?))
}
impl Store {
    pub fn rule_has_source(&self, rule: &Rule, mail: &Mail) -> Result<bool> {
        Self::rule_has_source_in(&*self.db()?, rule, mail)
    }
    pub(crate) fn resolve_rule_source_folders_in(
        db: &rusqlite::Connection,
        rule: &Rule,
        mail: &Mail,
    ) -> Result<Vec<String>> {
        if !rules::is_all_source_folders(&rule.source_folder) {
            let exists: bool = db
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM sources WHERE account_id=?1 AND mail_id=?2 AND folder=?3 AND active=1)",
                )
                .map_err(err)?
                .query_row(params![mail.account_id, mail.id, rule.source_folder], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            return Ok(if exists {
                vec![rule.source_folder.clone()]
            } else {
                Vec::new()
            });
        }
        let mut stmt = db
            .prepare_cached(
                "SELECT s.folder FROM sources s
                 WHERE s.account_id=?1 AND s.mail_id=?2 AND s.active=1
                   AND lower(s.folder) != lower(?3)
                   AND NOT EXISTS (
                     SELECT 1 FROM remote_folders rf,
                       json_each(COALESCE(json_extract(rf.data,'$.roles'),'[]')) r
                     WHERE rf.account_id=s.account_id AND rf.name=s.folder
                       AND r.value IN ('sent','drafts','trash','junk')
                   )
                   AND (
                     EXISTS (
                       SELECT 1 FROM remote_folders rf
                       WHERE rf.account_id=s.account_id AND rf.name=s.folder
                     )
                     OR lower(s.folder) NOT IN (
                       'sent','sent messages','sent items','drafts','trash','bin','deleted messages','junk','spam'
                     )
                   )
                 ORDER BY s.rowid",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map(params![mail.account_id, mail.id, rule.destination], |r| {
                r.get::<_, String>(0)
            })
            .map_err(err)?;
        rows.map(|r| r.map_err(err)).collect()
    }
    pub(crate) fn resolve_rule_source_folder_in(
        db: &rusqlite::Connection,
        rule: &Rule,
        mail: &Mail,
    ) -> Result<Option<String>> {
        if !rules::is_all_source_folders(&rule.source_folder) {
            return Ok(Some(rule.source_folder.clone()));
        }
        Ok(Self::resolve_rule_source_folders_in(db, rule, mail)?
            .into_iter()
            .next())
    }
    pub(crate) fn rule_has_source_in(
        db: &rusqlite::Connection,
        rule: &Rule,
        mail: &Mail,
    ) -> Result<bool> {
        Ok(!Self::resolve_rule_source_folders_in(db, rule, mail)?.is_empty())
    }
    pub fn apply_remote_rule(&self, rule: &Rule, mail: &Mail, retry: bool) -> Result<bool> {
        rules::validate(rule)?;
        let groups = self.contact_group_map_for_rules(std::slice::from_ref(rule))?;
        if !rules::remote(rule)
            || rules::match_state_with_groups(rule, mail, rules::body_available(&mail), &groups)
                != rules::MatchState::Match
        {
            return Err("邮件不匹配此服务器规则".into());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let result = Self::apply_remote_rule_in(&tx, rule, mail, retry)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }
    pub(crate) fn apply_remote_rule_in(
        tx: &rusqlite::Connection,
        rule: &Rule,
        mail: &Mail,
        retry: bool,
    ) -> Result<bool> {
        rules::validate(rule)?;
        let frozen = fingerprint(rule)?;
        let is_wildcard = rules::is_all_source_folders(&rule.source_folder);
        let matched_sources = Self::resolve_rule_source_folders_in(tx, rule, mail)?;
        let has_source = !matched_sources.is_empty();
        let existing: Option<(String, Option<String>, String)> = tx.query_row("SELECT id,operation_id,status FROM rule_executions WHERE rule_id=?1 AND mail_id=?2 AND fingerprint=?3",params![rule.id,mail.id,frozen],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
        if !has_source {
            if retry {
                return Err("邮件已不在规则的来源文件夹，请重新收取后核对".into());
            }
            return Ok(false);
        }
        if let Some((_, task, status)) = &existing {
            if !retry {
                return Ok(true);
            } // Still counts as a match for stop ordering.
            if task.is_some() || status != "blocked" {
                return Err("已有服务器任务，请在设置的文件夹操作中处理，不会重复执行规则".into());
            }
        }
        let data: String = tx
            .query_row(
                "SELECT data FROM accounts WHERE id=?1",
                [&mail.account_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        let account: Account = serde_json::from_str(&data).map_err(err)?;
        // A savepoint leaves a rejected enqueue with no partial journal writes.
        tx.execute_batch("SAVEPOINT rule_enqueue").map_err(err)?;
        let (concrete_source, source_count): (String, u32) = if is_wildcard {
            (matched_sources[0].clone(), matched_sources.len() as u32)
        } else {
            let count: u32 = tx
                .query_row(
                    "SELECT COUNT(*) FROM sources WHERE account_id=?1 AND mail_id=?2 AND folder=?3 AND active=1",
                    params![mail.account_id, mail.id, rule.source_folder],
                    |r| r.get(0),
                )
                .map_err(err)?;
            (rule.source_folder.clone(), count)
        };
        let queued = if source_count != 1 {
            Err(if is_wildcard {
                "邮件同时存在于多个来源文件夹，无法自动确定移动来源，请先核对".into()
            } else {
                "来源目录包含多个邮件来源，无法确定规则操作对象，请先核对".into()
            })
        } else if account.provider == "gmail" {
            Err("Gmail 标签规则尚未支持，请使用本地归类动作".into())
        } else {
            Self::queue_directory_in(
                &tx,
                mail,
                &concrete_source,
                &rule.destination,
                if rule.action == "serverCopy" {
                    "copy"
                } else {
                    "move"
                },
            )
        };
        let (operation_id, status, error) = match queued {
            Ok(id) => {
                tx.execute_batch("RELEASE rule_enqueue").map_err(err)?;
                (Some(id), "queued", String::new())
            }
            Err(error) => {
                tx.execute_batch("ROLLBACK TO rule_enqueue; RELEASE rule_enqueue;")
                    .map_err(err)?;
                (None, "blocked", error)
            }
        };
        let execution = RuleExecution {
            id: existing
                .map(|v| v.0)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            rule_id: base_rule_id(&rule.id),
            rule_name: rule.name.clone(),
            mail_id: mail.id.clone(),
            account_email: account.email,
            sender: mail.sender.clone(),
            subject: mail.subject.clone(),
            action: rule.action.clone(),
            source: concrete_source,
            target: rule.destination.clone(),
            status: status.into(),
            error: error.clone(),
            operation_id: operation_id.clone(),
            updated_at: chrono::Utc::now().to_rfc3339(),
        };
        tx.execute("INSERT INTO rule_executions(id,rule_id,mail_id,fingerprint,rule_data,data,operation_id,status,error,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(rule_id,mail_id,fingerprint) DO UPDATE SET operation_id=excluded.operation_id,status=excluded.status,error=excluded.error,updated_at=excluded.updated_at",params![execution.id,rule.id,mail.id,frozen,serde_json::to_string(rule).map_err(err)?,serde_json::to_string(&execution).map_err(err)?,operation_id,status,error,execution.updated_at]).map_err(err)?;
        Ok(true)
    }
    pub(crate) fn unqueued_rule_failure_in(
        db: &rusqlite::Connection,
        rule: &Rule,
        mail_id: &str,
    ) -> Result<bool> {
        db.query_row("SELECT EXISTS(SELECT 1 FROM rule_executions WHERE rule_id=?1 AND mail_id=?2 AND fingerprint=?3 AND status='blocked' AND operation_id IS NULL)",params![rule.id,mail_id,fingerprint(rule)?],|row|row.get(0)).map_err(err)
    }
    pub fn retry_rule_execution(&self, id: &str) -> Result<()> {
        let (rule_id, mail_id, frozen): (String,String,String) = self.db()?.query_row("SELECT rule_id,mail_id,fingerprint FROM rule_executions WHERE id=?1 AND operation_id IS NULL AND status='blocked'",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_| "此规则记录不能重试，请查看关联服务器任务")?;
        let configured = self.rules()?;
        let rule = rules::expand(&configured)
            .into_iter()
            .find(|r| r.id == rule_id && r.enabled)
            .ok_or("规则已删除或停用，不能重试")?;
        if fingerprint(&rule)? != frozen {
            return Err("规则配置已变化，请预览新规则后执行，旧记录保留".into());
        }
        if Self::rule_blocks_move(&*self.db()?, &mail_id)? {
            return Err(
                "关联规则链尚未完成，请在规则处理任务中重新核对，不会提前入队服务器动作".into(),
            );
        }
        let mail = self.mail(&mail_id)?;
        let groups = self.contact_group_map_for_rules(std::slice::from_ref(&rule))?;
        if !rules::matches_with_groups(&rule, &mail, &groups) {
            return Err("邮件已不再匹配规则".into());
        }
        self.apply_remote_rule(&rule, &mail, true)?;
        Ok(())
    }
    pub fn dismiss_rule_execution(&self, id: &str) -> Result<()> {
        let now = chrono::Utc::now().to_rfc3339();
        let updated = self
            .db()?
            .execute(
                "UPDATE rule_executions SET status='cancelled', error='已手动忽略', updated_at=?2
                 WHERE id=?1 AND operation_id IS NULL AND status='blocked'",
                params![id, now],
            )
            .map_err(err)?;
        if updated != 1 {
            return Err("仅未入队的阻塞记录可直接忽略，已入队任务请在服务器任务中取消".into());
        }
        Ok(())
    }
    pub fn dismiss_blocked_rule_executions(&self, rule_id: Option<&str>) -> Result<u64> {
        let now = chrono::Utc::now().to_rfc3339();
        let filter = rule_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(base_rule_id);
        let db = self.db()?;
        let updated = if let Some(rid) = filter {
            let prefix = format!("{rid}#%");
            db.execute(
                "UPDATE rule_executions SET status='cancelled', error='已手动忽略', updated_at=?3
                 WHERE operation_id IS NULL AND status='blocked' AND (rule_id=?1 OR rule_id LIKE ?2)",
                params![rid, prefix, now],
            )
            .map_err(err)?
        } else {
            db.execute(
                "UPDATE rule_executions SET status='cancelled', error='已手动忽略', updated_at=?1
                 WHERE operation_id IS NULL AND status='blocked'",
                params![now],
            )
            .map_err(err)?
        };
        Ok(updated as u64)
    }
    pub(crate) fn record_local_rule_execution_in(
        tx: &rusqlite::Connection,
        rule: &Rule,
        mail: &Mail,
        source: &str,
        target: &str,
    ) -> Result<()> {
        ensure_history_tables(tx)?;
        let now = chrono::Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO rule_local_history(id,rule_id,rule_name,mail_id,account_email,sender,subject,action,source,target,status,error,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'completed','',?11)",
            params![
                id,
                base_rule_id(&rule.id),
                rule.name,
                mail.id,
                mail.account_email,
                mail.sender,
                mail.subject,
                rule.action,
                source,
                target,
                now,
            ],
        )
        .map_err(err)?;
        // Cap local rule audit rows to keep database compact.
        tx.execute(
            "DELETE FROM rule_local_history WHERE id IN (
                SELECT id FROM rule_local_history ORDER BY updated_at DESC, rowid DESC LIMIT -1 OFFSET 5000
            )",
            [],
        )
        .map_err(err)?;
        Ok(())
    }

    pub fn rule_executions(&self) -> Result<Vec<RuleExecution>> {
        let db = self.db()?;
        let mut st = db.prepare(
            "SELECT e.data,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN 'blocked' ELSE COALESCE(d.status,e.status) END,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN '关联服务器任务已移除，请核对目录状态；不会自动重发' ELSE COALESCE(d.error,e.error) END,
                    e.operation_id,
                    e.updated_at,
                    e.rule_id,
                    e.mail_id,
                    COALESCE(NULLIF(json_extract(e.data,'$.sender'),''), json_extract(ml.data,'$.sender'), '')
             FROM rule_executions e
             LEFT JOIN directory_operations d ON d.id=e.operation_id
             LEFT JOIN message_listing ml ON ml.id=e.mail_id
             ORDER BY e.updated_at DESC, e.rowid DESC
             LIMIT 50",
        ).map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })
            .map_err(err)?;
        rows.map(|row| {
            let (data, status, error, task, time, rule_id, mail_id, sender) = row.map_err(err)?;
            let mut execution: RuleExecution = serde_json::from_str(&data).map_err(err)?;
            execution.status = status;
            execution.error = error;
            execution.operation_id = task;
            execution.updated_at = time;
            execution.rule_id = base_rule_id(&rule_id);
            execution.mail_id = mail_id;
            execution.sender = sender;
            for name in [&mut execution.source, &mut execution.target] {
                *name = crate::remote::display_name(name);
            }
            Ok(execution)
        })
        .collect()
    }

    pub fn rule_history(
        &self,
        rule_id: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<RuleExecution>> {
        let cap = limit.unwrap_or(80).clamp(1, 300) as usize;
        let db = self.db()?;
        ensure_history_tables(&db)?;
        let filter = rule_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(base_rule_id);
        let mut combined = Vec::new();

        // 1. Server rule executions joined with live directory_operations status + sender lookup
        let server_sql = if filter.is_some() {
            "SELECT e.data,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN 'blocked' ELSE COALESCE(d.status,e.status) END,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN '关联服务器任务已移除，请核对目录状态；不会自动重发' ELSE COALESCE(d.error,e.error) END,
                    e.operation_id,
                    e.updated_at,
                    e.rule_id,
                    e.mail_id,
                    COALESCE(NULLIF(json_extract(e.data,'$.sender'),''), json_extract(ml.data,'$.sender'), '')
             FROM rule_executions e
             LEFT JOIN directory_operations d ON d.id=e.operation_id
             LEFT JOIN message_listing ml ON ml.id=e.mail_id
             WHERE e.rule_id=?1 OR e.rule_id LIKE ?2
             ORDER BY e.updated_at DESC, e.rowid DESC
             LIMIT ?3"
        } else {
            "SELECT e.data,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN 'blocked' ELSE COALESCE(d.status,e.status) END,
                    CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN '关联服务器任务已移除，请核对目录状态；不会自动重发' ELSE COALESCE(d.error,e.error) END,
                    e.operation_id,
                    e.updated_at,
                    e.rule_id,
                    e.mail_id,
                    COALESCE(NULLIF(json_extract(e.data,'$.sender'),''), json_extract(ml.data,'$.sender'), '')
             FROM rule_executions e
             LEFT JOIN directory_operations d ON d.id=e.operation_id
             LEFT JOIN message_listing ml ON ml.id=e.mail_id
             ORDER BY e.updated_at DESC, e.rowid DESC
             LIMIT ?1"
        };
        {
            let mut st = db.prepare(server_sql).map_err(err)?;
            let map_row = |r: &rusqlite::Row<'_>| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            };
            let rows: Vec<_> = if let Some(ref rid) = filter {
                let prefix = format!("{rid}#%");
                st.query_map(params![rid, prefix, cap as i64], map_row)
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?
            } else {
                st.query_map(params![cap as i64], map_row)
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?
            };
            for (data, status, error, task, time, rid, mail_id, sender) in rows {
                let mut execution: RuleExecution = serde_json::from_str(&data).map_err(err)?;
                execution.status = status;
                execution.error = error;
                execution.operation_id = task;
                execution.updated_at = time;
                execution.rule_id = base_rule_id(&rid);
                execution.mail_id = mail_id;
                execution.sender = sender;
                for name in [&mut execution.source, &mut execution.target] {
                    *name = crate::remote::display_name(name);
                }
                combined.push(execution);
            }
        }

        // 2. Local rule executions
        let local_sql = if filter.is_some() {
            "SELECT id,rule_id,rule_name,mail_id,account_email,sender,subject,action,source,target,status,error,updated_at
             FROM rule_local_history
             WHERE rule_id=?1
             ORDER BY updated_at DESC, rowid DESC
             LIMIT ?2"
        } else {
            "SELECT id,rule_id,rule_name,mail_id,account_email,sender,subject,action,source,target,status,error,updated_at
             FROM rule_local_history
             ORDER BY updated_at DESC, rowid DESC
             LIMIT ?1"
        };
        {
            let mut st = db.prepare(local_sql).map_err(err)?;
            let map_local = |r: &rusqlite::Row<'_>| {
                Ok(RuleExecution {
                    id: r.get(0)?,
                    rule_id: r.get(1)?,
                    rule_name: r.get(2)?,
                    mail_id: r.get(3)?,
                    account_email: r.get(4)?,
                    sender: r.get(5)?,
                    subject: r.get(6)?,
                    action: r.get(7)?,
                    source: r.get(8)?,
                    target: r.get(9)?,
                    status: r.get(10)?,
                    error: r.get(11)?,
                    operation_id: None,
                    updated_at: r.get(12)?,
                })
            };
            let rows = if let Some(ref rid) = filter {
                st.query_map(params![rid, cap as i64], map_local)
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?
            } else {
                st.query_map(params![cap as i64], map_local)
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?
            };
            combined.extend(rows);
        }

        combined.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        combined.truncate(cap);
        Ok(combined)
    }

    pub fn rule_history_summary(&self) -> Result<Vec<RuleHistorySummary>> {
        let db = self.db()?;
        ensure_history_tables(&db)?;
        let cutoff_24h = (chrono::Utc::now() - chrono::Duration::hours(24)).to_rfc3339();
        let mut by_rule: std::collections::BTreeMap<String, RuleHistorySummary> =
            std::collections::BTreeMap::new();
        let mut errors_by_rule: std::collections::BTreeMap<
            String,
            std::collections::HashMap<String, u64>,
        > = std::collections::BTreeMap::new();
        let mut record = |rule_id: String, status: &str, error: &str, updated_at: String| {
            let key = base_rule_id(&rule_id);
            let entry = by_rule.entry(key.clone()).or_insert_with(|| RuleHistorySummary {
                rule_id: key.clone(),
                ..Default::default()
            });
            entry.total += 1;
            match status {
                "completed" => {
                    entry.completed += 1;
                    if updated_at >= cutoff_24h {
                        entry.completed_24h += 1;
                    }
                }
                "blocked" | "uncertain" | "cleanup_uncertain" | "cleanup_blocked" => {
                    entry.attention += 1;
                    let trimmed = error.trim();
                    if !trimmed.is_empty() {
                        *errors_by_rule
                            .entry(key)
                            .or_default()
                            .entry(trimmed.to_string())
                            .or_insert(0) += 1;
                    }
                }
                "cancelled" => {}
                _ => entry.pending += 1,
            }
            if updated_at > entry.last_at {
                entry.last_at = updated_at;
            }
        };

        {
            let mut st = db
                .prepare(
                    "SELECT e.rule_id,
                            CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN 'blocked' ELSE COALESCE(d.status,e.status) END,
                            CASE WHEN e.operation_id IS NOT NULL AND d.id IS NULL THEN '关联服务器任务已移除，请核对目录状态；不会自动重发' ELSE COALESCE(NULLIF(d.error,''),e.error,'') END,
                            e.updated_at
                     FROM rule_executions e
                     LEFT JOIN directory_operations d ON d.id=e.operation_id",
                )
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (rid, status, error, updated_at) = row.map_err(err)?;
                record(rid, &status, &error, updated_at);
            }
        }

        {
            let mut st = db
                .prepare("SELECT rule_id, status, error, updated_at FROM rule_local_history")
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (rid, status, error, updated_at) = row.map_err(err)?;
                record(rid, &status, &error, updated_at);
            }
        }

        for (rid, counts) in errors_by_rule {
            if let Some(entry) = by_rule.get_mut(&rid) {
                if let Some((top, _)) = counts
                    .into_iter()
                    .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
                {
                    entry.top_error = top;
                }
            }
        }

        Ok(by_rule.into_values().collect())
    }

    pub fn rule_diagnostics(&self) -> Result<RuleDiagnostics> {
        let db = self.db()?;
        ensure_history_tables(&db)?;
        let now = chrono::Utc::now();
        let cutoff_24h_rfc3339 = (now - chrono::Duration::hours(24)).to_rfc3339();
        let cutoff_24h_ts = now.timestamp() - 86_400;

        let mut diag = RuleDiagnostics::default();
        let mut reason_map: std::collections::HashMap<(String, String), RuleBlockReason> =
            std::collections::HashMap::new();
        let mut per_rule_map: std::collections::BTreeMap<String, RuleRunPerRuleCount> =
            std::collections::BTreeMap::new();

        let add_reason = |map: &mut std::collections::HashMap<(String, String), RuleBlockReason>,
                          source: &str,
                          raw_error: &str,
                          rule_name: &str,
                          folder: &str,
                          updated_at: &str| {
            let trimmed = raw_error.trim();
            let normalized = if trimmed.is_empty() {
                "未知阻塞原因"
            } else {
                trimmed
            };
            let key = (source.to_string(), normalized.to_string());
            let entry = map.entry(key).or_insert_with(|| RuleBlockReason {
                source: source.to_string(),
                code: classify_block_reason(normalized).to_string(),
                raw_error: normalized.to_string(),
                count: 0,
                affected_rules: Vec::new(),
                sample_folders: Vec::new(),
                latest_at: String::new(),
            });
            entry.count += 1;
            if !rule_name.is_empty()
                && entry.affected_rules.len() < 6
                && !entry.affected_rules.iter().any(|r| r == rule_name)
            {
                entry.affected_rules.push(rule_name.to_string());
            }
            if !folder.is_empty()
                && entry.sample_folders.len() < 6
                && !entry.sample_folders.iter().any(|f| f == folder)
            {
                entry.sample_folders.push(folder.to_string());
            }
            if updated_at > entry.latest_at.as_str() {
                entry.latest_at = updated_at.to_string();
            }
        };

        // 1. Active/blocked rule_runs (indexed via rule_runs_pending(status, updated_at)).
        let mut top_queued: Option<(bool, String, String, String)> = None;
        {
            let mut st = db
                .prepare(
                    "SELECT status,
                            cursor,
                            error,
                            updated_at,
                            COALESCE(json_extract(data,'$.source.folder'),''),
                            COALESCE(json_extract(data,'$.rules[' || cursor || '].id'),''),
                            COALESCE(json_extract(data,'$.rules[' || cursor || '].name'),'')
                     FROM rule_runs
                     WHERE status IN ('queued','running','paused','blocked')",
                )
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, usize>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (status, _cursor, error, updated_at, raw_folder, raw_rule_id, rule_name) =
                    row.map_err(err)?;
                let folder = crate::remote::display_name(&raw_folder);
                let rid = base_rule_id(&raw_rule_id);
                match status.as_str() {
                    "queued" => {
                        diag.runs_queued += 1;
                        let is_inbox = raw_folder.eq_ignore_ascii_case("INBOX");
                        let replace = match &top_queued {
                            None => true,
                            Some((prev_inbox, prev_at, _, _)) => {
                                (is_inbox && !*prev_inbox)
                                    || (is_inbox == *prev_inbox && updated_at > *prev_at)
                            }
                        };
                        if replace {
                            top_queued = Some((
                                is_inbox,
                                updated_at.clone(),
                                rule_name.clone(),
                                folder.clone(),
                            ));
                        }
                    }
                    "running" => {
                        diag.runs_running += 1;
                        if diag.active_run_step.is_empty() {
                            diag.active_run_step = rule_name.clone();
                            diag.active_run_folder = folder.clone();
                        }
                    }
                    "paused" => diag.runs_paused += 1,
                    "blocked" => {
                        diag.runs_blocked += 1;
                        add_reason(
                            &mut reason_map,
                            "rule_run",
                            &error,
                            &rule_name,
                            &folder,
                            &updated_at,
                        );
                    }
                    _ => {}
                }
                if !rid.is_empty() {
                    let entry = per_rule_map
                        .entry(rid.clone())
                        .or_insert_with(|| RuleRunPerRuleCount {
                            rule_id: rid,
                            rule_name: rule_name.clone(),
                            queued: 0,
                            blocked: 0,
                        });
                    if entry.rule_name.is_empty() && !rule_name.is_empty() {
                        entry.rule_name = rule_name;
                    }
                    if status == "blocked" {
                        entry.blocked += 1;
                    } else {
                        entry.queued += 1;
                    }
                }
            }
        }
        if diag.active_run_step.is_empty() {
            if let Some((_, _, step, folder)) = top_queued {
                diag.active_run_step = step;
                diag.active_run_folder = folder;
            }
        }

        // 2. rule_runs completed in the last 24h (indexed via rule_runs_pending).
        diag.runs_completed_24h = db
            .query_row(
                "SELECT COUNT(*) FROM rule_runs WHERE status='completed' AND updated_at>=?1",
                [&cutoff_24h_rfc3339],
                |r| r.get::<_, u64>(0),
            )
            .unwrap_or(0);

        // 3. directory_operations counts & grouped reasons.
        {
            let mut st = db
                .prepare(
                    "SELECT d.status,
                            d.error,
                            d.updated_at,
                            d.folder,
                            COALESCE((SELECT json_extract(e.data,'$.ruleName') FROM rule_executions e WHERE e.operation_id=d.id LIMIT 1),'')
                     FROM directory_operations d",
                )
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (status, error, ts, raw_folder, rule_name) = row.map_err(err)?;
                match status.as_str() {
                    "completed" => {
                        if ts >= cutoff_24h_ts {
                            diag.dir_ops_completed_24h += 1;
                        }
                    }
                    "cancelled" => {}
                    "blocked" | "uncertain" | "cleanup_uncertain" | "cleanup_blocked" => {
                        diag.dir_ops_blocked += 1;
                        let updated_at = chrono::DateTime::from_timestamp(ts, 0)
                            .map(|dt| dt.to_rfc3339())
                            .unwrap_or_default();
                        let folder = crate::remote::display_name(&raw_folder);
                        add_reason(
                            &mut reason_map,
                            "directory_operation",
                            &error,
                            &rule_name,
                            &folder,
                            &updated_at,
                        );
                    }
                    _ => diag.dir_ops_queued += 1,
                }
            }
        }

        // 4. Unqueued blocked rule_executions.
        {
            let mut st = db
                .prepare(
                    "SELECT error,
                            updated_at,
                            COALESCE(json_extract(data,'$.ruleName'),''),
                            COALESCE(json_extract(data,'$.source'),'')
                     FROM rule_executions
                     WHERE operation_id IS NULL AND status='blocked'",
                )
                .map_err(err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (error, updated_at, rule_name, raw_folder) = row.map_err(err)?;
                diag.exec_blocked += 1;
                let folder = crate::remote::display_name(&raw_folder);
                add_reason(
                    &mut reason_map,
                    "rule_execution",
                    &error,
                    &rule_name,
                    &folder,
                    &updated_at,
                );
            }
        }

        let mut reasons: Vec<RuleBlockReason> = reason_map.into_values().collect();
        reasons.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.latest_at.cmp(&a.latest_at))
        });
        diag.blocked_reasons = reasons;
        diag.per_rule_runs = per_rule_map.into_values().collect();
        Ok(diag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn remote_rule(account: &Account, kind: &str) -> Rule {
        Rule {
            id: "remote-rule".into(),
            name: "复制发票".into(),
            account_id: account.id.clone(),
            enabled: true,
            mode: "all".into(),
            conditions: vec![Condition {
                field: "subject".into(),
                operator: "contains".into(),
                value: "invoice".into(),
            }],
            actions: Vec::new(),
            action: kind.into(),
            destination: "Archive".into(),
            source_folder: "INBOX".into(),
            stop: true,
        }
    }
    #[test]
    fn new_mail_and_repeated_scans_schedule_only_one_task_and_preserve_mime() {
        let (temp, store, a, id) = crate::directory_operations::tests::fixture();
        let r = remote_rule(&a, "serverCopy");
        store.save_rules(&[r]).unwrap();
        let before = store.mail(&id).unwrap();
        store
            .ingest(&a, "INBOX", "7:12", &crate::tests::raw(), false)
            .unwrap();
        store.run_rules().unwrap();
        store.run_rules().unwrap();
        assert_eq!(store.directory_operations().unwrap().len(), 1);
        assert_eq!(store.directory_operations().unwrap()[0].kind, "copy");
        let hit = store.rule_executions().unwrap().remove(0);
        assert_eq!(hit.status, "queued");
        assert!(hit.operation_id.is_some());
        assert_eq!(store.mail(&id).unwrap().local_folder, before.local_folder);
        assert_eq!(
            store.message_raw(&store.mail(&id).unwrap()).unwrap(),
            crate::tests::raw()
        );
        drop(store);
        let store = Store::new(temp.path().into()).unwrap();
        store.run_rules().unwrap();
        assert_eq!(store.rule_executions().unwrap().len(), 1);
        assert_eq!(store.directory_operations().unwrap().len(), 1);
    }
    #[test]
    fn journal_and_task_are_atomic_even_if_record_write_fails() {
        let (_temp, store, a, _id) = crate::directory_operations::tests::fixture();
        store.save_rules(&[remote_rule(&a, "serverMove")]).unwrap();
        store.db().unwrap().execute_batch("CREATE TRIGGER reject_rule BEFORE INSERT ON rule_executions BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store.run_rules().is_err());
        assert!(store.directory_operations().unwrap().is_empty());
        store
            .db()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_rule")
            .unwrap();
        store.run_rules().unwrap();
        assert_eq!(store.directory_operations().unwrap().len(), 1);
    }
    #[test]
    fn isolated_source_reports_blocked_hit_stops_later_rules_and_requires_explicit_retry() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let r = remote_rule(&a, "serverCopy");
        let mut later = r.clone();
        later.id = "later".into();
        later.action = "trash".into();
        store.save_rules(&[r, later]).unwrap();
        store
            .isolate_folder(&a, "INBOX", "bad", &Default::default())
            .unwrap();
        store.run_rules().unwrap();
        let hit = store.rule_executions().unwrap().remove(0);
        assert_eq!(hit.status, "blocked");
        assert!(hit.error.contains("来源"));
        assert!(hit.operation_id.is_none());
        assert!(!store.mail(&id).unwrap().trashed);
        store.restore_folder_trust(&a, "INBOX").unwrap();
        store.run_rules().unwrap();
        assert!(store.directory_operations().unwrap().is_empty());
        store.retry_rule_execution(&hit.id).unwrap();
        assert_eq!(store.rule_executions().unwrap()[0].status, "queued");
    }
    #[test]
    fn submitted_move_never_replays_and_feedback_follows_the_directory_task() {
        let (_temp, store, a, _id) = crate::directory_operations::tests::fixture();
        store.save_rules(&[remote_rule(&a, "serverMove")]).unwrap();
        store.run_rules().unwrap();
        let hit = store.rule_executions().unwrap().remove(0);
        let op = store
            .directory_operation(hit.operation_id.as_ref().unwrap())
            .unwrap();
        assert_eq!(op.kind, "move");
        store.claim_copy(&op).unwrap();
        store.submit_copy(&op, "hash").unwrap();
        store.fail_copy(&op.id, "Disconnected", false).unwrap();
        store.run_rules().unwrap();
        assert_eq!(store.rule_executions().unwrap()[0].status, "uncertain");
        assert_eq!(store.rule_executions().unwrap()[0].error, "Disconnected");
        assert!(store.retry_rule_execution(&hit.id).is_err());
        assert!(store.due_copies(&a.id).unwrap().is_empty());
        assert_eq!(store.directory_operations().unwrap().len(), 1);
    }
    #[test]
    fn later_discovered_source_triggers_remote_rules_but_respects_local_stop_rules() {
        let (_temp, store, a, _id) = crate::directory_operations::tests::fixture();
        let mut r = remote_rule(&a, "serverCopy");
        r.source_folder = "Later".into();
        store.save_rules(&[r.clone()]).unwrap();
        store.run_rules().unwrap();
        assert!(store.rule_executions().unwrap().is_empty());
        assert_eq!(store.preview_rule(&r).unwrap().len(), 0);
        store
            .ingest(&a, "Later", "8:2", &crate::tests::raw(), false)
            .unwrap();
        assert_eq!(store.directory_operations().unwrap().len(), 1);
        assert_eq!(store.preview_rule(&r).unwrap().len(), 1);
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let before = store.mail(&id).unwrap().local_folder;
        let mut first = r.clone();
        first.id = "first".into();
        first.action = "folder".into();
        first.destination = "local".into();
        store.save_rules(&[first, r]).unwrap();
        store
            .ingest(&a, "Later", "8:2", &crate::tests::raw(), false)
            .unwrap();
        assert!(store.rule_executions().unwrap().is_empty());
        // Deduplicated scans don't reapply local actions.
        assert_eq!(store.mail(&id).unwrap().local_folder, before);
    }
    #[test]
    fn changed_or_disabled_rules_cannot_retry_old_failures() {
        let (_temp, store, a, _) = crate::directory_operations::tests::fixture();
        let mut r = remote_rule(&a, "serverCopy");
        r.destination = "Missing".into();
        store.save_rules(&[r.clone()]).unwrap();
        store.run_rules().unwrap();
        let hit = store.rule_executions().unwrap().remove(0);
        r.destination = "Archive".into();
        store.save_rules(&[r.clone()]).unwrap();
        assert!(store
            .retry_rule_execution(&hit.id)
            .unwrap_err()
            .contains("配置已变化"));
        r.enabled = false;
        store.save_rules(&[r]).unwrap();
        assert!(store
            .retry_rule_execution(&hit.id)
            .unwrap_err()
            .contains("停用"));
    }
    #[test]
    fn ambiguous_sources_and_gmail_labels_never_enqueue() {
        let (_temp, store, mut a, id) = crate::directory_operations::tests::fixture();
        let r = remote_rule(&a, "serverCopy");
        store.save_rules(&[r]).unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources VALUES(?1,'INBOX','7:99',?2,1)",
                params![a.id, id],
            )
            .unwrap();
        store.run_rules().unwrap();
        assert!(store.rule_executions().unwrap()[0].error.contains("多个"));
        assert!(store.directory_operations().unwrap().is_empty());
        store
            .db()
            .unwrap()
            .execute("DELETE FROM sources WHERE remote_id='7:99'", [])
            .unwrap();
        a.provider = "gmail".into();
        store.save_account(&a).unwrap();
        store
            .retry_rule_execution(&store.rule_executions().unwrap()[0].id)
            .unwrap();
        assert!(store.rule_executions().unwrap()[0].error.contains("Gmail"));
        assert!(store.directory_operations().unwrap().is_empty());
    }
    #[test]
    fn remote_rule_validation_requires_scoped_source_and_different_target() {
        let a = crate::tests::account();
        let mut r = remote_rule(&a, "serverCopy");
        r.account_id.clear();
        assert!(rules::validate(&r).is_err());
        r.account_id = a.id;
        r.source_folder.clear();
        assert!(rules::validate(&r).is_err());
        r.source_folder = "Archive".into();
        assert!(rules::validate(&r).is_err());
        r.source_folder = "INBOX".into();
        r.destination = "Archive\r\nCOPY".into();
        assert!(rules::validate(&r).is_err());
    }
    #[test]
    fn concurrent_matches_share_one_task_and_rule_record() {
        let (_temp, store, a, _) = crate::directory_operations::tests::fixture();
        store.save_rules(&[remote_rule(&a, "serverCopy")]).unwrap();
        std::thread::scope(|scope| {
            let one = scope.spawn(|| store.run_rules().unwrap());
            let two = scope.spawn(|| store.run_rules().unwrap());
            one.join().unwrap();
            two.join().unwrap();
        });
        assert_eq!(store.rule_executions().unwrap().len(), 1);
        assert_eq!(store.directory_operations().unwrap().len(), 1);
    }
    #[test]
    fn first_ingest_can_schedule_and_backup_does_not_restore_pending_rule_tasks() {
        let (_temp, store, a, _) = crate::directory_operations::tests::fixture();
        store.save_rules(&[remote_rule(&a, "serverCopy")]).unwrap();
        let raw = crate::tests::raw();
        let mut unique = b"X-Rule-Fixture: new-mail\r\n".to_vec();
        unique.extend(raw);
        assert!(store.ingest(&a, "INBOX", "7:15", &unique, false).unwrap());
        assert_eq!(store.rule_executions().unwrap().len(), 1);
        let dest = tempfile::tempdir().unwrap();
        let path = store.backup(dest.path()).unwrap();
        let snap = rusqlite::Connection::open(std::path::Path::new(&path).join("snapshot.sqlite3"))
            .unwrap();
        assert_eq!(
            snap.query_row("SELECT COUNT(*) FROM rule_executions", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
        assert_eq!(store.rule_executions().unwrap().len(), 1);
    }

    #[test]
    fn rule_history_and_summary_bind_server_and_local_actions_and_support_single_rule_run() {
        let (_temp, store, a, _id) = crate::directory_operations::tests::fixture();
        let local_rule = Rule {
            id: "local-rule".into(),
            name: "本地标星".into(),
            account_id: a.id.clone(),
            enabled: true,
            mode: "all".into(),
            conditions: vec![Condition {
                field: "subject".into(),
                operator: "contains".into(),
                value: "invoice".into(),
            }],
            actions: Vec::new(),
            action: "star".into(),
            destination: String::new(),
            source_folder: String::new(),
            stop: false,
        };
        let remote = remote_rule(&a, "serverCopy");
        store.save_rules(&[local_rule.clone(), remote.clone()]).unwrap();

        let applied = store.run_single_rule(&local_rule.id).unwrap();
        assert_eq!(applied, 1);
        // Server rule was not triggered by run_single_rule on local rule
        assert!(store.rule_executions().unwrap().is_empty());

        let local_hist = store.rule_history(Some(&local_rule.id), Some(20)).unwrap();
        assert_eq!(local_hist.len(), 1);
        assert_eq!(local_hist[0].rule_id, "local-rule");
        assert_eq!(local_hist[0].status, "completed");
        assert_eq!(local_hist[0].action, "star");
        assert!(!local_hist[0].mail_id.is_empty());

        store.run_single_rule(&remote.id).unwrap();
        let server_hist = store.rule_history(Some(&remote.id), Some(20)).unwrap();
        assert_eq!(server_hist.len(), 1);
        assert_eq!(server_hist[0].rule_id, "remote-rule");
        assert_eq!(server_hist[0].status, "queued");
        assert!(!server_hist[0].mail_id.is_empty());

        let summaries = store.rule_history_summary().unwrap();
        let local_sum = summaries.iter().find(|s| s.rule_id == "local-rule").unwrap();
        assert_eq!(local_sum.total, 1);
        assert_eq!(local_sum.completed, 1);
        let remote_sum = summaries.iter().find(|s| s.rule_id == "remote-rule").unwrap();
        assert_eq!(remote_sum.total, 1);
        assert_eq!(remote_sum.pending, 1);

        let all_hist = store.rule_history(None, Some(20)).unwrap();
        assert_eq!(all_hist.len(), 2);
    }

    #[test]
    fn dismiss_blocked_rule_executions_clears_attention_without_replaying() {
        let (_temp, store, a, _id) = crate::directory_operations::tests::fixture();
        let r = remote_rule(&a, "serverMove");
        store.save_rules(&[r.clone()]).unwrap();
        store
            .isolate_folder(&a, "INBOX", "bad", &Default::default())
            .unwrap();
        store.run_rules().unwrap();

        let hit = store.rule_executions().unwrap().remove(0);
        assert_eq!(hit.status, "blocked");
        assert!(hit.operation_id.is_none());

        store.dismiss_rule_execution(&hit.id).unwrap();
        let after = store.rule_executions().unwrap().remove(0);
        assert_eq!(after.status, "cancelled");
        assert_eq!(after.error, "已手动忽略");

        // Dismissed entry must drop attention to 0 and not re-queue on next scan
        let sum = store.rule_history_summary().unwrap();
        assert_eq!(sum[0].attention, 0);
        store.run_rules().unwrap();
        assert_eq!(store.rule_executions().unwrap()[0].status, "cancelled");
        assert!(store.directory_operations().unwrap().is_empty());

        // Attempting to dismiss again errors cleanly
        assert!(store.dismiss_rule_execution(&hit.id).is_err());

        // Bulk dismiss by rule_id
        store
            .db()
            .unwrap()
            .execute(
                "UPDATE rule_executions SET status='blocked', error='blocked again' WHERE id=?1",
                [&hit.id],
            )
            .unwrap();
        assert_eq!(
            store.dismiss_blocked_rule_executions(Some(&r.id)).unwrap(),
            1
        );
        assert_eq!(store.rule_executions().unwrap()[0].status, "cancelled");
        assert_eq!(store.dismiss_blocked_rule_executions(None).unwrap(), 0);
    }

    #[test]
    fn wildcard_source_folder_moves_non_system_sources_skips_target_and_blocks_ambiguous() {
        let (_temp, store, a, inbox_id) = crate::directory_operations::tests::fixture();
        let base_raw = String::from_utf8(crate::tests::raw()).unwrap();
        let make_raw = |msg_id: &str| format!("Message-ID: {msg_id}\r\n{base_raw}");

        // Mail in a custom folder Direct should also match
        let raw_direct = make_raw("<direct@example.com>");
        store
            .ingest(&a, "Direct", "2:1", raw_direct.as_bytes(), false)
            .unwrap();

        // Mail already in Archive, Sent, Drafts, Trash must be skipped
        for (folder, msg_id) in [
            ("Archive", "<archive@example.com>"),
            ("Sent", "<sent@example.com>"),
            ("Drafts", "<draft@example.com>"),
            ("Trash", "<trash@example.com>"),
        ] {
            let body = make_raw(msg_id);
            store
                .ingest(&a, folder, "9:1", body.as_bytes(), false)
                .unwrap();
        }

        // Mail in two active non-target folders should block safely instead of guessing
        let ambig_raw = make_raw("<ambig@example.com>");
        store
            .ingest(&a, "FolderA", "3:1", ambig_raw.as_bytes(), false)
            .unwrap();
        store
            .ingest(&a, "FolderB", "3:2", ambig_raw.as_bytes(), false)
            .unwrap();
        let ambig_id: String = store
            .db()
            .unwrap()
            .query_row(
                "SELECT mail_id FROM sources WHERE account_id=?1 AND folder='FolderA' AND remote_id='3:1'",
                [&a.id],
                |row| row.get(0),
            )
            .unwrap();

        let mut r = remote_rule(&a, "serverMove");
        r.source_folder = rules::ALL_SOURCE_FOLDERS.into();
        r.destination = "Archive".into();
        store.save_rules(&[r]).unwrap();

        store.run_rules().unwrap();
        let execs = store.rule_executions().unwrap();
        let inbox_exec = execs
            .iter()
            .find(|e| e.mail_id == inbox_id)
            .expect("INBOX mail should be queued");
        assert_eq!(inbox_exec.source, "收件箱");
        assert_eq!(inbox_exec.target, "Archive");
        assert_eq!(inbox_exec.status, "queued");

        let direct_exec = execs
            .iter()
            .find(|e| e.source == "Direct")
            .expect("Direct mail should be queued");
        assert_eq!(direct_exec.status, "queued");
        assert_eq!(direct_exec.target, "Archive");

        let ambig_exec = execs
            .iter()
            .find(|e| e.mail_id == ambig_id)
            .expect("Ambiguous mail should record blocked");
        assert_eq!(ambig_exec.status, "blocked");
        assert!(ambig_exec.operation_id.is_none());

        assert!(
            !execs
                .iter()
                .any(|e| matches!(e.source.as_str(), "Archive" | "Sent" | "Drafts" | "Trash")),
            "target and system folders must be excluded"
        );
    }

    #[test]
    fn store_reopen_recreates_missing_rule_local_history_without_schema_bump() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        store
            .ingest(&a, "INBOX", "1:1", &crate::tests::raw(), false)
            .unwrap();
        // Simulate an existing DB already at SCHEMA_VERSION before rule_local_history existed.
        store
            .db()
            .unwrap()
            .execute_batch("DROP TABLE rule_local_history;")
            .unwrap();
        drop(store);

        let reopened = Store::new(dir.path().into()).unwrap();
        assert!(reopened.rule_history(None, Some(20)).unwrap().is_empty());
        assert!(reopened.rule_history_summary().unwrap().is_empty());

        let local_rule = Rule {
            id: "reopen-local".into(),
            name: "Reopen Local".into(),
            account_id: a.id.clone(),
            enabled: true,
            mode: "all".into(),
            conditions: vec![Condition {
                field: "subject".into(),
                operator: "contains".into(),
                value: "invoice".into(),
            }],
            actions: Vec::new(),
            action: "read".into(),
            destination: String::new(),
            source_folder: String::new(),
            stop: false,
        };
        reopened.save_rules(&[local_rule]).unwrap();
        reopened.run_rules().unwrap();
        let history = reopened.rule_history(Some("reopen-local"), Some(20)).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].status, "completed");
    }

    #[test]
    fn rule_diagnostics_groups_reasons_reports_true_totals_and_summary_metrics() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let r = remote_rule(&a, "serverMove");
        store.save_rules(&[r.clone()]).unwrap();
        let db = store.db().unwrap();
        let now_rfc = chrono::Utc::now().to_rfc3339();
        let old_rfc = (chrono::Utc::now() - chrono::Duration::days(3)).to_rfc3339();
        let now_ts = chrono::Utc::now().timestamp();

        // Insert 120 queued rule_runs (> LIMIT 100) and 2 blocked rule_runs with same error
        for i in 0..120 {
            let data = serde_json::json!({
                "source": {"folder": "INBOX"},
                "rules": [{"id": r.id, "name": r.name}]
            })
            .to_string();
            db.execute(
                "INSERT INTO rule_runs(id,mail_id,data,status,cursor,revision,error,updated_at) VALUES(?1,?2,?3,'queued',0,1,'',?4)",
                params![format!("q-{i}"), format!("m-{i}"), data, now_rfc],
            )
            .unwrap();
        }
        for i in 0..2 {
            let data = serde_json::json!({
                "source": {"folder": "Jevon &fsQ-"},
                "rules": [{"id": r.id, "name": r.name}]
            })
            .to_string();
            db.execute(
                "INSERT INTO rule_runs(id,mail_id,data,status,cursor,revision,error,updated_at) VALUES(?1,?2,?3,'blocked',0,1,'规则原件内容已变化，未执行后续动作',?4)",
                params![format!("b-{i}"), format!("mb-{i}"), data, now_rfc],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO rule_runs(id,mail_id,data,status,cursor,revision,error,updated_at) VALUES('c-1','mc-1','{}','completed',1,1,'',?1)",
            [&now_rfc],
        )
        .unwrap();
        // Local history: 1 recent, 1 old
        db.execute(
            "INSERT INTO rule_local_history(id,rule_id,rule_name,mail_id,account_email,sender,subject,action,source,target,status,error,updated_at) VALUES('lh-1',?1,?2,?3,'a@b','','','read','','','completed','',?4)",
            params![r.id, r.name, id, now_rfc],
        )
        .unwrap();
        db.execute(
            "INSERT INTO rule_local_history(id,rule_id,rule_name,mail_id,account_email,sender,subject,action,source,target,status,error,updated_at) VALUES('lh-2',?1,?2,?3,'a@b','','','read','','','completed','',?4)",
            params![r.id, r.name, id, old_rfc],
        )
        .unwrap();
        // One unqueued blocked execution
        let exec_data = serde_json::json!({
            "id": "ex-1",
            "ruleId": r.id,
            "ruleName": r.name,
            "mailId": id,
            "accountEmail": a.email,
            "sender": "",
            "subject": "Test",
            "action": "serverMove",
            "source": "INBOX",
            "target": "Archive",
            "status": "blocked",
            "error": "来源目录包含多个邮件来源，无法确定规则操作对象，请先核对",
            "operationId": serde_json::Value::Null,
            "updatedAt": now_rfc
        })
        .to_string();
        db.execute(
            "INSERT INTO rule_executions(id,rule_id,mail_id,fingerprint,rule_data,data,operation_id,status,error,updated_at) VALUES('ex-1',?1,?2,'fp','{}',?3,NULL,'blocked','来源目录包含多个邮件来源，无法确定规则操作对象，请先核对',?4)",
            params![r.id, id, exec_data, now_rfc],
        )
        .unwrap();
        // One cleanup_blocked directory operation
        let op_data = serde_json::json!({
            "kind": "move",
            "id": "op-1",
            "accountId": a.id,
            "accountEmail": a.email,
            "mailId": id,
            "subject": "Move",
            "folder": "INBOX",
            "remoteId": "1:1",
            "target": "Archive",
            "identity": "id",
            "status": "cleanup_blocked",
            "error": "目标邮件编号已指向其他本地记录，请重新收取核对",
            "contentHash": "h",
            "receipt": serde_json::Value::Null
        })
        .to_string();
        db.execute(
            "INSERT INTO directory_operations(id,account_id,folder,remote_id,target,kind,data,status,error,content_hash,receipt,next_attempt,updated_at) VALUES('op-1',?1,'INBOX','1:1','Archive','move',?2,'cleanup_blocked','目标邮件编号已指向其他本地记录，请重新收取核对','h',NULL,0,?3)",
            params![a.id, op_data, now_ts],
        )
        .unwrap();
        drop(db);

        let diag = store.rule_diagnostics().unwrap();
        assert_eq!(diag.runs_queued, 120);
        assert_eq!(diag.runs_blocked, 2);
        assert_eq!(diag.runs_completed_24h, 1);
        assert_eq!(diag.exec_blocked, 1);
        assert_eq!(diag.dir_ops_blocked, 1);
        assert_eq!(diag.active_run_step, r.name);
        assert_eq!(diag.active_run_folder, "收件箱");
        assert_eq!(diag.blocked_reasons.len(), 3);
        assert_eq!(diag.blocked_reasons[0].code, "content_changed");
        assert_eq!(diag.blocked_reasons[0].count, 2);
        assert!(diag
            .blocked_reasons
            .iter()
            .any(|b| b.code == "duplicate_source" && b.source == "rule_execution"));
        assert!(diag
            .blocked_reasons
            .iter()
            .any(|b| b.code == "target_conflict" && b.source == "directory_operation"));

        let pr = diag
            .per_rule_runs
            .iter()
            .find(|p| p.rule_id == r.id)
            .unwrap();
        assert_eq!(pr.queued, 120);
        assert_eq!(pr.blocked, 2);

        let summaries = store.rule_history_summary().unwrap();
        let sum = summaries.iter().find(|s| s.rule_id == r.id).unwrap();
        assert_eq!(sum.completed, 2);
        assert_eq!(sum.completed_24h, 1);
        assert_eq!(sum.attention, 1);
        assert_eq!(
            sum.top_error,
            "来源目录包含多个邮件来源，无法确定规则操作对象，请先核对"
        );
    }
}
