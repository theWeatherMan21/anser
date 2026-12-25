use crate::{models::*, store::Store};
use rusqlite::OptionalExtension;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    id: String,
    account_id: String,
    #[serde(default)]
    message_id: String,
    #[serde(default)]
    server_message_id: String,
    #[serde(default)]
    in_reply_to: Vec<String>,
    #[serde(default)]
    references: Vec<String>,
    trashed: bool,
}
pub struct Index {
    pub roots: HashMap<String, String>,
    pub counts: HashMap<(String, bool), usize>,
}
fn chronological(a: &Mail, b: &Mail) -> std::cmp::Ordering {
    // A missing or malformed Date header must not push a reply to the top of
    // the thread: the server-side date is the next best evidence.
    let parse_ts = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .or_else(|| {
                crate::archive::parse_date(value)
                    .and_then(|iso| chrono::DateTime::parse_from_rfc3339(&iso).ok())
            })
    };
    let instant = |mail: &Mail| parse_ts(&mail.date).or_else(|| parse_ts(&mail.server_date));
    match (instant(a), instant(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
    .then(a.id.cmp(&b.id))
}
fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}
/// RFC 5322 Message-ID 域名部分大小写不敏感；统一折叠域名为小写，避免
/// Foxmail / Exmail / Exchange 转发改写域名大小写导致同一会话断链。
pub(crate) fn normalize_msg_id_token(token: &str) -> String {
    if let Some((local, domain)) = token.rsplit_once('@') {
        if domain.bytes().any(|b| b.is_ascii_uppercase()) {
            return format!("{local}@{}", domain.to_ascii_lowercase());
        }
    }
    token.to_string()
}

/// 正常业务长会话（如 40 封往来邮件）的 `References` 常含 10–50 个 Message-ID；
/// 只有超过 50 个的异常系统邮件才截断到最近 12 个直接祖先，既不把 40 封长线程
/// 在中间缺封时拆成孤立单封，又防止几百个无关历史 ID 合并成巨型线程。
pub(crate) fn reference_tokens(references: &[String]) -> &[String] {
    const MAX_FULL_REFERENCES: usize = 50;
    const TAIL_FALLBACK_REFERENCES: usize = 12;
    if references.len() > MAX_FULL_REFERENCES {
        &references[references.len() - TAIL_FALLBACK_REFERENCES..]
    } else {
        references
    }
}

fn index(links: &[Link]) -> Index {
    let mut parents: Vec<_> = (0..links.len()).collect();
    let mut owners = HashMap::new();
    for (i, link) in links.iter().enumerate() {
        let parent_tokens = reference_tokens(&link.references);
        for token in std::iter::once(&link.message_id)
            .chain(std::iter::once(&link.server_message_id))
            .chain(&link.in_reply_to)
            .chain(parent_tokens)
            .filter(|t| !t.is_empty())
        {
            // Missing ancestors are still valid shared links. Account IDs form
            // part of the key, even when two mailboxes receive the same MIME.
            let key = (link.account_id.clone(), normalize_msg_id_token(token));
            if let Some(&other) = owners.get(&key) {
                let a = root(&mut parents, i);
                let b = root(&mut parents, other);
                parents[a] = b;
            } else {
                owners.insert(key, i);
            }
        }
    }
    let mut names: HashMap<usize, String> = HashMap::new();
    for (i, link) in links.iter().enumerate() {
        let group = root(&mut parents, i);
        let name = names.entry(group).or_insert_with(|| link.id.clone());
        if link.id < *name {
            *name = link.id.clone();
        }
    }
    let mut roots = HashMap::new();
    let mut counts = HashMap::new();
    let mut seen = HashSet::new();
    for (i, link) in links.iter().enumerate() {
        let name = names[&root(&mut parents, i)].clone();
        roots.insert(link.id.clone(), name.clone());
        let identity = if !link.server_message_id.is_empty() {
            link.server_message_id.clone()
        } else if link.message_id.is_empty() {
            format!("local:{}", link.id)
        } else {
            link.message_id.clone()
        };
        if seen.insert((name.clone(), link.trashed, identity)) {
            *counts.entry((name, link.trashed)).or_insert(0) += 1;
        }
    }
    Index { roots, counts }
}
pub fn summaries(messages: Vec<Mail>, index: &Index) -> Vec<Mail> {
    let mut positions = HashMap::new();
    let mut out: Vec<Mail> = Vec::new();
    for mut mail in messages {
        let key = index.roots.get(&mail.id).unwrap_or(&mail.id).clone();
        if let Some(&i) = positions.get(&key) {
            let previous: &mut Mail = &mut out[i];
            previous.is_read &= mail.is_read;
            previous.starred |= mail.starred;
            previous.has_attachments |= mail.has_attachments;
        } else {
            positions.insert(key.clone(), out.len());
            mail.conversation_count = *index.counts.get(&(key.clone(), mail.trashed)).unwrap_or(&1);
            mail.conversation_id = key;
            out.push(mail);
        }
    }
    out
}
fn links_in(db: &rusqlite::Connection) -> Result<Vec<Link>> {
    let mut query = db.prepare("SELECT json_object('id',id,'accountId',account_id,'messageId',COALESCE(json_extract(data,'$.messageId'),''),'serverMessageId',COALESCE(json_extract(data,'$.serverMessageId'),''),'inReplyTo',json(COALESCE(json_extract(data,'$.inReplyTo'),'[]')),'references',json(COALESCE(json_extract(data,'$.references'),'[]')),'trashed',json(CASE WHEN json_extract(data,'$.trashed') THEN 'true' ELSE 'false' END)) FROM readable_listing").map_err(err)?;
    let links = query
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(err)?
        .map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
        .collect::<Result<Vec<Link>>>()?;
    Ok(links)
}
pub(crate) struct Member {
    pub id: String,
    pub root: String,
    pub trashed: bool,
}
pub(crate) fn projection(db: &rusqlite::Connection) -> Result<(Index, Vec<Member>)> {
    let links = links_in(db)?;
    let graph = index(&links);
    let members = links
        .into_iter()
        .map(|link| Member {
            root: graph.roots[&link.id].clone(),
            id: link.id,
            trashed: link.trashed,
        })
        .collect();
    Ok((graph, members))
}

