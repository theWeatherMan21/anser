use crate::{archive, models::*, network, store::Store};
use rusqlite::{params, OptionalExtension};
/// Reuse prepared reads while receiving, without keeping a read transaction or
/// a snapshot across network requests. Account/retention/source edits remain
/// visible on the next check; writers never wait for this connection.
pub(crate) struct ReceiveLookup {
    db: crate::store::PooledConnection,
}
impl ReceiveLookup {
    pub fn new(store: &Store) -> Result<Self> {
        Ok(Self { db: store.db()? })
    }
    pub fn account(&self, id: &str) -> Result<Account> {
        account_in(&self.db, id)
    }
    /// True when the local record exists but still has no preview snippet, so a
    /// header-only sweep can fill it without re-downloading the message.
    pub fn preview_missing(&self, account: &Account, folder: &str, remote: &str) -> Result<bool> {
        // 上一轮已经确认取不到正文的邮件按退避时间跳过，别让 sweep 每轮重取。
        if !crate::preview_backoff::retry_due_in(
            &self.db,
            &account.id,
            folder,
            remote,
            chrono::Utc::now(),
        )? {
            return Ok(false);
        }
        let data: Option<String> = self
            .db
            .prepare_cached("SELECT m.data FROM sources s JOIN messages m ON m.id=s.mail_id AND m.account_id=s.account_id WHERE s.account_id=?1 AND s.folder=?2 AND s.remote_id=?3")
            .map_err(err)?
            .query_row(params![account.id, folder, remote], |r| r.get(0))
            .optional()
            .map_err(err)?;
        Ok(data
            .and_then(|s| serde_json::from_str::<Mail>(&s).ok())
            .is_some_and(|m| {
                crate::store::Store::preview_is_dirty(&m.preview) || m.preview.trim().is_empty()
            }))
    }
    pub fn source_available(&self, account: &Account, folder: &str, remote: &str) -> Result<bool> {
        let save = crate::retention::effective_save(&self.db, account, folder)?;
        let data: Option<String> = self.db.prepare_cached("SELECT m.data FROM sources s JOIN message_listing m ON m.id=s.mail_id AND m.account_id=s.account_id WHERE s.account_id=?1 AND s.folder=?2 AND s.remote_id=?3 AND NOT EXISTS(SELECT 1 FROM folder_health h WHERE h.account_id=s.account_id AND h.folder=s.folder)").map_err(err)?
            .query_row(params![account.id, folder, remote], |r| r.get(0)).optional().map_err(err)?;
        Ok(data
            .and_then(|s| serde_json::from_str::<Mail>(&s).ok())
            .is_some_and(|m| m.saved_locally || (!save && m.header_metadata_known)))
    }
}
pub(crate) fn account_in(db: &rusqlite::Connection, id: &str) -> Result<Account> {
    let data: Option<String> = db
        .prepare_cached("SELECT data FROM accounts WHERE id=?1")
        .map_err(err)?
        .query_row([id], |r| r.get(0))
        .optional()
        .map_err(err)?;
    serde_json::from_str(&data.ok_or_else(|| "账号不存在".to_string())?).map_err(err)
}
impl Store {
    pub fn save_remote_folders(&self, account: &str, folders: &[RemoteFolder]) -> Result<()> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let owner = account_in(&tx, account)?;
        let mappings = read_mappings(&tx, account)?;
        let mut normalized = std::collections::BTreeMap::new();
        let mut selectable_names = std::collections::HashSet::new();
        for folder in folders {
            let mut folder = folder.clone();
            normalize_folder(&mut folder);
            normalize_provider_container(&owner, &mut folder);
            folder.detected_roles = Some(
                folder
                    .detected_roles
                    .clone()
                    .unwrap_or_else(|| folder.roles.clone()),
            );
            apply_mappings(&mut folder, &mappings);
            let is_selectable = folder.selectable;
            let data = serde_json::to_string(&folder).map_err(err)?;
            if is_selectable {
                selectable_names.insert(folder.name.clone());
            }
            if normalized.insert(folder.name, data).is_some() {
                return Err("服务器返回了同名文件夹".into());
            }
        }
        let existing = {
            let mut query = tx
                .prepare("SELECT name,data FROM remote_folders WHERE account_id=?1")
                .map_err(err)?;
            let rows = query
                .query_map([account], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(err)?;
            rows.collect::<rusqlite::Result<std::collections::BTreeMap<_, _>>>()
                .map_err(err)?
        };
        let mut removed_folders: Vec<String> = Vec::new();
        for name in existing
            .keys()
            .filter(|name| !normalized.contains_key(*name))
        {
            if name != "Sent" && name != "Drafts" {
                removed_folders.push(name.clone());
            }
            tx.execute(
                "DELETE FROM remote_folders WHERE account_id=?1 AND name=?2",
                params![account, name],
            )
            .map_err(err)?;
        }
        let has_listed_folders = !normalized.is_empty();
        for (name, data) in normalized {
            if existing.get(&name) != Some(&data) {
                tx.execute(
                    "INSERT INTO remote_folders VALUES(?1,?2,?3)
                     ON CONFLICT(account_id,name) DO UPDATE SET data=excluded.data",
                    params![account, name, data],
                )
                .map_err(err)?;
            }
        }
        // 记录该账号已完成一次完整 LIST：区分「从未列出（尚未知）」与「成功列出但无可选目录」。
        tx.execute(
            "INSERT INTO preferences(key,data) VALUES(?1,'1')
             ON CONFLICT(key) DO UPDATE SET data='1'",
            params![format!("remote-folders-listed:{account}")],
        )
        .map_err(err)?;
        // 清理已移出可选范围（已删除或变不可选）的文件夹旧 server-total 键，避免污染统计。
        let total_prefix = format!("server-total:{account}:");
        let stale_keys = {
            let mut q = tx
                .prepare("SELECT key FROM preferences WHERE key LIKE ?1")
                .map_err(err)?;
            let rows = q
                .query_map([format!("{total_prefix}%")], |row| row.get::<_, String>(0))
                .map_err(err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
        };
        for key in stale_keys {
            if let Some(folder) = key.strip_prefix(&total_prefix) {
                if !selectable_names.contains(folder) {
                    tx.execute("DELETE FROM preferences WHERE key=?1", [&key])
                        .map_err(err)?;
                }
            }
        }
        tx.commit().map_err(err)?;
        if has_listed_folders && !removed_folders.is_empty() {
            if let Err(error) = self.cleanup_removed_folder_sources(account, &removed_folders) {
                let _ = self.log(&format!("清理已移除远端文件夹旧来源失败：{error}"));
            }
        }
        Ok(())
    }
    pub(crate) fn cleanup_removed_folder_sources(
        &self,
        account: &str,
        removed_folders: &[String],
    ) -> Result<usize> {
        let mut cleaned = 0usize;
        for folder in removed_folders {
            if folder == "Sent" || folder == "Drafts" {
                continue;
            }
            let skip: bool = {
                let db = self.db()?;
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM remote_folders WHERE account_id=?1 AND name=?2)
                         OR EXISTS(SELECT 1 FROM folder_health WHERE account_id=?1 AND folder=?2)",
                    params![account, folder],
                    |r| r.get(0),
                )
                .map_err(err)?
            };
            if skip {
                continue;
            }
            let active_count: i64 = self
                .db()?
                .query_row(
                    "SELECT COUNT(*) FROM sources WHERE account_id=?1 AND folder=?2 AND active=1",
                    params![account, folder],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if active_count == 0 {
                continue;
            }
            self.reconcile_folder(account, folder, &[])?;
            cleaned += active_count.max(0) as usize;
            let _ = self.log(&format!(
                "已停用已移除远端文件夹「{folder}」的 {active_count} 条旧来源（保留全部本地存档）"
            ));
        }
        Ok(cleaned)
    }
    pub(crate) fn cleanup_stale_unlisted_sources_once(&self) -> Result<usize> {
        const MARKER: &str = "stale-folder-sources-cleaned-v1";
        if self.setting(MARKER)?.as_deref() == Some("1") {
            return Ok(0);
        }
        let targets: Vec<(String, Vec<String>)> = {
            let db = self.db()?;
            let accounts: Vec<String> = db
                .prepare("SELECT id FROM accounts")
                .map_err(err)?
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(err)?;
            let mut out = Vec::new();
            for acc in accounts {
                let listed: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM preferences WHERE key=?1 AND data='1')
                             AND EXISTS(SELECT 1 FROM remote_folders WHERE account_id=?2)",
                        params![format!("remote-folders-listed:{acc}"), &acc],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                if !listed {
                    continue;
                }
                let folders: Vec<String> = db
                    .prepare(
                        "SELECT DISTINCT s.folder FROM sources s
                         WHERE s.account_id=?1 AND s.active=1
                           AND s.folder NOT IN ('Sent','Drafts')
                           AND s.remote_id LIKE '%:%'
                           AND NOT EXISTS(SELECT 1 FROM remote_folders rf WHERE rf.account_id=s.account_id AND rf.name=s.folder)
                           AND NOT EXISTS(SELECT 1 FROM folder_health fh WHERE fh.account_id=s.account_id AND fh.folder=s.folder)",
                    )
                    .map_err(err)?
                    .query_map([&acc], |r| r.get::<_, String>(0))
                    .map_err(err)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(err)?;
                if !folders.is_empty() {
                    out.push((acc, folders));
                }
            }
            out
        };
        let mut total = 0usize;
        for (acc, folders) in &targets {
            total += self.cleanup_removed_folder_sources(acc, folders)?;
        }
        self.set_setting(MARKER, "1")?;
        if total > 0 {
            let _ = self.log(&format!(
                "启动清理完成：已停用已删除/重命名远端文件夹的 {total} 条过期来源"
            ));
        }
        Ok(total)
    }
    // Cached pre-role LIST results remain usable before a network connection.
    // Only write rows whose normalized JSON actually differs so normal restarts
    // perform zero writes and do not bump query_revision.
    pub(crate) fn migrate_folder_roles(&self) -> Result<()> {
        let mut raw_by_key: std::collections::HashMap<(String, String), String> =
            std::collections::HashMap::new();
        {
            let db = self.db()?;
            let mut stmt = db
                .prepare("SELECT account_id,name,data FROM remote_folders")
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (acc, name, data) = row.map_err(err)?;
                raw_by_key.insert((acc, name), data);
            }
        }
        if raw_by_key.is_empty() {
            return Ok(());
        }
        let folders = self.remote_folders(None)?;
        let mut updates: Vec<(String, String, String)> = Vec::new();
        for folder in folders {
            let encoded = serde_json::to_string(&folder).map_err(err)?;
            let unchanged = raw_by_key
                .get(&(folder.account_id.clone(), folder.name.clone()))
                .is_some_and(|existing| existing == &encoded);
            if !unchanged {
                updates.push((folder.account_id, folder.name, encoded));
            }
        }
        if updates.is_empty() {
            return Ok(());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        for (account_id, name, encoded) in updates {
            tx.execute(
                "UPDATE remote_folders SET data=?3 WHERE account_id=?1 AND name=?2",
                params![account_id, name, encoded],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
    pub fn remote_folders(&self, account: Option<&str>) -> Result<Vec<RemoteFolder>> {
        let db = self.db()?;
        self.remote_folders_in(&db, account)
    }
    pub(crate) fn remote_folders_in(
        &self,
        db: &rusqlite::Connection,
        account: Option<&str>,
    ) -> Result<Vec<RemoteFolder>> {
        let mut q = db.prepare("SELECT f.data,a.data FROM remote_folders f LEFT JOIN accounts a ON a.id=f.account_id WHERE ?1='' OR f.account_id=?1 ORDER BY f.name COLLATE NOCASE").map_err(err)?;
        let rows = q
            .query_map([account.unwrap_or("")], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(err)?
            .map(|r| {
                let (data, owner) = r.map_err(err)?;
                let mut folder: RemoteFolder = serde_json::from_str(&data).map_err(err)?;
                folder.sync_error = db
                    .query_row(
                        "SELECT reason FROM folder_health WHERE account_id=?1 AND folder=?2",
                        rusqlite::params![folder.account_id, folder.name],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(err)?;
                if folder.detected_roles.is_none() {
                    normalize_folder(&mut folder);
                    folder.detected_roles = Some(folder.roles.clone());
                }
                if let Some(owner) = owner {
                    let owner: Account = serde_json::from_str(&owner).map_err(err)?;
                    normalize_provider_container(&owner, &mut folder);
                }
                Ok(folder)
            })
            .collect();
        rows
    }
    pub fn folder_settings(&self, account: &str) -> Result<FolderSettings> {
        self.account(account)?;
        Ok(FolderSettings {
            folders: self.remote_folders(Some(account))?,
            mappings: read_mappings(&*self.db()?, account)?,
        })
    }
    pub fn save_folder_mappings(&self, account: &str, mappings: &[FolderMapping]) -> Result<()> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let data: String = tx
            .query_row("SELECT data FROM accounts WHERE id=?1", [account], |r| {
                r.get(0)
            })
            .map_err(|_| "账号不存在".to_string())?;
        let a: Account = serde_json::from_str(&data).map_err(err)?;
        if a.protocol != "imap" {
            return Err("POP3 不支持服务器文件夹映射".into());
        }
        let mut statement = tx
            .prepare("SELECT data FROM remote_folders WHERE account_id=?1")
            .map_err(err)?;
        let mut folders = statement
            .query_map([account], |r| r.get::<_, String>(0))
            .map_err(err)?
            .map(|row| serde_json::from_str::<RemoteFolder>(&row.map_err(err)?).map_err(err))
            .collect::<Result<Vec<_>>>()?;
        drop(statement);
        let mut roles = Vec::new();
        let mut destinations = Vec::new();
        for mapping in mappings {
            if mapping.role == FolderRole::Inbox {
                return Err("收件箱由服务器定义，不能重新指定".into());
            }
            if roles.contains(&mapping.role) {
                return Err("同一用途只能设置一次".into());
            }
            roles.push(mapping.role);
            if let Some(name) = &mapping.folder {
                let folder = folders
                    .iter()
                    .find(|f| &f.name == name)
                    .ok_or("选择的服务器文件夹已不存在，请刷新目录")?;
                if !folder.selectable || self.folder_isolated_reason(account, name)?.is_some() {
                    return Err("该目录不能存放邮件，请选择子文件夹".into());
                }
                if folder.name.eq_ignore_ascii_case("INBOX")
                    || folder.roles.contains(&FolderRole::Inbox)
                {
                    return Err("不能将收件箱指定为其他特殊用途".into());
                }
                if destinations.contains(name) {
                    return Err("一个文件夹只能手动指定为一种用途".into());
                }
                destinations.push(name.clone());
            }
        }
        tx.execute("INSERT INTO folder_mappings VALUES(?1,?2) ON CONFLICT(account_id) DO UPDATE SET data=excluded.data", params![account, serde_json::to_string(mappings).map_err(err)?]).map_err(err)?;
        for folder in &mut folders {
            if folder.detected_roles.is_none() {
                folder.detected_roles = Some(folder.roles.clone());
            }
            apply_mappings(folder, mappings);
            tx.execute(
                "UPDATE remote_folders SET data=?3 WHERE account_id=?1 AND name=?2",
                params![
                    account,
                    folder.name,
                    serde_json::to_string(folder).map_err(err)?
                ],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
    pub fn sources_for_mail(&self, id: &str) -> Result<Vec<(String, String)>> {
        let db = self.db()?;
        let sources: Vec<(String, String)> = db
            .prepare_cached(
                "SELECT ts.folder, ts.remote_id
                 FROM trusted_sources ts
                 WHERE ts.mail_id=?1 AND ts.active=1
                 ORDER BY
                   EXISTS(SELECT 1 FROM remote_folders rf WHERE rf.account_id=ts.account_id AND rf.name=ts.folder) DESC,
                   (ts.remote_id LIKE '%:%') DESC,
                   ts.folder='INBOX' COLLATE NOCASE DESC",
            )
            .map_err(err)?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        if !sources.is_empty() {
            return Ok(sources);
        }
        let isolated: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sources s JOIN folder_health h ON h.account_id=s.account_id AND h.folder=s.folder WHERE s.mail_id=?1 AND s.active=1)",
                [id],
                |r| r.get(0),
            )
            .map_err(err)?;
        Err(if isolated {
            "这封邮件的服务器来源尚未通过核查，请重新收取真实文件夹后再打开"
        } else {
            "邮件已不在服务器上，且没有本地副本"
        }
        .into())
    }
    pub fn source(&self, id: &str) -> Result<(String, String)> {
        self.sources_for_mail(id)?
            .into_iter()
            .next()
            .ok_or_else(|| "邮件已不在服务器上，且没有本地副本".into())
    }
    pub fn fallback_remote_sources(
        &self,
        mail: &Mail,
        tried: &[(String, String)],
    ) -> Result<Vec<(String, String)>> {
        let db = self.db()?;
        let mut results: Vec<(String, String)> = Vec::new();
        // 1. Exact same UIDVALIDITY:UID in another live server folder (e.g. renamed IMAP folder).
        for (_, remote_id) in tried {
            if !remote_id.contains(':') {
                continue;
            }
            let mut stmt = db
                .prepare_cached(
                    "SELECT ts.folder, ts.remote_id
                     FROM trusted_sources ts
                     WHERE ts.account_id=?1 AND ts.remote_id=?2 AND ts.active=1
                       AND EXISTS(SELECT 1 FROM remote_folders rf WHERE rf.account_id=ts.account_id AND rf.name=ts.folder)
                     LIMIT 5",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map(params![mail.account_id, remote_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(err)?;
            for row in rows {
                let pair = row.map_err(err)?;
                if !tried.contains(&pair) && !results.contains(&pair) {
                    results.push(pair);
                }
            }
        }
        // 2. Same Message-ID in another live server folder of the same account.
        if !mail.message_id.is_empty() && results.len() < 5 {
            let mut stmt = db
                .prepare_cached(
                    "SELECT ts.folder, ts.remote_id
                     FROM messages m
                     JOIN trusted_sources ts ON ts.mail_id=m.id AND ts.account_id=m.account_id AND ts.active=1
                     WHERE m.account_id=?1
                       AND json_extract(m.data,'$.messageId')=?2
                       AND EXISTS(SELECT 1 FROM remote_folders rf WHERE rf.account_id=ts.account_id AND rf.name=ts.folder)
                     LIMIT 5",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map(params![mail.account_id, mail.message_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(err)?;
            for row in rows {
                let pair = row.map_err(err)?;
                if !tried.contains(&pair) && !results.contains(&pair) {
                    results.push(pair);
                }
            }
        }
        Ok(results)
    }
    pub fn source_available(&self, a: &Account, folder: &str, remote: &str) -> Result<bool> {
        ReceiveLookup::new(self)?.source_available(a, folder, remote)
    }
    pub(crate) fn cached_flag_uids(
        &self,
        account: &Account,
        folder: &str,
        validity: u32,
    ) -> Result<std::collections::HashSet<u32>> {
        if self.folder_isolated_reason(&account.id, folder)?.is_some() {
            return Ok(Default::default());
        }
        let should_save = self.should_save_folder(account, folder)?;
        let db = self.db()?;
        // 快路径：仅头部同步夹直接走 sources 覆盖主键，免去 18 万行 JOIN message_listing
        // 与逐行 json_extract；完整保存夹改用 search_documents 原生整型列 saved_locally。
        let mut stmt = if should_save {
            db.prepare(
                "SELECT s.remote_id FROM sources s \
                 JOIN search_documents d ON d.mail_id=s.mail_id AND d.account_id=s.account_id \
                 WHERE s.account_id=?1 AND s.folder=?2 AND d.saved_locally=1",
            )
            .map_err(err)?
        } else {
            db.prepare("SELECT remote_id FROM sources WHERE account_id=?1 AND folder=?2")
                .map_err(err)?
        };
        let rows = stmt
            .query_map(params![account.id, folder], |r| r.get::<_, String>(0))
            .map_err(err)?;
        let mut uids = std::collections::HashSet::new();
        for row in rows {
            if let Some((Some(v), uid, None)) =
                crate::operations::remote_identity(&row.map_err(err)?)
            {
                if v == validity {
                    uids.insert(uid);
                }
            }
        }
        Ok(uids)
    }
    /// Merge observations without enqueueing a write back to the server. A
    /// single canonical active location controls flags on a deduplicated mail:
    /// INBOX first, then its original location, then a deterministic fallback.
    pub(crate) fn merge_remote_flags(
        &self,
        account: &Account,
        folder: &str,
        flags: &[(String, bool, bool)],
    ) -> Result<usize> {
        if flags.is_empty() {
            return Ok(0);
        }
        let mut db = self.db()?;
        // 写前无锁差异比对：37 万封旧邮件里 99.99% 标记未变，先按原生列
        // search_documents(is_read, starred) 读出当前夹状态过滤，无变化直接零写事务返回，
        // 彻底消除每次同步对 37 万行跑复杂 CTE UPDATE 导致的写锁长停顿。
        let diff: Vec<&(String, bool, bool)> = {
            let mut local = std::collections::HashMap::<String, (bool, bool)>::new();
            let mut q = db
                .prepare(
                    "SELECT s.remote_id, d.is_read, d.starred FROM sources s \
                     JOIN search_documents d ON d.mail_id=s.mail_id AND d.account_id=s.account_id \
                     WHERE s.account_id=?1 AND s.folder=?2 AND s.active=1",
                )
                .map_err(err)?;
            let rows = q
                .query_map(params![account.id, folder], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)? != 0,
                        r.get::<_, i64>(2)? != 0,
                    ))
                })
                .map_err(err)?;
            for row in rows {
                let (remote_id, is_read, starred) = row.map_err(err)?;
                local.insert(remote_id, (is_read, starred));
            }
            let mut touched = std::collections::HashSet::<&str>::new();
            let mut out = Vec::new();
            for entry in flags {
                if touched.contains(entry.0.as_str())
                    || local.get(entry.0.as_str()) != Some(&(entry.1, entry.2))
                {
                    touched.insert(entry.0.as_str());
                    out.push(entry);
                }
            }
            out
        };
        if diff.is_empty() {
            return Ok(0);
        }
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT data FROM accounts WHERE id=?1",
                [&account.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let Some(current) = current else {
            return Ok(0);
        };
        let current: Account = serde_json::from_str(&current).map_err(err)?;
        let identity = crate::operations::identity(account);
        if !current.enabled
            || current.protocol != "imap"
            || crate::operations::identity(&current) != identity
        {
            return Ok(0);
        }
        let mut changed = 0;
        let mut stmt = tx.prepare("WITH observed AS (SELECT m.id,json_set(data,
                '$.isRead',CASE WHEN json_extract(m.data,'$.localReadOverride') IS NOT NULL OR EXISTS(SELECT 1 FROM server_operations o WHERE o.account_id=?1 AND o.folder=?2 AND o.remote_id=?3 AND json_extract(o.data,'$.mailId')=m.id AND o.action='read' AND o.status IN ('queued','running','blocked') AND json_extract(o.data,'$.identity')=?6 AND json_extract(o.data,'$.value')=json_extract(m.data,'$.isRead')) THEN json(CASE json_extract(m.data,'$.isRead') WHEN 1 THEN 'true' ELSE 'false' END) ELSE json(?4) END,
                '$.starred',CASE WHEN json_extract(m.data,'$.localStarOverride') IS NOT NULL OR EXISTS(SELECT 1 FROM server_operations o WHERE o.account_id=?1 AND o.folder=?2 AND o.remote_id=?3 AND json_extract(o.data,'$.mailId')=m.id AND o.action='star' AND o.status IN ('queued','running','blocked') AND json_extract(o.data,'$.identity')=?6 AND json_extract(o.data,'$.value')=json_extract(m.data,'$.starred')) THEN json(CASE json_extract(m.data,'$.starred') WHEN 1 THEN 'true' ELSE 'false' END) ELSE json(?5) END) AS next_data
                FROM trusted_sources target JOIN messages m ON m.id=target.mail_id AND m.account_id=target.account_id WHERE target.account_id=?1 AND target.folder=?2 AND target.remote_id=?3 AND target.active=1
                AND ?2=(SELECT s.folder FROM trusted_sources s JOIN message_listing origin ON origin.id=s.mail_id WHERE s.account_id=?1 AND s.mail_id=m.id AND s.active=1 ORDER BY s.folder='INBOX' COLLATE NOCASE DESC,s.folder=json_extract(origin.data,'$.sourceFolder') DESC,s.folder COLLATE NOCASE,s.folder LIMIT 1))
                UPDATE messages SET data=(SELECT next_data FROM observed WHERE observed.id=messages.id) WHERE id IN (SELECT observed.id FROM observed JOIN messages original ON original.id=observed.id WHERE observed.next_data!=original.data)").map_err(err)?;
        for (remote, read, star) in diff {
            // Pending, running and rejected writes protect each flag separately.
            // Completed writes don't suppress later changes from other clients.
            // Only an intention for this exact current account/source applies.
            changed += stmt
                .execute(params![
                    account.id,
                    folder,
                    remote,
                    read.to_string(),
                    star.to_string(),
                    identity
                ])
                .map_err(err)?;
        }
        drop(stmt);
        tx.commit().map_err(err)?;
        Ok(changed)
    }
    pub fn unknown_dates(&self, account: &str, folder: &str) -> Result<Vec<String>> {
        let db = self.db()?;
        // 走 search_account_time(account_id, instant DESC, mail_id) 索引直接定位 instant IS NULL，
        // 避免对 18 万行 message_listing 逐行 json_extract(data,'$.date')。
        let mut q = db
            .prepare(
                "SELECT s.remote_id FROM search_documents d \
                 JOIN sources s ON s.mail_id=d.mail_id AND s.account_id=d.account_id \
                 JOIN message_listing m ON m.id=d.mail_id \
                 WHERE d.account_id=?1 AND d.instant IS NULL \
                 AND s.folder=?2 AND s.active=1 AND json_extract(m.data,'$.date')=''",
            )
            .map_err(err)?;
        let rows = q
            .query_map(params![account, folder], |r| r.get(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err);
        rows
    }
    pub fn set_server_dates_batch(
        &self,
        account: &str,
        folder: &str,
        dates: &[(String, String)],
    ) -> Result<()> {
        if dates.is_empty() {
            return Ok(());
        }
        let parsed: Vec<(&str, String)> = dates
            .iter()
            .filter_map(|(remote, raw_date)| {
                let norm = archive::parse_date(raw_date).or_else(|| {
                    chrono::DateTime::parse_from_rfc3339(raw_date)
                        .ok()
                        .map(|d| d.to_rfc3339())
                })?;
                Some((remote.as_str(), norm))
            })
            .collect();
        if parsed.is_empty() {
            return Ok(());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut stmt = tx
            .prepare(
                "UPDATE messages SET data=json_set(data,'$.serverDate',?4,'$.date',CASE WHEN json_extract(data,'$.date')='' THEN ?4 ELSE json_extract(data,'$.date') END) \
                 WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
            )
            .map_err(err)?;
        for (remote, date) in parsed {
            stmt.execute(params![account, folder, remote, date])
                .map_err(err)?;
        }
        drop(stmt);
        tx.commit().map_err(err)
    }
    pub fn set_server_date(
        &self,
        account: &str,
        folder: &str,
        remote: &str,
        date: &str,
    ) -> Result<()> {
        let Some(date) = archive::parse_date(date).or_else(|| {
            chrono::DateTime::parse_from_rfc3339(date)
                .ok()
                .map(|d| d.to_rfc3339())
        }) else {
            return Ok(());
        };
        self.db()?.execute("UPDATE messages SET data=json_set(data,'$.serverDate',?4,'$.date',CASE WHEN json_extract(data,'$.date')='' THEN ?4 ELSE json_extract(data,'$.date') END) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",params![account,folder,remote,date]).map_err(err)?;
        Ok(())
    }
    pub fn set_remote_metadata(
        &self,
        account: &str,
        folder: &str,
        remote: &str,
        size: Option<u32>,
        attachments: Option<bool>,
        cc: &str,
        priority: &str,
        sender_on_behalf_of: &str,
    ) -> Result<()> {
        self.db()?.execute("UPDATE messages SET data=json_set(data,'$.size',COALESCE(?4,json_extract(data,'$.size')),'$.hasAttachments',json(CASE COALESCE(?5,json_extract(data,'$.hasAttachments')) WHEN 1 THEN 'true' ELSE 'false' END),'$.attachmentMetadataKnown',json(CASE WHEN ?5 IS NOT NULL OR json_extract(data,'$.attachmentMetadataKnown')=1 THEN 'true' ELSE 'false' END),'$.cc',?6,'$.priority',?7,'$.senderOnBehalfOf',?8,'$.headerMetadataKnown',json('true')) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",params![account,folder,remote,size,attachments,cc,priority,sender_on_behalf_of]).map_err(err)?;
        Ok(())
    }
    pub fn mail_metadata(&self, id: &str) -> Result<Mail> {
        let data: String = self
            .db()?
            .query_row("SELECT data FROM message_listing WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let mut mail: Mail = serde_json::from_str(&data).map_err(err)?;
        let (conversation_id, conversation_count) = self.conversation_position(&mail)?;
        mail.conversation_id = conversation_id;
        mail.conversation_count = conversation_count;
        Ok(mail)
    }
    pub fn message_raw(&self, mail: &Mail) -> Result<Vec<u8>> {
        let _archive = self.archive_gate.read().map_err(err)?;
        let current = self.mail(&mail.id)?;
        let mail = &current;
        if mail.saved_locally {
            archive::read_raw(&self.root, &mail.hash)
        } else {
            if let Some(raw) = crate::read_cache::get(self, mail)? {
                return Ok(raw);
            }
            let raw = network::read_remote(self, &self.account(&mail.account_id)?, mail)?;
            if let Err(error) = crate::read_cache::put(self, mail, &raw) {
                let _ = self.log(&format!("阅读缓存写入失败：{error}"));
            }
            Ok(raw)
        }
    }
}

fn read_mappings(db: &rusqlite::Connection, account: &str) -> Result<Vec<FolderMapping>> {
    let data: Option<String> = db
        .query_row(
            "SELECT data FROM folder_mappings WHERE account_id=?1",
            [account],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    data.map(|s| serde_json::from_str(&s).map_err(err))
        .unwrap_or_else(|| Ok(Vec::new()))
}
fn apply_mappings(folder: &mut RemoteFolder, mappings: &[FolderMapping]) {
    folder.roles = folder
        .detected_roles
        .clone()
        .unwrap_or_else(|| folder.roles.clone());
    // Explicit destinations override discovery on that folder. Unassigned roles
    // stay as discovered elsewhere; a missing destination never silently falls back.
    folder
        .roles
        .retain(|role| !mappings.iter().any(|m| &m.role == role));
    if let Some(mapping) = mappings
        .iter()
        .find(|m| m.folder.as_deref() == Some(&folder.name))
    {
        folder.roles = vec![mapping.role];
    }
    normalize_folder(folder);
}

// RFC 6154 roles are authoritative. Exact conventional names are a fallback
// for servers without SPECIAL-USE; never classify by a substring of a user path.
pub fn folder_roles<'a>(
    name: &str,
    delimiter: Option<&str>,
    attributes: impl IntoIterator<Item = &'a str>,
) -> Vec<FolderRole> {
    let mut roles = Vec::new();
    if name.eq_ignore_ascii_case("INBOX") {
        roles.push(FolderRole::Inbox);
    }
    for attr in attributes {
        let role = match attr.to_ascii_lowercase().as_str() {
            "\\sent" => FolderRole::Sent,
            "\\drafts" => FolderRole::Drafts,
            "\\trash" => FolderRole::Trash,
            "\\junk" | "\\spam" => FolderRole::Junk,
            "\\archive" => FolderRole::Archive,
            "\\all" | "\\allmail" => FolderRole::All,
            "\\flagged" | "\\starred" => FolderRole::Flagged,
            "\\important" => FolderRole::Important,
            _ => continue,
        };
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    if !roles.is_empty() {
        return roles;
    }
    let decoded = display_name(name);
    let (parent, leaf) = delimiter
        .and_then(|d| decoded.rsplit_once(d))
        .unwrap_or(("", &decoded));
    if !["", "inbox", "[gmail]", "[googlemail]"].contains(&parent.to_ascii_lowercase().as_str()) {
        return roles;
    }
    let role = match leaf.to_lowercase().as_str() {
        "inbox" | "收件箱" => FolderRole::Inbox,
        "sent" | "sent messages" | "sent items" | "sent mail" | "已发送" | "已发送邮件" => {
            FolderRole::Sent
        }
        "drafts" | "draft" | "草稿" | "草稿箱" => FolderRole::Drafts,
        "trash" | "deleted messages" | "deleted items" | "已删除" | "已删除邮件" | "废纸篓" => {
            FolderRole::Trash
        }
        "junk" | "junk email" | "spam" | "垃圾邮件" | "垃圾箱" => FolderRole::Junk,
        "archive" | "archives" | "归档" | "存档" => FolderRole::Archive,
        "all mail" | "所有邮件" => FolderRole::All,
        "starred" | "星标邮件" => FolderRole::Flagged,
        "important" | "重要邮件"
            if parent.eq_ignore_ascii_case("[gmail]")
                || parent.eq_ignore_ascii_case("[googlemail]") =>
        {
            FolderRole::Important
        }
        _ => return roles,
    };
    roles.push(role);
    roles
}
pub fn listed_folder(account: &str, name: &imap::types::Name) -> RemoteFolder {
    let mut folder = RemoteFolder {
        account_id: account.into(),
        detected_roles: None,
        sync_error: None,
        name: name.name().into(),
        display_name: display_name(name.name()),
        delimiter: name.delimiter().map(str::to_string),
        selectable: !name
            .attributes()
            .contains(&imap::types::NameAttribute::NoSelect),
        roles: folder_roles(
            name.name(),
            name.delimiter(),
            name.attributes().iter().filter_map(|a| {
                if let imap::types::NameAttribute::Custom(value) = a {
                    Some(value.as_ref())
                } else {
                    None
                }
            }),
        ),
    };
    normalize_folder(&mut folder);
    folder
}
pub(crate) fn normalize_folder(folder: &mut RemoteFolder) {
    folder.display_name = display_name(&folder.name);
    if folder.roles.is_empty() && folder.detected_roles.is_none() {
        folder.roles = folder_roles(&folder.name, folder.delimiter.as_deref(), []);
    }
    let label = match folder.roles.first() {
        Some(FolderRole::Inbox) => "收件箱",
        Some(FolderRole::Sent) => "已发送",
        Some(FolderRole::Drafts) => "草稿箱",
        Some(FolderRole::Trash) => "已删除",
        Some(FolderRole::Junk) => "垃圾邮件",
        Some(FolderRole::Archive) => "归档",
        Some(FolderRole::All) => "所有邮件",
        Some(FolderRole::Flagged) => "星标邮件",
        Some(FolderRole::Important) => "重要邮件",
        None => return,
    };
    let decoded = display_name(&folder.name);
    folder.display_name = if let Some((delimiter, (parent, _))) = folder
        .delimiter
        .as_deref()
        .and_then(|d| decoded.rsplit_once(d).map(|parts| (d, parts)))
    {
        format!("{parent}{delimiter}{label}")
    } else {
        label.into()
    };
}
fn normalize_provider_container(account: &Account, folder: &mut RemoteFolder) {
    if !folder.roles.is_empty() {
        return;
    }
    let host = account.incoming_host.to_ascii_lowercase();
    let name = display_name(&folder.name);
    let tencent = matches!(host.as_str(), "imap.qq.com" | "imap.exmail.qq.com")
        && matches!(name.as_str(), "其他文件夹" | "我的文件夹");
    let gmail = host == "imap.gmail.com"
        && matches!(
            name.to_ascii_lowercase().as_str(),
            "[gmail]" | "[google mail]" | "[googlemail]"
        );
    if tencent || gmail {
        // LIST occasionally calls these grouping roots selectable. Never
        // EXAMINE them or reconcile their old, unverified direct sources.
        folder.selectable = false;
    }
}
pub fn excluded_from_auto_sync(folder: &RemoteFolder) -> bool {
    folder
        .roles
        .iter()
        .any(|role| matches!(role, FolderRole::Trash | FolderRole::Junk))
}
// IMAP modified UTF-7 is a wire name; never pass a decoded display name back
// to SELECT. Retain exact wire names in queries and source tracking.
pub fn display_name(name: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut out = String::new();
    let mut tail = name;
    while let Some(i) = tail.find('&') {
        out.push_str(&tail[..i]);
        tail = &tail[i + 1..];
        let Some(end) = tail.find('-') else {
            out.push('&');
            out.push_str(tail);
            return out;
        };
        let token = &tail[..end];
        if token.is_empty() {
            out.push('&');
        } else {
            let mut encoded = token.replace(',', "/");
            while encoded.len() % 4 != 0 {
                encoded.push('=');
            }
            let decoded = STANDARD
                .decode(encoded)
                .ok()
                .filter(|b| b.len() % 2 == 0)
                .and_then(|b| {
                    String::from_utf16(
                        &b.chunks_exact(2)
                            .map(|p| u16::from_be_bytes([p[0], p[1]]))
                            .collect::<Vec<_>>(),
                    )
                    .ok()
                });
            out.push_str(&decoded.unwrap_or_else(|| format!("&{token}-")));
        }
        tail = &tail[end + 1..];
    }
    out.push_str(tail);
    if out.eq_ignore_ascii_case("INBOX") {
        "收件箱".into()
    } else {
        out
    }
}

// Render folder names in activity/error text once at the display boundary.
// Keep stored diagnostics and protocol paths intact, including older logs.
pub fn display_activity(message: &str) -> String {
    const PREFIX: &str = "文件夹「";
    let mut out = String::with_capacity(message.len());
    let mut tail = message;
    while let Some(start) = tail.find(PREFIX) {
        let name_start = start + PREFIX.len();
        let Some(end) = tail[name_start..].find('」') else {
            break;
        };
        out.push_str(&tail[..name_start]);
        out.push_str(&display_name(&tail[name_start..name_start + end]));
        out.push('」');
        tail = &tail[name_start + end + '」'.len_utf8()..];
    }
    out.push_str(tail);
    out
}

#[cfg(test)]
mod folder_tests {
    use super::*;
    #[test]
    fn authoritative_roles_override_names_and_preserve_multiple_uses() {
        assert_eq!(
            folder_roles("Trash", Some("/"), ["\\Sent"]),
            vec![FolderRole::Sent]
        );
        assert_eq!(
            folder_roles("Custom", Some("/"), ["\\All", "\\Archive", "\\ALL"]),
            vec![FolderRole::All, FolderRole::Archive]
        );
        assert_eq!(
            folder_roles("INBOX", Some("/"), []),
            vec![FolderRole::Inbox]
        );
        assert_eq!(
            folder_roles("Important", None, ["\\Flagged"]),
            vec![FolderRole::Flagged]
        );
        assert_eq!(
            folder_roles("[Gmail]/Important", Some("/"), []),
            vec![FolderRole::Important]
        );
        assert!(folder_roles("Important", Some("/"), []).is_empty());
    }
    #[test]
    fn aliases_are_exact_and_do_not_skip_personal_folders() {
        for name in ["Sent Messages", "Sent Items", "INBOX.Sent"] {
            assert_eq!(folder_roles(name, Some("."), []), vec![FolderRole::Sent]);
        }
        assert_eq!(
            folder_roles("[Gmail]/Sent Mail", Some("/"), ["\\Sent"]),
            vec![FolderRole::Sent]
        );
        assert_eq!(
            folder_roles("[GoogleMail]/All Mail", Some("/"), []),
            vec![FolderRole::All]
        );
        assert_eq!(folder_roles("&UXZO1mWHTvZZOQ-", Some("/"), []), vec![]);
        for name in [
            "My Spam Research",
            "Work/Sent",
            "Team/Trash",
            "Deleted Reports",
            "literal/Sent",
        ] {
            assert!(folder_roles(name, Some("/"), []).is_empty());
        }
        assert!(folder_roles("literal/Sent", None, []).is_empty());
    }
    #[test]
    fn cache_migration_keeps_wire_names_and_role_labels_keep_hierarchy() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        store.db().unwrap().execute("INSERT INTO remote_folders VALUES('a','INBOX.Sent Items',?1)", [r#"{"accountId":"a","name":"INBOX.Sent Items","displayName":"INBOX.Sent Items","delimiter":".","selectable":true}"#]).unwrap();
        drop(store);
        let reopened = Store::new(dir.path().into()).unwrap();
        let folder = &reopened.remote_folders(None).unwrap()[0];
        assert_eq!(folder.name, "INBOX.Sent Items");
        assert_eq!(folder.display_name, "INBOX.已发送");
        assert_eq!(folder.roles, vec![FolderRole::Sent]);
        let json: String = reopened
            .db()
            .unwrap()
            .query_row("SELECT data FROM remote_folders", [], |r| r.get(0))
            .unwrap();
        assert!(json.contains("\"sent\""));
    }
    #[test]
    fn trash_and_junk_are_excluded_by_role_but_all_mail_is_not_an_archive_target() {
        let mut folder = RemoteFolder {
            account_id: "a".into(),
            detected_roles: None,
            name: "VendorCustom".into(),
            display_name: "VendorCustom".into(),
            delimiter: None,
            selectable: true,
            sync_error: None,
            roles: vec![FolderRole::Trash],
        };
        assert!(excluded_from_auto_sync(&folder));
        folder.roles = vec![FolderRole::Junk];
        assert!(excluded_from_auto_sync(&folder));
        folder.roles = vec![FolderRole::All];
        assert!(!excluded_from_auto_sync(&folder));
        assert!(!folder.roles.contains(&FolderRole::Archive));
    }

    #[test]
    fn sources_for_mail_prefers_live_remote_folders_and_imap_uids() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        let rf = |name: &str| RemoteFolder {
            account_id: a.id.clone(),
            detected_roles: None,
            name: name.into(),
            display_name: name.into(),
            delimiter: None,
            selectable: true,
            sync_error: None,
            roles: vec![],
        };
        store.save_remote_folders(&a.id, &[rf("The Great Baltic")]).unwrap();
        let db = store.db().unwrap();
        db.execute(
            "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES(?1,'Poland','108:17005','m1',1), (?1,'Sent','uuid-1','m1',1), (?1,'The Great Baltic','108:17005','m1',1)",
            [&a.id],
        )
        .unwrap();
        let ranked = store.sources_for_mail("m1").unwrap();
        assert_eq!(ranked[0], ("The Great Baltic".into(), "108:17005".into()));
        assert_eq!(ranked[1], ("Poland".into(), "108:17005".into()));
        assert_eq!(ranked[2], ("Sent".into(), "uuid-1".into()));
        assert_eq!(
            store.source("m1").unwrap(),
            ("The Great Baltic".into(), "108:17005".into())
        );
    }

    #[test]
    fn fallback_remote_sources_finds_renamed_folder_by_uid_and_message_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        let rf = |name: &str| RemoteFolder {
            account_id: a.id.clone(),
            detected_roles: None,
            name: name.into(),
            display_name: name.into(),
            delimiter: None,
            selectable: true,
            sync_error: None,
            roles: vec![],
        };
        store.save_remote_folders(&a.id, &[rf("The Great Baltic")]).unwrap();
        let (mut m1, _, _) = archive::parse(&crate::tests::raw(), &a, "Poland").unwrap();
        m1.id = "stale-poland".into();
        m1.hash = "h1".into();
        m1.message_id = "<same-msg@example.com>".into();
        m1.saved_locally = false;
        let mut m2 = m1.clone();
        m2.id = "live-baltic".into();
        m2.hash = "h2".into();
        let mut m3 = m1.clone();
        m3.id = "live-baltic-other-uid".into();
        m3.hash = "h3".into();
        {
            let db = store.db().unwrap();
            for m in [&m1, &m2, &m3] {
                db.execute(
                    "INSERT INTO messages(id,account_id,hash,data,parser_version) VALUES(?1,?2,?3,?4,?5)",
                    params![m.id, a.id, m.hash, serde_json::to_string(m).unwrap(), archive::PARSER_VERSION],
                )
                .unwrap();
            }
            db.execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES
                 (?1,'Poland','108:17005','stale-poland',1),
                 (?1,'The Great Baltic','108:17005','live-baltic',1),
                 (?1,'The Great Baltic','108:19999','live-baltic-other-uid',1)",
                [&a.id],
            )
            .unwrap();
        }
        let fb = store
            .fallback_remote_sources(&m1, &[("Poland".into(), "108:17005".into())])
            .unwrap();
        assert_eq!(fb[0], ("The Great Baltic".into(), "108:17005".into()));
        assert!(fb.contains(&("The Great Baltic".into(), "108:19999".into())));
    }

    #[test]
    fn save_remote_folders_and_startup_cleanup_deactivate_removed_sources_safely() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let mut a = crate::tests::account();
        a.save_locally = false;
        store.save_account(&a).unwrap();
        let rf = |name: &str| RemoteFolder {
            account_id: a.id.clone(),
            detected_roles: None,
            name: name.into(),
            display_name: name.into(),
            delimiter: None,
            selectable: true,
            sync_error: None,
            roles: vec![],
        };
        store
            .save_remote_folders(&a.id, &[rf("Poland"), rf("The Great Baltic")])
            .unwrap();

        let (mut m_orphan, _, _) = archive::parse(&crate::tests::raw(), &a, "Poland").unwrap();
        m_orphan.id = "orphan-online".into();
        m_orphan.hash = "ho".into();
        m_orphan.saved_locally = false;
        let mut m_local = m_orphan.clone();
        m_local.id = "saved-local".into();
        m_local.hash = "hl".into();
        m_local.saved_locally = true;
        let mut m_shared = m_orphan.clone();
        m_shared.id = "shared-live".into();
        m_shared.hash = "hs".into();
        m_shared.saved_locally = false;
        {
            let db = store.db().unwrap();
            for m in [&m_orphan, &m_local, &m_shared] {
                db.execute(
                    "INSERT INTO messages(id,account_id,hash,data,parser_version) VALUES(?1,?2,?3,?4,?5)",
                    params![m.id, a.id, m.hash, serde_json::to_string(m).unwrap(), archive::PARSER_VERSION],
                )
                .unwrap();
            }
            db.execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES
                 (?1,'Poland','108:1','orphan-online',1),
                 (?1,'Poland','108:2','saved-local',1),
                 (?1,'Poland','108:3','shared-live',1),
                 (?1,'The Great Baltic','108:3','shared-live',1),
                 (?1,'Sent','outbox-1','saved-local',1)",
                [&a.id],
            )
            .unwrap();
        }

        // Passing empty folder list must NOT wipe existing sources.
        store.save_remote_folders(&a.id, &[]).unwrap();
        assert_eq!(
            store
                .db()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM sources WHERE folder='Poland' AND active=1", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );

        // Re-populate remote_folders with Poland so the subsequent diff detects Poland as removed.
        store
            .save_remote_folders(&a.id, &[rf("Poland"), rf("The Great Baltic")])
            .unwrap();
        // Removing Poland when valid folders remain cleans up stale sources while keeping local & shared.
        store.save_remote_folders(&a.id, &[rf("The Great Baltic")]).unwrap();
        let db = store.db().unwrap();
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM sources WHERE folder='Poland' AND active=1", [], |r| r.get::<_, i64>(0)).unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM messages WHERE id='orphan-online'", [], |r| r.get::<_, i64>(0)).unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM messages WHERE id='saved-local'", [], |r| r.get::<_, i64>(0)).unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM messages WHERE id='shared-live'", [], |r| r.get::<_, i64>(0)).unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM sources WHERE folder='Sent' AND active=1", [], |r| r.get::<_, i64>(0)).unwrap(),
            1
        );
        drop(db);

        // Simulate pre-existing stale unlisted folder for one-time startup cleanup.
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources(account_id,folder,remote_id,mail_id,active) VALUES(?1,'LegacyRenamed','108:99','saved-local',1)",
                [&a.id],
            )
            .unwrap();
        assert_eq!(store.cleanup_stale_unlisted_sources_once().unwrap(), 1);
        assert_eq!(
            store
                .db()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM sources WHERE folder='LegacyRenamed' AND active=1", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(store.cleanup_stale_unlisted_sources_once().unwrap(), 0);
    }
}