impl Store {
    pub fn mark_folder_read(
        &self,
        account_id: &str,
        folder: &str,
        tree: bool,
        delimiter: &str,
        starred: bool,
    ) -> Result<u64> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        crate::remote::account_in(&tx, account_id)?;
        if starred && (!folder.is_empty() || tree || !delimiter.is_empty()) {
            return Err("星标邮件范围无效".into());
        }
        if !starred {
            if folder.is_empty() || (tree && delimiter.is_empty()) {
                return Err("文件夹范围无效".into());
            }
            let known: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM remote_folders WHERE account_id=?1 AND (name=?2 OR (?3=1 AND json_extract(data,'$.delimiter')=?4 AND substr(name,1,length(?2||?4))=?2||?4)))",
                    rusqlite::params![account_id, folder, tree, delimiter],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !known {
                return Err("服务器文件夹不存在，请重新展开账号目录".into());
            }
        }
        // Select every unread message in the trusted folder scope before changing
        // flags. This is independent of the currently loaded UI page or filter.
        let mut stmt = tx
            .prepare(
                "SELECT DISTINCT d.mail_id FROM search_documents d
                 JOIN trusted_sources s ON s.mail_id=d.mail_id AND s.account_id=d.account_id
                 WHERE d.account_id=?1 AND d.is_read=0 AND d.trashed=0 AND s.active=1
                 AND ((?5=1 AND d.starred=1) OR (?5=0 AND
                      (s.folder=?2 OR (?3=1 AND ?4!='' AND substr(s.folder,1,length(?2||?4))=?2||?4))))
                 ORDER BY d.mail_id",
            )
            .map_err(err)?;
        let ids = stmt
            .query_map(
                rusqlite::params![account_id, folder, tree, delimiter, starred],
                |r| r.get::<_, String>(0),
            )
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        drop(stmt);
        let mut updated = std::collections::HashSet::new();
        for id in &ids {
            for related in Self::related_mail_ids(&tx, id)? {
                if updated.insert(related.clone()) {
                    Self::change_mail_in(&tx, &related, "read", "true")?;
                }
            }
        }
        tx.commit().map_err(err)?;
        if !ids.is_empty() {
            self.wake.operations.notify();
        }
        Ok(ids.len() as u64)
    }

    pub fn change_mail(&self, id: &str, action: &str, value: &str) -> Result<()> {
        if matches!(action, "read" | "star" | "trash" | "pin") && !matches!(value, "true" | "false")
        {
            return Err("无效状态值".into());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        for related in Self::related_mail_ids(&tx, id)? {
            Self::change_mail_in(&tx, &related, action, value)?;
        }
        tx.commit().map_err(err)?;
        if matches!(action, "read" | "star") {
            self.wake.operations.notify();
        }
        self.maybe_checkpoint_wal_throttled(32);
        Ok(())
    }

    pub fn change_mails_batch(&self, ids: &[String], action: &str, value: &str) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        if matches!(action, "read" | "star" | "trash" | "pin") && !matches!(value, "true" | "false")
        {
            return Err("无效状态值".into());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            for related in Self::related_mail_ids(&tx, id)? {
                if seen.insert(related.clone()) {
                    Self::change_mail_in(&tx, &related, action, value)?;
                }
            }
        }
        tx.commit().map_err(err)?;
        if matches!(action, "read" | "star") {
            self.wake.operations.notify();
        }
        self.maybe_checkpoint_wal_throttled(32);
        Ok(())
    }

    pub(crate) fn related_mail_ids(db: &rusqlite::Connection, id: &str) -> Result<Vec<String>> {
        let (account, message_id, server_id): (String, Option<String>, Option<String>) = db
            .prepare_cached(
                "SELECT account_id,json_extract(data,'$.messageId'),
                    COALESCE(NULLIF(json_extract(data,'$.serverMessageId'),''),json_extract(data,'$.messageId'))
                 FROM message_listing WHERE id=?1",
            ).map_err(err)?
            .query_row([id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))).map_err(err)?;
        // Separate UNION branches let SQLite use both expression indexes.
        let mut query = db.prepare_cached(
            "SELECT ?1
             UNION SELECT id FROM message_listing
               WHERE account_id=?2 AND ?3!='' AND json_extract(data,'$.messageId')=?3
             UNION SELECT id FROM message_listing
               WHERE account_id=?2 AND ?4!=''
                 AND COALESCE(NULLIF(json_extract(data,'$.serverMessageId'),''),json_extract(data,'$.messageId'))=?4",
        ).map_err(err)?;
        let ids = query
            .query_map(
                rusqlite::params![id, account, message_id, server_id],
                |row| row.get(0),
            )
            .map_err(err)?;
        ids.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }

    pub(crate) fn change_mail_in(
        db: &rusqlite::Transaction<'_>,
        id: &str,
        action: &str,
        value: &str,
    ) -> Result<()> {
        let mut mail = Self::mail_in(db, id)?;
        if action == "read" && value == "false" && crate::search::is_non_unread_mail(db, &mail.id)?
        {
            return Err("已发送和草稿邮件不能标记为未读".into());
        }
        let local_import:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM message_imports WHERE mail_id=?1) AND NOT EXISTS(SELECT 1 FROM trusted_sources WHERE mail_id=?1 AND active=1)",[&mail.id],|r|r.get(0)).map_err(err)?;
        match action {
            "read" => {
                mail.is_read = value == "true";
                mail.local_read_override = if local_import {
                    Some(mail.is_read)
                } else {
                    None
                };
            }
            "star" => {
                mail.starred = value == "true";
                mail.local_star_override = if local_import {
                    Some(mail.starred)
                } else {
                    None
                };
            }
            "pin" => {
                mail.pinned = value == "true";
                if mail.pinned {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    db.execute(
                        "INSERT OR REPLACE INTO pinned_mails(mail_id, pinned_at) VALUES(?1, ?2)",
                        rusqlite::params![mail.id, now_ms],
                    )
                    .map_err(err)?;
                } else {
                    db.execute("DELETE FROM pinned_mails WHERE mail_id=?1", [&mail.id])
                        .map_err(err)?;
                }
            }
            "trash" => mail.trashed = value == "true",
            "folder" if !value.trim().is_empty() => {
                crate::local_folders::move_mail_in(db, &mail.id, &mail.local_folder, value)?;
                mail.local_folder = value.into();
            }
            _ => return Err("无效动作或空文件夹名称".into()),
        }
        if action != "pin" {
            crate::operations::enqueue(db, &mail, action, value == "true")?;
        }
        let prev_revs = if action == "trash" {
            let conv: i64 = db
                .query_row("SELECT version FROM conversation_revision WHERE id=1", [], |r| r.get(0))
                .unwrap_or(-1);
            let proj: i64 = db
                .query_row("SELECT revision FROM graph_projection WHERE id=1", [], |r| r.get(0))
                .unwrap_or(-2);
            Some((conv, proj))
        } else {
            None
        };
        db.execute(
            "UPDATE messages SET data=?2 WHERE id=?1",
            rusqlite::params![mail.id, serde_json::to_string(&mail).map_err(err)?],
        )
        .map_err(err)?;
        if let Some((prev_conv, prev_proj)) = prev_revs {
            let _ = link_message_live_in(db, &mail);
            let _ = sync_graph_projection_if_was_current(db, prev_conv, prev_proj);
        }
        Ok(())
    }

    /// Rename a local filing label without changing message identity, MIME or
    /// provenance. The replacement must not collide with another local label.
    pub fn rename_local_folder(&self, current: &str, replacement: &str) -> Result<()> {
        let current = crate::local_folders::validated_name(current)?;
        let replacement = crate::local_folders::validated_name(replacement)?;
        if current == replacement {
            return Ok(());
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let catalog_name = crate::local_folders::find(&tx, &current)?;
        if catalog_name.is_none() && !crate::local_folders::has_messages(&tx, &current)? {
            return Err("本地文件夹不存在".into());
        }
        let current_name = catalog_name.unwrap_or_else(|| current.clone());
        if !current_name.eq_ignore_ascii_case(&replacement)
            && crate::local_folders::exists(&tx, &replacement)?
        {
            return Err("已有同名本地文件夹".into());
        }
        let rows = {
            let mut query = tx
                .prepare(
                    "SELECT d.mail_id FROM search_documents d
                     WHERE d.local_folder=?1 COLLATE NOCASE
                        OR EXISTS(SELECT 1 FROM mail_local_folders mf
                                  WHERE mf.mail_id=d.mail_id
                                    AND mf.folder=?1 COLLATE NOCASE)",
                )
                .map_err(err)?;
            let values = query
                .query_map([&current], |r| r.get::<_, String>(0))
                .map_err(err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(err)?;
            values
        };
        for id in rows {
            let mut mail = Self::mail_in(&tx, &id)?;
            tx.execute(
                "DELETE FROM mail_local_folders
                 WHERE mail_id=?1 AND folder=?2 COLLATE NOCASE",
                rusqlite::params![id, current],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO mail_local_folders(mail_id,folder) VALUES(?1,?2)",
                rusqlite::params![id, replacement],
            )
            .map_err(err)?;
            if mail.local_folder.eq_ignore_ascii_case(&current) {
                mail.local_folder = replacement.clone();
            }
            tx.execute(
                "UPDATE messages SET data=?2 WHERE id=?1",
                rusqlite::params![mail.id, serde_json::to_string(&mail).map_err(err)?],
            )
            .map_err(err)?;
        }
        tx.execute(
            "UPDATE local_folders SET name=?2 WHERE name=?1 COLLATE NOCASE",
            rusqlite::params![current, replacement],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }

    pub fn conversation_index(&self, _account: &str) -> Result<Arc<Index>> {
        let mut cached = self.conversation_cache.lock().map_err(err)?;
        let mut db = self.db()?;
        let tx = db.transaction().map_err(err)?;
        let revision: i64 = tx
            .query_row(
                "SELECT version FROM conversation_revision WHERE id=1",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if let Some((version, graph)) = cached.as_ref() {
            if *version == revision {
                return Ok(graph.clone());
            }
        }
        // A read transaction pins both the revision and link metadata to the
        // same snapshot while new messages continue to arrive in WAL mode.
        let links = links_in(&tx)?;
        let graph = Arc::new(index(&links));
        *cached = Some((revision, graph.clone()));
        Ok(graph)
    }
    /// Reading one message reuses the graph materialized for the conversation
    /// list. A stale or missing projection falls back to a single message.
    pub(crate) fn conversation_position(&self, mail: &Mail) -> Result<(String, usize)> {
        let db = self.db()?;
        let position = db
            .query_row(
                "SELECT cm.root,COALESCE(cc.count,1)
                 FROM conversation_members cm
                 LEFT JOIN conversation_counts cc
                   ON cc.root=cm.root AND cc.trashed=cm.trashed
                 WHERE cm.mail_id=?1",
                [&mail.id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, usize>(1)?)),
            )
            .optional()
            .map_err(err)?;
        Ok(position.unwrap_or_else(|| (mail.id.clone(), 1)))
    }

    pub fn conversation(&self, id: &str) -> Result<Vec<Mail>> {
        self.conversation_inner(id, true)
    }

    /// 供前端对话阅读器与已读标记使用：只读 `message_listing`（已剥离大体积 `$.body`），
    /// 820 封长会话的查询与 IPC 体积从数十 MB 压至 ~300 KB，正文按需走 `mail_details_batch`。
    pub fn conversation_listing(&self, id: &str) -> Result<Vec<Mail>> {
        self.conversation_inner(id, false)
    }

    fn conversation_inner(&self, id: &str, include_body: bool) -> Result<Vec<Mail>> {
        let selected = self.mail(id)?;
        let rebuilt = self.ensure_conversation_graph_for(Some(id))?;
        if !rebuilt {
            let _ = self.heal_live_thread_for(&selected);
        }
        let db = self.db()?;
        let group = db
            .query_row(
                "SELECT root FROM conversation_members WHERE mail_id=?1",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(err)?
            .ok_or("这封邮件的服务器来源尚未通过核查，请重新收取真实文件夹后再打开")?;
        let count: usize = db
            .query_row(
                "SELECT COALESCE(count,1)
                 FROM conversation_counts WHERE root=?1 AND trashed=?2",
                rusqlite::params![group, selected.trashed],
                |row| row.get(0),
            )
            .optional()
            .map_err(err)?
            .unwrap_or(1);
        let sql = if include_body {
            "SELECT m.data FROM messages m
             JOIN conversation_members cm ON cm.mail_id=m.id
             WHERE cm.root=?1 AND cm.trashed=?2"
        } else {
            "SELECT m.data FROM message_listing m
             JOIN conversation_members cm ON cm.mail_id=m.id
             WHERE cm.root=?1 AND cm.trashed=?2"
        };
        let mut query = db.prepare(sql).map_err(err)?;
        let mut mails = query
            .query_map(rusqlite::params![group, selected.trashed], |row| {
                row.get::<_, String>(0)
            })
            .map_err(err)?
            .map(|row| serde_json::from_str(&row.map_err(err)?).map_err(err))
            .collect::<Result<Vec<Mail>>>()?;
        mails.sort_by(chronological);
        let mut out: Vec<Mail> = Vec::new();
        let mut positions = HashMap::new();
        for mut mail in mails {
            mail.conversation_id = group.clone();
            mail.conversation_count = count;
            // A server Sent copy and the local SMTP archive can have different
            // bytes but the same Message-ID. Keep both archives; show one turn.
            let identity = if mail.server_message_id.is_empty() {
                &mail.message_id
            } else {
                &mail.server_message_id
            };
            if !identity.is_empty() {
                if let Some(&position) = positions.get(identity) {
                    if mail.id == id {
                        out[position] = mail;
                    }
                    continue;
                }
                positions.insert(identity.clone(), out.len());
            }
            out.push(mail);
        }
        out.sort_by(chronological);
        Ok(out)
    }

    /// 点击会话时若后台正在同步/启动预热跳过全库重算，对目标邮件做一次亚毫秒级增量合并：
    /// 先只读检查是否存在匹配的已有会话根，仅在确实需要合并（如历史遗留孤立单封）时才短锁落库。
    pub(crate) fn heal_live_thread_for(&self, mail: &Mail) -> Result<bool> {
        let needs_heal = {
            let db = self.db()?;
            let current_root: Option<String> = db
                .query_row(
                    "SELECT root FROM conversation_members WHERE mail_id=?1",
                    [&mail.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            let roots = matched_roots_for_mail(&db, mail)?;
            current_root.is_none()
                || roots
                    .iter()
                    .any(|r| Some(r.as_str()) != current_root.as_deref())
        };
        if !needs_heal {
            return Ok(false);
        }
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let merged = link_message_live_in(&tx, mail)?.is_some();
        tx.commit().map_err(err)?;
        if merged {
            self.clear_live_graph_caches();
        }
        Ok(merged)
    }

    /// 列表在启动预热期或全夹同步期间跳过 37 万行全库重算时，对最近 120 封 `count=1`
    /// 且带有 `In-Reply-To`/`References` 的孤立单封做一次按修订号去重的快速自愈，
    /// 让刚收到的回信与旧版遗留的孤立单封在列表首屏即刻显示真实会话数与附件标记。
    pub(crate) fn heal_recent_unlinked_singletons(&self, revision: i64) -> Result<bool> {
        use std::sync::atomic::Ordering;
        if self.healed_graph_revision.load(Ordering::Acquire) == revision {
            return Ok(false);
        }
        let to_heal: Vec<Mail> = {
            let db = self.db()?;
            let mut stmt = db
                .prepare_cached(
                    "SELECT ml.data, cm.root
                     FROM conversation_counts cc
                     JOIN conversation_members cm ON cm.root=cc.root AND cm.trashed=cc.trashed
                     JOIN message_listing ml ON ml.id=cm.mail_id
                     WHERE cc.trashed=0 AND cc.count=1
                     ORDER BY cc.last_instant DESC
                     LIMIT 120",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?;
            let mut candidates = Vec::new();
            for row in rows {
                let (data, current_root) = row.map_err(err)?;
                let Ok(mail) = serde_json::from_str::<Mail>(&data) else {
                    continue;
                };
                if mail.in_reply_to.is_empty() && mail.references.is_empty() {
                    continue;
                }
                let roots = matched_roots_for_mail(&db, &mail)?;
                if roots.iter().any(|r| r != &current_root) {
                    candidates.push(mail);
                }
            }
            candidates
        };
        if !to_heal.is_empty() {
            let mut db = self.db()?;
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(err)?;
            for mail in &to_heal {
                let _ = link_message_live_in(&tx, mail);
            }
            tx.commit().map_err(err)?;
            self.clear_live_graph_caches();
        }
        self.healed_graph_revision.store(revision, Ordering::Release);
        Ok(!to_heal.is_empty())
    }

    fn clear_live_graph_caches(&self) {
        if let Ok(mut c) = self.folder_candidates_cache.lock() {
            c.clear();
        }
        if let Ok(mut c) = self.conv_total_cache.lock() {
            c.clear();
        }
    }
}

fn collect_mail_tokens(mail: &Mail) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in std::iter::once(&mail.message_id)
        .chain(std::iter::once(&mail.server_message_id))
        .chain(&mail.in_reply_to)
        .chain(reference_tokens(&mail.references))
        .filter(|t| !t.is_empty())
    {
        if seen.insert(raw.clone()) {
            out.push(raw.clone());
        }
        let norm = normalize_msg_id_token(raw);
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

fn matched_roots_for_mail(db: &rusqlite::Connection, mail: &Mail) -> Result<Vec<String>> {
    let mut roots = HashSet::new();
    if let Some(current) = db
        .prepare_cached("SELECT root FROM conversation_members WHERE mail_id=?1")
        .map_err(err)?
        .query_row([&mail.id], |r| r.get::<_, String>(0))
        .optional()
        .map_err(err)?
    {
        roots.insert(current);
    }
    let tokens = collect_mail_tokens(mail);
    if tokens.is_empty() {
        let mut sorted: Vec<String> = roots.into_iter().collect();
        sorted.sort();
        return Ok(sorted);
    }
    let mut by_mid = db
        .prepare_cached(
            "SELECT DISTINCT cm.root
             FROM message_listing ml
             JOIN conversation_members cm ON cm.mail_id=ml.id
             WHERE ml.account_id=?1 AND json_extract(ml.data,'$.messageId')=?2",
        )
        .map_err(err)?;
    let mut by_smid = db
        .prepare_cached(
            "SELECT DISTINCT cm.root
             FROM message_listing ml
             JOIN conversation_members cm ON cm.mail_id=ml.id
             WHERE ml.account_id=?1
               AND COALESCE(NULLIF(json_extract(ml.data,'$.serverMessageId'),''),json_extract(ml.data,'$.messageId'))=?2",
        )
        .map_err(err)?;
    for token in &tokens {
        for r in by_mid
            .query_map(rusqlite::params![&mail.account_id, token], |row| {
                row.get::<_, String>(0)
            })
            .map_err(err)?
        {
            roots.insert(r.map_err(err)?);
        }
        for r in by_smid
            .query_map(rusqlite::params![&mail.account_id, token], |row| {
                row.get::<_, String>(0)
            })
            .map_err(err)?
        {
            roots.insert(r.map_err(err)?);
        }
    }
    let mut sorted: Vec<String> = roots.into_iter().collect();
    sorted.sort();
    Ok(sorted)
}

/// 在单封入库或增量修复事务内 O(1) 索引关联现有会话：
/// 1) 尊重 `readable_listing`（隔离目录不进入会话表）；
/// 2) 走 `listing_message_id` / `listing_server_message_id` 索引把新回信并入已有 `root`（含跨碎片合并）；
/// 3) 精确重算该 `root` 的 `conversation_counts` 与 `conversation_folder_index`，保证同步期间列表与阅读区立即可见完整 40 封会话。
pub(crate) fn link_message_live_in(
    tx: &rusqlite::Connection,
    mail: &Mail,
) -> Result<Option<String>> {
    let readable: bool = tx
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM readable_listing WHERE id=?1)")
        .map_err(err)?
        .query_row([&mail.id], |r| r.get(0))
        .map_err(err)?;
    if !readable {
        return Ok(None);
    }
    let doc: Option<(i64, String, String, Option<f64>)> = tx
        .prepare_cached(
            "SELECT trashed,account_id,source_folder,instant FROM search_documents WHERE mail_id=?1",
        )
        .map_err(err)?
        .query_row([&mail.id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()
        .map_err(err)?;
    let Some((trashed, account_id, source_folder, instant)) = doc else {
        return Ok(None);
    };
    let roots = matched_roots_for_mail(tx, mail)?;
    let target_root = roots.first().cloned().unwrap_or_else(|| mail.id.clone());
    tx.prepare_cached(
        "INSERT INTO conversation_members(mail_id,root,trashed,account_id,source_folder,instant)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(mail_id) DO UPDATE SET
           root=excluded.root,
           trashed=excluded.trashed,
           account_id=excluded.account_id,
           source_folder=excluded.source_folder,
           instant=excluded.instant",
    )
    .map_err(err)?
    .execute(rusqlite::params![
        mail.id,
        target_root,
        trashed,
        account_id,
        source_folder,
        instant
    ])
    .map_err(err)?;
    for old_root in &roots {
        if old_root == &target_root {
            continue;
        }
        tx.prepare_cached("UPDATE conversation_members SET root=?1 WHERE root=?2")
            .map_err(err)?
            .execute(rusqlite::params![target_root, old_root])
            .map_err(err)?;
        tx.prepare_cached("DELETE FROM conversation_counts WHERE root=?1")
            .map_err(err)?
            .execute([old_root])
            .map_err(err)?;
        tx.prepare_cached("DELETE FROM conversation_folder_index WHERE root=?1")
            .map_err(err)?
            .execute([old_root])
            .map_err(err)?;
    }
    tx.prepare_cached("DELETE FROM conversation_counts WHERE root=?1")
        .map_err(err)?
        .execute([&target_root])
        .map_err(err)?;
    tx.prepare_cached(
        "INSERT INTO conversation_counts(root,trashed,count,last_instant,source_folder)
         SELECT cm.root,cm.trashed,COUNT(*),MAX(d.instant),
           COALESCE((SELECT d2.source_folder FROM conversation_members cm2
                     JOIN search_documents d2 ON d2.mail_id=cm2.mail_id
                     WHERE cm2.root=cm.root AND cm2.trashed=cm.trashed
                     ORDER BY d2.instant DESC LIMIT 1),'')
         FROM conversation_members cm
         JOIN search_documents d ON d.mail_id=cm.mail_id
         WHERE cm.root=?1
         GROUP BY cm.root,cm.trashed",
    )
    .map_err(err)?
    .execute([&target_root])
    .map_err(err)?;
    tx.prepare_cached("DELETE FROM conversation_folder_index WHERE root=?1")
        .map_err(err)?
        .execute([&target_root])
        .map_err(err)?;
    tx.prepare_cached(
        "INSERT INTO conversation_folder_index(root,account_id,source_folder,last_instant)
         SELECT DISTINCT cm.root,d.account_id,d.source_folder,
           MAX(d.instant) OVER (PARTITION BY cm.root,d.account_id,d.source_folder)
         FROM conversation_members cm
         JOIN search_documents d ON d.mail_id=cm.mail_id
         WHERE cm.root=?1",
    )
    .map_err(err)?
    .execute([&target_root])
    .map_err(err)?;
    Ok(Some(target_root))
}

/// 当增量维护前对话图已与 `conversation_revision` 同步，则在增量更新完成后把
/// `graph_projection.revision` 同步推进到最新修订号，避免大库每次入库后触发全表重建。
pub(crate) fn sync_graph_projection_if_was_current(
    tx: &rusqlite::Connection,
    prev_conv_rev: i64,
    prev_proj_rev: i64,
) -> Result<()> {
    if prev_conv_rev < 0 || prev_conv_rev != prev_proj_rev {
        return Ok(());
    }
    let current_rev: i64 = tx
        .prepare_cached("SELECT version FROM conversation_revision WHERE id=1")
        .map_err(err)?
        .query_row([], |r| r.get(0))
        .map_err(err)?;
    if current_rev != prev_proj_rev {
        tx.prepare_cached("UPDATE graph_projection SET revision=?1 WHERE id=1")
            .map_err(err)?
            .execute([current_rev])
            .map_err(err)?;
    }
    Ok(())
}

/// 增量移除已被删除的邮件在 `conversation_members` 中的记录，并仅重算其所在会话的汇总行。
pub(crate) fn remove_message_live_in(tx: &rusqlite::Connection, mail_id: &str) -> Result<()> {
    let old_root: Option<String> = tx
        .prepare_cached("SELECT root FROM conversation_members WHERE mail_id=?1")
        .map_err(err)?
        .query_row([mail_id], |r| r.get(0))
        .optional()
        .map_err(err)?;
    let Some(root) = old_root else {
        return Ok(());
    };
    tx.prepare_cached("DELETE FROM conversation_members WHERE mail_id=?1")
        .map_err(err)?
        .execute([mail_id])
        .map_err(err)?;
    tx.prepare_cached("DELETE FROM conversation_counts WHERE root=?1")
        .map_err(err)?
        .execute([&root])
        .map_err(err)?;
    tx.prepare_cached(
        "INSERT INTO conversation_counts(root,trashed,count,last_instant,source_folder)
         SELECT cm.root,cm.trashed,COUNT(*),MAX(d.instant),
           COALESCE((SELECT d2.source_folder FROM conversation_members cm2
                     JOIN search_documents d2 ON d2.mail_id=cm2.mail_id
                     WHERE cm2.root=cm.root AND cm2.trashed=cm.trashed
                     ORDER BY d2.instant DESC LIMIT 1),'')
         FROM conversation_members cm
         JOIN search_documents d ON d.mail_id=cm.mail_id
         WHERE cm.root=?1
         GROUP BY cm.root,cm.trashed",
    )
    .map_err(err)?
    .execute([&root])
    .map_err(err)?;
    tx.prepare_cached("DELETE FROM conversation_folder_index WHERE root=?1")
        .map_err(err)?
        .execute([&root])
        .map_err(err)?;
    tx.prepare_cached(
        "INSERT INTO conversation_folder_index(root,account_id,source_folder,last_instant)
         SELECT DISTINCT cm.root,d.account_id,d.source_folder,
           MAX(d.instant) OVER (PARTITION BY cm.root,d.account_id,d.source_folder)
         FROM conversation_members cm
         JOIN search_documents d ON d.mail_id=cm.mail_id
         WHERE cm.root=?1",
    )
    .map_err(err)?
    .execute([&root])
    .map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn link(id: &str, message: &str, refs: &[&str]) -> Link {
        Link {
            id: id.into(),
            account_id: "work".into(),
            message_id: message.into(),
            server_message_id: String::new(),
            in_reply_to: vec![],
            references: refs.iter().map(|s| s.to_string()).collect(),
            trashed: false,
        }
    }
    #[test]
    fn references_join_branches_missing_ancestors_and_duplicates_but_not_accounts() {
        let mut foreign = link("foreign", "<a@local>", &[]);
        foreign.account_id = "personal".into();
        let links = vec![
            link("b", "<b@local>", &["<missing@local>"]),
            link("c", "<c@local>", &["<a@local>", "<missing@local>"]),
            link("a", "<a@local>", &[]),
            link("copy", "<b@local>", &[]),
            link("unrelated", "<other@local>", &[]),
            foreign,
        ];
        let graph = index(&links);
        assert_eq!(graph.roots["b"], graph.roots["c"]);
        assert_eq!(graph.roots["a"], graph.roots["copy"]);
        assert_eq!(graph.counts[&(graph.roots["a"].clone(), false)], 3);
        assert_ne!(graph.roots["a"], graph.roots["foreign"]);
        assert_ne!(graph.roots["a"], graph.roots["unrelated"]);
    }

    #[test]
    fn forty_message_chain_with_missing_immediate_parent_still_links_to_conversation() {
        let mut links = Vec::new();
        let mut refs: Vec<String> = Vec::new();
        for i in 1..=38 {
            let mid = format!("<m{i}@winpax.cn>");
            let ref_slices: Vec<&str> = refs.iter().map(String::as_str).collect();
            let mut item = link(&format!("id-{i:02}"), &mid, &ref_slices);
            if let Some(prev) = refs.last() {
                item.in_reply_to = vec![prev.clone()];
            }
            links.push(item);
            refs.push(mid);
        }
        // 第 39 封缺失（未同步或网关改写），第 40 封 References 含全部 39 个 ID（>3），
        // 且域名大小写混合；必须仍归入原 38 封会话（总计 39 封），绝不拆成孤立单封。
        refs.push("<missing-39@winpax.cn>".into());
        let ref_slices: Vec<&str> = refs.iter().map(String::as_str).collect();
        let mut latest = link("id-40", "<m40@WINPAX.CN>", &ref_slices);
        latest.in_reply_to = vec!["<missing-39@winpax.cn>".into()];
        links.push(latest);

        let graph = index(&links);
        assert_eq!(graph.roots["id-40"], graph.roots["id-01"]);
        assert_eq!(graph.counts[&(graph.roots["id-01"].clone(), false)], 39);
    }

    #[test]
    fn live_ingest_during_sweep_links_reply_and_heals_legacy_singleton() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();

        let mut refs: Vec<String> = Vec::new();
        for i in 1..=10 {
            let mid = format!("<chain-{i}@winpax.cn>");
            let mut raw = format!(
                "From: sender{i}@winpax.cn\r\nTo: me@example.com\r\nSubject: Re: MR2616-SF021\r\nDate: Wed, 23 Dec 2026 16:{i:02}:00 +0800\r\nMessage-ID: {mid}\r\n"
            );
            if let Some(prev) = refs.last() {
                raw.push_str(&format!("In-Reply-To: {prev}\r\n"));
                raw.push_str(&format!("References: {}\r\n", refs.join(" ")));
            }
            raw.push_str(&format!("\r\nBody {i}\r\n"));
            store
                .ingest(&a, "INBOX", &format!("7:{i}"), raw.as_bytes(), false)
                .unwrap();
            refs.push(mid);
        }
        crate::paging::materialize_graph(&store.db().unwrap()).unwrap();

        // 1) 同步活跃期间（sweep_active=true，不触发全库 materialize_graph）新到第 11 封回信，
        //    哪怕中间隔了一封缺失的 <missing-parent@winpax.cn>，也必须立刻并入 11 封会话。
        crate::network::set_sweep_active(true);
        let reply11 = format!(
            "From: jared@winpax.cn\r\nTo: me@example.com\r\nSubject: Re: Re: MR2616-SF021\r\nDate: Wed, 23 Dec 2026 17:14:00 +0800\r\nMessage-ID: <chain-11@winpax.cn>\r\nIn-Reply-To: <missing-parent@winpax.cn>\r\nReferences: {} <missing-parent@winpax.cn>\r\n\r\n发票请查收\r\n",
            refs.join(" ")
        );
        store
            .ingest(&a, "INBOX", "7:11", reply11.as_bytes(), false)
            .unwrap();
        let id11: String = store
            .db()
            .unwrap()
            .query_row(
                "SELECT mail_id FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id='7:11'",
                [&a.id],
                |r| r.get(0),
            )
            .unwrap();
        let conv11 = store.conversation_listing(&id11).unwrap();
        assert_eq!(conv11.len(), 11, "同步期新到回信应立刻并入完整 11 封会话");
        assert_eq!(conv11.last().unwrap().id, id11);

        // 2) 模拟旧版遗留在库里的孤立单封（conversation_members 把它写成 root=mail_id, count=1），
        //    验证列表首屏与点击打开都能亚毫秒级自愈回完整会话。
        {
            let db = store.db().unwrap();
            db.execute(
                "UPDATE conversation_members SET root=mail_id WHERE mail_id=?1",
                [&id11],
            )
            .unwrap();
            db.execute(
                "INSERT OR REPLACE INTO conversation_counts(root,trashed,count,last_instant,source_folder)
                 SELECT mail_id,trashed,1,instant,source_folder FROM search_documents WHERE mail_id=?1",
                [&id11],
            )
            .unwrap();
            store
                .healed_graph_revision
                .store(-1, std::sync::atomic::Ordering::Release);
        }
        let mut q = crate::tests::query();
        q.account_id = a.id.clone();
        q.remote_folder = "INBOX".into();
        let page = store
            .mail_page(&crate::paging::PageRequest {
                query: q,
                cursor: String::new(),
                date_from: String::new(),
                date_before: String::new(),
            })
            .unwrap();
        crate::network::set_sweep_active(false);
        assert_eq!(page.snapshot.messages.len(), 1);
        assert_eq!(page.snapshot.messages[0].id, id11);
        assert_eq!(
            page.snapshot.messages[0].conversation_count, 11,
            "历史遗留孤立单封应在首屏列表自愈并显示真实会话数 11"
        );
        assert_eq!(store.conversation_listing(&id11).unwrap().len(), 11);
    }
}
