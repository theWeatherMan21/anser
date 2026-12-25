use crate::{archive, models::*, store::Store};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Default)]
pub struct SyncSchedule {
    last_sync: Option<i64>,
    last_tick: Option<i64>,
    wake_pending: bool,
}
impl SyncSchedule {
    pub fn due(&mut self, now: i64, interval: i64) -> bool {
        if self
            .last_tick
            .is_some_and(|last| now - last > 45 || now < last)
        {
            self.wake_pending = true;
        }
        self.last_tick = Some(now);
        self.wake_pending || self.last_sync.is_none_or(|last| now - last >= interval)
    }
    pub fn completed(&mut self, now: i64) {
        self.last_sync = Some(now);
        self.last_tick = Some(now);
        self.wake_pending = false;
    }
}

impl Store {
    pub fn interface_language(&self) -> Result<String> {
        let language: Option<String> = self
            .db()?
            .query_row(
                "SELECT data FROM preferences WHERE key='interface-language'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(err)?;
        match language.as_deref() {
            None => Ok(crate::interface_language::default_language().into()),
            Some("zh-CN") => Ok("zh-CN".into()),
            Some("en") => Ok("en".into()),
            _ => Err("Invalid interface language".into()),
        }
    }
    pub fn save_interface_language(&self, language: &str) -> Result<()> {
        if !["zh-CN", "en"].contains(&language) {
            return Err("Invalid interface language".into());
        }
        self.db()?.execute(
            "INSERT INTO preferences(key,data) VALUES('interface-language',?1) ON CONFLICT(key) DO UPDATE SET data=excluded.data",
            [language],
        ).map_err(err)?;
        Ok(())
    }
    #[cfg(test)]
    pub fn unread_total(&self) -> Result<u64> {
        self.unread_total_fast_in(&*self.db()?)
    }
    pub(crate) fn unread_total_if_changed(
        &self,
        previous: Option<i64>,
    ) -> Result<Option<(i64, u64)>> {
        let db = self.db()?;
        let tx = db.unchecked_transaction().map_err(err)?;
        let revision = tx
            .query_row("SELECT version FROM query_revision WHERE id=1", [], |row| {
                row.get(0)
            })
            .map_err(err)?;
        if previous == Some(revision) {
            return Ok(None);
        }
        if let Some(cached) = self.cached_unread_for_revision(revision) {
            return Ok(Some((revision, cached)));
        }
        Ok(Some((revision, self.unread_total_fast_in(&tx)?)))
    }
    pub fn preferences(&self) -> Result<Preferences> {
        Self::preferences_in(&*self.db()?)
    }
    fn preferences_in(db: &rusqlite::Connection) -> Result<Preferences> {
        let data: Option<String> = db
            .query_row("SELECT data FROM preferences WHERE key='sync'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)?;
        data.map(|data| serde_json::from_str(&data).map_err(err))
            .unwrap_or(Ok(Preferences::default()))
    }
    #[cfg(test)]
    pub fn save_preferences(&self, p: &Preferences) -> Result<()> {
        self.update_preferences(|preferences| *preferences = p.clone())
    }
    pub(crate) fn update_preferences<T>(
        &self,
        update: impl FnOnce(&mut Preferences) -> T,
    ) -> Result<T> {
        let (result, cache_changed) = self.write_preferences(|preferences| {
            let before = (
                preferences.reading_cache_days,
                preferences.reading_cache_limit_mb,
            );
            let out = update(preferences);
            let after = (
                preferences.reading_cache_days,
                preferences.reading_cache_limit_mb,
            );
            (out, before != after)
        })?;
        // 只有实际修改阅读缓存上限/保留天数时才清理缓存，修改默认字号/预览行数等
        // 常规设置做到毫秒级落盘。
        if cache_changed {
            if let Err(error) = crate::read_cache::prune(self) {
                let _ = self.log(&format!("阅读缓存设置已保存，但清理未完成：{error}"));
            }
        }
        Ok(result)
    }
    pub(crate) fn set_ai_enabled(&self, enabled: bool) -> Result<bool> {
        self.write_preferences(|preferences| {
            std::mem::replace(&mut preferences.ai_enabled, enabled) != enabled
        })
    }
    pub(crate) fn set_mail_tabs_enabled(&self, enabled: bool) -> Result<()> {
        self.write_preferences(|preferences| preferences.mail_tabs_enabled = enabled)
    }
    fn write_preferences<T>(&self, update: impl FnOnce(&mut Preferences) -> T) -> Result<T> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut p = Self::preferences_in(&tx)?;
        let result = update(&mut p);
        if let Some(proxy) = &p.proxy {
            proxy.validate()?;
        }
        if ![1, 5, 10, 15, 30, 60].contains(&p.sync_interval_minutes) {
            return Err("请选择有效的后台检查间隔".into());
        }
        crate::read_cache::validate_preferences(&p)?;
        tx.execute("INSERT INTO preferences(key,data) VALUES('sync',?1) ON CONFLICT(key) DO UPDATE SET data=excluded.data",[serde_json::to_string(&p).map_err(err)?]).map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }
    pub fn archive_health(&self) -> Result<ArchiveHealth> {
        crate::archive_verification::check_now(self, "deep")
    }
    pub fn ensure_auto_contacts_table(db: &rusqlite::Connection) -> Result<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS auto_contacts(
                email TEXT PRIMARY KEY COLLATE NOCASE,
                name TEXT NOT NULL DEFAULT '',
                last_seen REAL NOT NULL DEFAULT 0,
                message_count INTEGER NOT NULL DEFAULT 1,
                deleted INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS auto_contacts_rank
                ON auto_contacts(deleted, message_count DESC, last_seen DESC);",
        )
        .map_err(err)
    }
    fn clean_auto_contact_name(raw_name: &str, email: &str) -> String {
        let trimmed = raw_name
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '<' | '>'))
            .trim();
        if trimmed.is_empty()
            || trimmed.contains(['\r', '\n'])
            || trimmed.eq_ignore_ascii_case(email.trim())
        {
            return String::new();
        }
        trimmed.chars().take(120).collect()
    }
    fn is_ignored_auto_email(email_lower: &str, own_emails: &std::collections::HashSet<String>) -> bool {
        if own_emails.contains(email_lower) {
            return true;
        }
        let local = email_lower.split('@').next().unwrap_or("");
        matches!(local, "mailer-daemon" | "postmaster")
    }
    pub(crate) fn record_auto_contacts_in_tx(
        tx: &rusqlite::Connection,
        own_email: &str,
        headers: &[&str],
        instant: f64,
    ) -> Result<()> {
        let own_lower = own_email.trim().to_lowercase();
        let mut own_set = std::collections::HashSet::new();
        if !own_lower.is_empty() {
            own_set.insert(own_lower);
        }
        let mut seen: std::collections::HashMap<String, (String, String)> =
            std::collections::HashMap::new();
        for header in headers {
            if header.trim().is_empty() {
                continue;
            }
            for addr in archive::addresses(header).unwrap_or_default() {
                let email = addr.email.trim();
                if email.is_empty() || email.parse::<lettre::Address>().is_err() {
                    continue;
                }
                let key = email.to_lowercase();
                if Self::is_ignored_auto_email(&key, &own_set) {
                    continue;
                }
                let name = Self::clean_auto_contact_name(&addr.name, email);
                let entry = seen
                    .entry(key)
                    .or_insert_with(|| (email.to_string(), String::new()));
                if entry.1.is_empty() && !name.is_empty() {
                    entry.1 = name;
                }
            }
        }
        if seen.is_empty() {
            return Ok(());
        }
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO auto_contacts(email,name,last_seen,message_count,deleted)
                 VALUES(?1,?2,?3,1,0)
                 ON CONFLICT(email) DO UPDATE SET
                   name = CASE
                     WHEN excluded.name != '' AND (auto_contacts.name = '' OR excluded.last_seen >= auto_contacts.last_seen)
                       THEN excluded.name
                     ELSE auto_contacts.name
                   END,
                   last_seen = MAX(auto_contacts.last_seen, excluded.last_seen),
                   message_count = auto_contacts.message_count + 1",
            )
            .map_err(err)?;
        for (email, name) in seen.into_values() {
            let _ = stmt.execute(params![email, name, instant]);
        }
        Ok(())
    }
    /// Scan corresponded messages (`search_documents` sender/recipients) and
    /// populate `auto_contacts` with the best display name and frequency.
    pub fn sync_auto_contacts(&self) -> Result<usize> {
        let own_emails: std::collections::HashSet<String> = self
            .accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.email.trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        // email_lower -> (display_email, best_name, best_name_instant, max_instant, count)
        let mut collected: std::collections::HashMap<String, (String, String, f64, f64, i64)> =
            std::collections::HashMap::new();
        {
            let db = self.db()?;
            Self::ensure_auto_contacts_table(&db)?;
            let mut stmt = db
                .prepare("SELECT sender,recipients,COALESCE(instant,0) FROM search_documents")
                .map_err(err)?;
            let mut rows = stmt.query([]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                let sender: String = row.get(0).map_err(err)?;
                let recipients: String = row.get(1).map_err(err)?;
                let instant: f64 = row.get(2).map_err(err)?;
                let mut msg_seen = std::collections::HashSet::<String>::new();
                for header in [&sender, &recipients] {
                    if header.trim().is_empty() {
                        continue;
                    }
                    for addr in archive::addresses(header).unwrap_or_default() {
                        let email = addr.email.trim();
                        if email.is_empty() || email.parse::<lettre::Address>().is_err() {
                            continue;
                        }
                        let key = email.to_lowercase();
                        if Self::is_ignored_auto_email(&key, &own_emails) {
                            continue;
                        }
                        let name = Self::clean_auto_contact_name(&addr.name, email);
                        let is_first_in_msg = msg_seen.insert(key.clone());
                        let entry = collected.entry(key).or_insert_with(|| {
                            (email.to_string(), String::new(), f64::NEG_INFINITY, instant, 0)
                        });
                        if is_first_in_msg {
                            entry.4 += 1;
                        }
                        if instant > entry.3 {
                            entry.3 = instant;
                        }
                        if !name.is_empty()
                            && (entry.1.is_empty() || instant >= entry.2)
                        {
                            entry.1 = name;
                            entry.2 = instant;
                        }
                    }
                }
            }
        }
        let total = collected.len();
        let mut db = self.db()?;
        Self::ensure_auto_contacts_table(&db)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO auto_contacts(email,name,last_seen,message_count,deleted)
                     VALUES(?1,?2,?3,?4,0)
                     ON CONFLICT(email) DO UPDATE SET
                       name = CASE
                         WHEN excluded.name != '' AND (auto_contacts.name = '' OR excluded.last_seen >= auto_contacts.last_seen)
                           THEN excluded.name
                         ELSE auto_contacts.name
                       END,
                       last_seen = MAX(auto_contacts.last_seen, excluded.last_seen),
                       message_count = MAX(auto_contacts.message_count, excluded.message_count)",
                )
                .map_err(err)?;
            for (email, name, _, last_seen, count) in collected.into_values() {
                stmt.execute(params![email, name, last_seen, count])
                    .map_err(err)?;
            }
        }
        tx.execute(
            "INSERT INTO preferences(key,data) VALUES('auto-contacts-v1','1')
             ON CONFLICT(key) DO UPDATE SET data='1'",
            [],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(total)
    }
    pub fn list_all_contacts(&self) -> Result<Vec<ContactEntry>> {
        if self.setting("auto-contacts-v1")?.as_deref() != Some("1")
            && !self.large_library.load(std::sync::atomic::Ordering::Acquire)
        {
            let _ = self.sync_auto_contacts();
        }
        let own_emails: std::collections::HashSet<String> = self
            .accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.email.trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        let manual = self.contacts()?;
        let mut manual_emails = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(manual.len() + 64);
        for c in manual {
            manual_emails.insert(c.email.trim().to_lowercase());
            out.push(ContactEntry {
                id: c.id,
                name: c.name,
                email: c.email,
                source: "manual".into(),
                message_count: None,
            });
        }
        let db = self.db()?;
        Self::ensure_auto_contacts_table(&db)?;
        let mut query = db
            .prepare(
                "SELECT email,name,message_count
                 FROM auto_contacts
                 WHERE deleted=0
                 ORDER BY message_count DESC, last_seen DESC, email COLLATE NOCASE",
            )
            .map_err(err)?;
        let auto_rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(err)?;
        for row in auto_rows {
            let (email, name, count) = row.map_err(err)?;
            let key = email.trim().to_lowercase();
            if manual_emails.contains(&key) || Self::is_ignored_auto_email(&key, &own_emails) {
                continue;
            }
            out.push(ContactEntry {
                id: format!("auto:{key}"),
                name,
                email,
                source: "auto".into(),
                message_count: Some(count.max(1) as u32),
            });
        }
        Ok(out)
    }
    pub fn delete_contact(&self, id: &str) -> Result<()> {
        let db = self.db()?;
        Self::ensure_auto_contacts_table(&db)?;
        if let Some(email) = id.strip_prefix("auto:") {
            db.execute(
                "UPDATE auto_contacts SET deleted=1 WHERE email=?1 COLLATE NOCASE",
                [email],
            )
            .map_err(err)?;
            return Ok(());
        }
        let existing_email: Option<String> = db
            .query_row("SELECT email FROM contacts WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(err)?;
        db.execute("DELETE FROM contacts WHERE id=?1", [id])
            .map_err(err)?;
        if let Some(email) = existing_email {
            let _ = db.execute(
                "UPDATE auto_contacts SET deleted=1 WHERE email=?1 COLLATE NOCASE",
                [email],
            );
        }
        Ok(())
    }
    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let db = self.db()?;
        let mut query = db
            .prepare("SELECT id,name,email FROM contacts ORDER BY name COLLATE NOCASE,email")
            .map_err(err)?;
        let rows = query
            .query_map([], |r| {
                Ok(Contact {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    email: r.get(2)?,
                })
            })
            .map_err(err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)
    }
    pub fn save_contact(&self, contact: &Contact) -> Result<()> {
        let email = contact.email.trim();
        if email.parse::<lettre::Address>().is_err() || contact.name.contains(['\r', '\n']) {
            return Err("请填写有效的联系人邮箱和姓名".into());
        }
        if contact.id.trim().is_empty() {
            return Err("联系人标识不能为空".into());
        }
        // Promoting an auto-collected contact turns it into a saved manual contact.
        let id = if contact.id.starts_with("auto:") {
            Uuid::new_v4().to_string()
        } else {
            contact.id.clone()
        };
        let db = self.db()?;
        db.execute("INSERT INTO contacts(id,name,email) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name,email=excluded.email",
            params![id, contact.name.trim(), email]).map_err(|e| match e {
                rusqlite::Error::SqliteFailure(ref code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation => "该邮箱已存在于通讯录中".to_string(),
                other => err(other),
            })?;
        let _ = Self::ensure_auto_contacts_table(&db);
        let _ = db.execute(
            "UPDATE auto_contacts SET deleted=0 WHERE email=?1 COLLATE NOCASE",
            [email],
        );
        Ok(())
    }
    pub fn contact_suggestions(&self) -> Result<Vec<Address>> {
        let mut addresses = BTreeMap::<String, (Address, u32)>::new();
        let db = self.db()?;
        let _ = Self::ensure_auto_contacts_table(&db);
        let mut auto_count = 0usize;
        if let Ok(mut query) = db.prepare(
            "SELECT email,name,message_count FROM auto_contacts
             WHERE deleted=0
             ORDER BY message_count DESC, last_seen DESC
             LIMIT 500",
        ) {
            if let Ok(rows) = query.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (email, name, count) = row;
                    if email.parse::<lettre::Address>().is_err() {
                        continue;
                    }
                    auto_count += 1;
                    addresses.insert(
                        email.to_lowercase(),
                        (Address { name, email }, count.clamp(1, u32::MAX as i64 - 1) as u32),
                    );
                }
            }
        }
        if auto_count == 0 {
            let mut query = db
                .prepare("SELECT data FROM message_listing ORDER BY rowid DESC LIMIT 1000")
                .map_err(err)?;
            for row in query
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?
            {
                let mail: Mail = serde_json::from_str(&row.map_err(err)?).map_err(err)?;
                for value in [&mail.sender, &mail.recipients] {
                    for address in archive::addresses(value).unwrap_or_default() {
                        if address.email.parse::<lettre::Address>().is_err() {
                            continue;
                        }
                        let key = address.email.to_lowercase();
                        let entry = addresses.entry(key).or_insert((address, 0));
                        entry.1 += 1;
                    }
                }
            }
        }
        for c in self.contacts()? {
            addresses.insert(
                c.email.to_lowercase(),
                (
                    Address {
                        name: c.name,
                        email: c.email,
                    },
                    u32::MAX,
                ),
            );
        }
        let mut items: Vec<_> = addresses.into_values().collect();
        items.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.email.cmp(&b.0.email)));
        Ok(items.into_iter().take(500).map(|(a, _)| a).collect())
    }
    pub fn outbox(&self) -> Result<Vec<OutboxRecord>> {
        let db = self.db()?;
        let mut query = db.prepare("SELECT id,status,data,error,updated_at,raw_hash,CASE WHEN raw_hash='' THEN raw END,scheduled_at,send_kind FROM outbox ORDER BY julianday(NULLIF(updated_at,'')) DESC, rowid DESC LIMIT 100").map_err(err)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<Vec<u8>>>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                ))
            })
            .map_err(err)?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id,
                status,
                data,
                error,
                updated_at,
                raw_hash,
                legacy_raw,
                scheduled_at,
                send_kind,
            ) = row.map_err(err)?;
            let draft: Compose = serde_json::from_str(&data).map_err(err)?;
            let hash = legacy_raw
                .as_deref()
                .map(archive::digest)
                .unwrap_or(raw_hash);
            let archived_size: Option<Option<u64>> = db
                .prepare_cached(
                    "SELECT NULLIF(d.size,0) FROM messages m
                 LEFT JOIN search_documents d ON d.mail_id=m.id
                 WHERE m.account_id=?1 AND m.hash=?2",
                )
                .map_err(err)?
                .query_row(params![draft.account_id, hash], |row| row.get(0))
                .optional()
                .map_err(err)?;
            let archived = archived_size
                .is_some_and(|size| archive::original_available(&self.root, &db, &hash, size));
            let server_copy = Self::sent_upload_in(&db, &id)?;
            let server_copy_available = crate::remote::account_in(&db, &draft.account_id)
                .is_ok_and(|a| a.enabled && a.protocol == "imap");
            out.push(OutboxRecord {
                id,
                status,
                draft,
                error,
                updated_at,
                archived,
                scheduled_at,
                send_kind,
                server_copy,
                server_copy_available,
            });
        }
        Ok(out)
    }
    pub fn outbox_draft(&self, id: &str, confirm_duplicate: bool) -> Result<Compose> {
        let db = self.db()?;
        let (status, data, raw): (String, String, Vec<u8>) = db
            .query_row(
                "SELECT status,data,raw FROM outbox WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(err)?;
        if status != "failed" && status != "uncertain" && status != "sent" {
            return Err("这条发送记录不能重新发送".into());
        }
        if status == "uncertain" && !confirm_duplicate {
            return Err("请先检查服务端已发送文件夹，并确认仍要准备重发".into());
        }
        self.account(
            &serde_json::from_str::<Compose>(&data)
                .map_err(err)?
                .account_id,
        )?;
        let draft = self.recover_outbox_draft(&data, &raw)?;
        self.save_draft(&draft)?;
        // Preparing a draft never sends it; retain the original protected record.
        Ok(draft)
    }
    pub fn archive_outbox(&self, id: &str) -> Result<()> {
        let (status, data, raw): (String, String, Vec<u8>) = self
            .db()?
            .query_row(
                "SELECT status,data,raw FROM outbox WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(err)?;
        if status != "sent" {
            return Err("仅 SMTP 已确认的邮件可恢复为已发送存档".into());
        }
        let draft: Compose = serde_json::from_str(&data).map_err(err)?;
        let mut account = self.account(&draft.account_id)?;
        // This is an explicit local recovery, independent of received-mail retention.
        account.save_locally = true;
        self.ingest(&account, "Sent", id, &raw, true)?;
        if let Some(upload) = self.sent_upload(id)?.filter(|u| {
            u.status == "completed"
                && !u.server_message_id.is_empty()
                && u.identity == crate::operations::identity(&account)
        }) {
            self.db()?.execute("UPDATE messages SET data=json_set(data,'$.serverMessageId',?3) WHERE id=(SELECT mail_id FROM sources WHERE account_id=?1 AND folder='Sent' AND remote_id=?2)",params![account.id,id,upload.server_message_id]).map_err(err)?;
        }
        self.db()?
            .execute("DELETE FROM drafts WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }

    pub fn bulk_send_presets(&self) -> Result<Vec<BulkSendPreset>> {
        let raw: Option<String> = self
            .db()?
            .query_row(
                "SELECT data FROM preferences WHERE key='bulk-send-presets'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        raw.map(|data| serde_json::from_str(&data).map_err(err))
            .unwrap_or(Ok(Vec::new()))
    }

    pub fn save_bulk_send_presets(&self, presets: &[BulkSendPreset]) -> Result<()> {
        let mut normalized = Vec::with_capacity(presets.len());
        let mut seen_default = false;
        let now = chrono::Utc::now().to_rfc3339();
        for item in presets {
            let id = item.id.trim();
            if id.is_empty() {
                return Err("群发预设 ID 不能为空".into());
            }
            let name = item.name.trim();
            if name.is_empty() {
                return Err("群发预设名称不能为空".into());
            }
            let is_default = item.is_default && !seen_default;
            if is_default {
                seen_default = true;
            }
            normalized.push(BulkSendPreset {
                id: id.into(),
                name: name.into(),
                account_id: item.account_id.trim().into(),
                global_cc: item.global_cc.trim().into(),
                groups: item.groups.clone(),
                is_default,
                updated_at: if item.updated_at.trim().is_empty() {
                    now.clone()
                } else {
                    item.updated_at.clone()
                },
            });
        }
        let encoded = serde_json::to_string(&normalized).map_err(err)?;
        self.db()?
            .execute(
                "INSERT INTO preferences(key,data) VALUES('bulk-send-presets',?1) ON CONFLICT(key) DO UPDATE SET data=excluded.data",
                [encoded],
            )
            .map_err(err)?;
        self.sync_bulk_groups_to_contacts(None, None)?;
        Ok(())
    }

    pub(crate) fn parse_group_member_emails(raw: &str) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for piece in raw.split([',', ';', '，', '；', '\n', '\r', '\t']) {
            let trimmed = piece.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed = archive::addresses(trimmed).unwrap_or_default();
            if !parsed.is_empty() {
                for addr in parsed {
                    let email = addr.email.trim();
                    if email.is_empty() || email.parse::<lettre::Address>().is_err() {
                        continue;
                    }
                    let key = email.to_lowercase();
                    if seen.insert(key) {
                        out.push(email.to_string());
                    }
                }
            } else {
                for token in trimmed.split_whitespace() {
                    let candidate = token
                        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | ',' | ';'));
                    if candidate.contains('@') && candidate.parse::<lettre::Address>().is_ok() {
                        let key = candidate.to_lowercase();
                        if seen.insert(key) {
                            out.push(candidate.to_string());
                        }
                    }
                }
            }
        }
        out
    }

    fn normalize_group_members(members: &[String]) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for item in members {
            for email in Self::parse_group_member_emails(item) {
                let key = email.to_lowercase();
                if seen.insert(key) {
                    out.push(email);
                }
            }
        }
        out
    }

    fn read_contact_groups_raw(&self) -> Result<Option<Vec<ContactGroup>>> {
        let raw: Option<String> = self
            .db()?
            .query_row(
                "SELECT data FROM preferences WHERE key='contact-groups'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        match raw {
            None => Ok(None),
            Some(data) => Ok(Some(serde_json::from_str(&data).map_err(err)?)),
        }
    }

    fn write_contact_groups_raw(&self, groups: &[ContactGroup]) -> Result<()> {
        let encoded = serde_json::to_string(groups).map_err(err)?;
        self.db()?
            .execute(
                "INSERT INTO preferences(key,data) VALUES('contact-groups',?1) ON CONFLICT(key) DO UPDATE SET data=excluded.data",
                [encoded],
            )
            .map_err(err)?;
        Ok(())
    }

    fn record_group_members_in_auto_contacts(&self, groups: &[ContactGroup]) {
        let mut headers = Vec::new();
        for group in groups {
            if !group.members.is_empty() {
                headers.push(group.members.join(", "));
            }
        }
        if headers.is_empty() {
            return;
        }
        let own_lower: std::collections::HashSet<String> = self
            .accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.email.trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        let Ok(mut db) = self.db() else {
            return;
        };
        if Self::ensure_auto_contacts_table(&db).is_err() {
            return;
        }
        let now = chrono::Utc::now().timestamp() as f64;
        let Ok(tx) = db.transaction_with_behavior(TransactionBehavior::Immediate) else {
            return;
        };
        let mut seen = std::collections::HashSet::new();
        let Ok(mut stmt) = tx.prepare_cached(
            "INSERT INTO auto_contacts(email,name,last_seen,message_count,deleted)
             VALUES(?1,'',?2,1,0)
             ON CONFLICT(email) DO NOTHING",
        ) else {
            return;
        };
        for group in groups {
            for email in &group.members {
                let key = email.to_lowercase();
                if own_lower.contains(&key) || !seen.insert(key) {
                    continue;
                }
                let _ = stmt.execute(params![email, now]);
            }
        }
        drop(stmt);
        let _ = tx.commit();
    }

    pub fn list_contact_groups(&self) -> Result<Vec<ContactGroup>> {
        match self.read_contact_groups_raw()? {
            Some(groups) => Ok(groups),
            None => self.sync_bulk_groups_to_contacts(None, None),
        }
    }

    pub fn contact_group_map(&self) -> Result<std::collections::HashMap<String, Vec<String>>> {
        let mut map = std::collections::HashMap::new();
        for group in self.list_contact_groups()? {
            let mut seen = std::collections::HashSet::new();
            let emails: Vec<String> = group
                .members
                .iter()
                .map(|m| m.trim().to_lowercase())
                .filter(|m| !m.is_empty() && seen.insert(m.clone()))
                .collect();
            map.insert(group.id, emails);
        }
        Ok(map)
    }

    pub(crate) fn contact_group_map_for_rules(
        &self,
        configured: &[Rule],
    ) -> Result<crate::rules::ContactGroupMap> {
        if !crate::rules::uses_contact_groups(configured) {
            return Ok(crate::rules::ContactGroupMap::new());
        }
        self.contact_group_map()
    }

    pub fn save_contact_group(&self, group: &ContactGroup) -> Result<ContactGroup> {
        let name = group.name.trim();
        if name.is_empty() {
            return Err("分组名称不能为空".into());
        }
        let members = Self::normalize_group_members(&group.members);
        if members.is_empty() {
            return Err("请至少填写一个有效邮箱地址".into());
        }
        let id = if group.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            group.id.trim().to_string()
        };
        let now = chrono::Utc::now().to_rfc3339();
        let saved = ContactGroup {
            id: id.clone(),
            name: name.to_string(),
            members,
            source: "manual".into(),
            source_preset_id: group.source_preset_id.trim().into(),
            source_preset_name: group.source_preset_name.trim().into(),
            source_group_id: group.source_group_id.trim().into(),
            updated_at: now,
        };
        let mut groups = self.read_contact_groups_raw()?.unwrap_or_default();
        if let Some(pos) = groups.iter().position(|g| g.id == id) {
            groups[pos] = saved.clone();
        } else {
            groups.push(saved.clone());
        }
        self.write_contact_groups_raw(&groups)?;
        self.record_group_members_in_auto_contacts(std::slice::from_ref(&saved));
        Ok(saved)
    }

    pub fn delete_contact_group(&self, id: &str) -> Result<()> {
        let mut groups = self.read_contact_groups_raw()?.unwrap_or_default();
        groups.retain(|g| g.id != id);
        self.write_contact_groups_raw(&groups)?;
        Ok(())
    }

    pub fn sync_bulk_groups_to_contacts(
        &self,
        extra_groups: Option<&[BulkRecipientGroup]>,
        extra_label: Option<&str>,
    ) -> Result<Vec<ContactGroup>> {
        let presets = self.bulk_send_presets()?;
        let existing = self.read_contact_groups_raw()?.unwrap_or_default();
        let now = chrono::Utc::now().to_rfc3339();

        let mut manual_groups: Vec<ContactGroup> = Vec::new();
        let mut manual_ids = std::collections::HashSet::new();
        let mut existing_draft_groups: Vec<ContactGroup> = Vec::new();
        for g in existing {
            if g.source == "manual" {
                manual_ids.insert(g.id.clone());
                manual_groups.push(g);
            } else if g.id.starts_with("bulk:draft:") {
                existing_draft_groups.push(g);
            }
        }

        let mut synced_bulk: Vec<ContactGroup> = Vec::new();
        let mut preset_coverage: Vec<(String, String, Vec<String>)> = Vec::new();
        for preset in &presets {
            let preset_id = preset.id.trim();
            let preset_name = preset.name.trim();
            for (idx, grp) in preset.groups.iter().enumerate() {
                let combined = format!("{}\n{}", grp.to, grp.cc);
                let members = Self::parse_group_member_emails(&combined);
                if members.is_empty() {
                    continue;
                }
                let mut sorted_lower: Vec<String> =
                    members.iter().map(|m| m.to_lowercase()).collect();
                sorted_lower.sort();
                let grp_id = grp.id.trim();
                preset_coverage.push((
                    grp_id.to_string(),
                    preset_name.to_string(),
                    sorted_lower,
                ));
                let id = format!("bulk:{preset_id}:{grp_id}");
                if manual_ids.contains(&id) {
                    continue;
                }
                let name = if !grp.name.trim().is_empty() {
                    grp.name.trim().to_string()
                } else {
                    format!("{preset_name} - 第 {} 组", idx + 1)
                };
                synced_bulk.push(ContactGroup {
                    id,
                    name,
                    members,
                    source: "bulk".into(),
                    source_preset_id: preset_id.to_string(),
                    source_preset_name: preset_name.to_string(),
                    source_group_id: grp_id.to_string(),
                    updated_at: now.clone(),
                });
            }
        }

        if let Some(list) = extra_groups {
            let label = extra_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("群发草稿");
            for (idx, grp) in list.iter().enumerate() {
                let combined = format!("{}\n{}", grp.to, grp.cc);
                let members = Self::parse_group_member_emails(&combined);
                if members.is_empty() {
                    continue;
                }
                let mut sorted_lower: Vec<String> =
                    members.iter().map(|m| m.to_lowercase()).collect();
                sorted_lower.sort();
                let grp_id = grp.id.trim();
                let covered_by_preset = preset_coverage.iter().any(|(pid, pname, pmems)| {
                    pid == grp_id && (pname == label || pmems == &sorted_lower)
                });
                if covered_by_preset {
                    continue;
                }
                let id = format!("bulk:draft:{grp_id}");
                if manual_ids.contains(&id) {
                    continue;
                }
                let name = if !grp.name.trim().is_empty() {
                    grp.name.trim().to_string()
                } else {
                    format!("{label} - 第 {} 组", idx + 1)
                };
                synced_bulk.push(ContactGroup {
                    id,
                    name,
                    members,
                    source: "bulk".into(),
                    source_preset_id: String::new(),
                    source_preset_name: label.to_string(),
                    source_group_id: grp_id.to_string(),
                    updated_at: now.clone(),
                });
            }
        } else {
            for draft in existing_draft_groups {
                if !manual_ids.contains(&draft.id) {
                    synced_bulk.push(draft);
                }
            }
        }

        let mut merged = manual_groups;
        merged.extend(synced_bulk);
        self.write_contact_groups_raw(&merged)?;
        self.record_group_members_in_auto_contacts(&merged);
        Ok(merged)
    }
}

#[cfg(test)]
mod auto_contacts_tests {
    use super::*;
    use crate::tests::{account, raw};

    #[test]
    fn auto_contacts_collects_corresponded_names_skips_own_and_respects_manual_override_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let acc = account();
        store.save_account(&acc).unwrap();

        // Ingest incoming mail with Alice <alice@example.com> and Bob <bob@example.com>
        store.ingest(&acc, "INBOX", "1:1", &raw(), false).unwrap();
        let raw2 = b"From: \"Dominika Kotlowska\" <dominika@terramar.pl>\r\nTo: test@example.com, \"Anna Czapnik\" <a.czapnik@terramar.pl>\r\nCc: mailer-daemon@terramar.pl\r\nSubject: Cargo inquiry\r\nDate: Thu, 24 Dec 2026 10:00:00 +0800\r\nMessage-ID: <auto-contact-2@terramar.pl>\r\n\r\nHello!\r\n";
        store.ingest(&acc, "INBOX", "1:2", raw2, false).unwrap();

        let count = store.sync_auto_contacts().unwrap();
        assert!(count >= 3, "expected at least 3 auto contacts, got {count}");

        let all = store.list_all_contacts().unwrap();
        // Own account email and mailer-daemon must be excluded
        assert!(!all.iter().any(|c| c.email.eq_ignore_ascii_case(&acc.email)));
        assert!(!all.iter().any(|c| c.email.contains("mailer-daemon")));

        let dom = all
            .iter()
            .find(|c| c.email.eq_ignore_ascii_case("dominika@terramar.pl"))
            .expect("Dominika should be auto-collected");
        assert_eq!(dom.name, "Dominika Kotlowska");
        assert_eq!(dom.source, "auto");
        assert!(dom.id.starts_with("auto:"));

        // Promoting auto contact via save_contact overrides it as manual
        store
            .save_contact(&Contact {
                id: dom.id.clone(),
                name: "Dominika VIP".into(),
                email: dom.email.clone(),
            })
            .unwrap();
        let after_promote = store.list_all_contacts().unwrap();
        let promoted: Vec<_> = after_promote
            .iter()
            .filter(|c| c.email.eq_ignore_ascii_case("dominika@terramar.pl"))
            .collect();
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].source, "manual");
        assert_eq!(promoted[0].name, "Dominika VIP");

        // Deleting an auto contact keeps it deleted even after another sync
        let anna = after_promote
            .iter()
            .find(|c| c.email.eq_ignore_ascii_case("a.czapnik@terramar.pl"))
            .expect("Anna should be auto-collected");
        store.delete_contact(&anna.id).unwrap();
        store.sync_auto_contacts().unwrap();
        let after_delete = store.list_all_contacts().unwrap();
        assert!(!after_delete
            .iter()
            .any(|c| c.email.eq_ignore_ascii_case("a.czapnik@terramar.pl")));
    }
}

#[cfg(test)]
mod bulk_preset_tests {
    use super::*;

    #[test]
    fn bulk_send_presets_roundtrip_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();

        assert!(store.bulk_send_presets().unwrap().is_empty());

        let presets = vec![
            BulkSendPreset {
                id: "p1".into(),
                name: "  Europe Agents  ".into(),
                account_id: "acc1".into(),
                global_cc: "ops@example.com".into(),
                groups: vec![BulkRecipientGroup {
                    id: "g1".into(),
                    name: "Poland".into(),
                    to: "a@pl.example, b@pl.example".into(),
                    cc: "mgr@pl.example".into(),
                }],
                is_default: true,
                updated_at: String::new(),
            },
            BulkSendPreset {
                id: "p2".into(),
                name: "Asia Agents".into(),
                account_id: "acc1".into(),
                global_cc: String::new(),
                groups: vec![],
                is_default: true,
                updated_at: "2026-12-25T00:00:00Z".into(),
            },
        ];

        store.save_bulk_send_presets(&presets).unwrap();
        let loaded = store.bulk_send_presets().unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Europe Agents");
        assert!(loaded[0].is_default);
        assert!(!loaded[0].updated_at.is_empty());
        assert!(!loaded[1].is_default, "only one default preset allowed");
        assert_eq!(loaded[0].groups[0].name, "Poland");
        assert_eq!(loaded[0].groups[0].to, "a@pl.example, b@pl.example");

        let err_empty_name = store.save_bulk_send_presets(&[BulkSendPreset {
            id: "p3".into(),
            name: "   ".into(),
            ..Default::default()
        }]);
        assert!(err_empty_name.is_err());

        let err_empty_id = store.save_bulk_send_presets(&[BulkSendPreset {
            id: " ".into(),
            name: "Valid Name".into(),
            ..Default::default()
        }]);
        assert!(err_empty_id.is_err());
    }

    #[test]
    fn bulk_presets_auto_sync_to_contact_groups_and_preserve_manual_edits() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();

        let manual = store
            .save_contact_group(&ContactGroup {
                id: String::new(),
                name: "VIP Clients".into(),
                members: vec!["vip1@example.com, \"VIP Two\" <vip2@example.com>".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(manual.source, "manual");
        assert_eq!(
            manual.members,
            vec!["vip1@example.com", "vip2@example.com"]
        );

        let presets = vec![BulkSendPreset {
            id: "p-eu".into(),
            name: "Europe Agents".into(),
            account_id: "acc1".into(),
            global_cc: "boss@mycompany.com".into(),
            groups: vec![
                BulkRecipientGroup {
                    id: "g-pl".into(),
                    name: "Poland".into(),
                    to: "a@pl.example, b@pl.example".into(),
                    cc: "c@pl.example".into(),
                },
                BulkRecipientGroup {
                    id: "g-de".into(),
                    name: String::new(),
                    to: "de@example.com".into(),
                    cc: String::new(),
                },
            ],
            is_default: true,
            updated_at: String::new(),
        }];
        store.save_bulk_send_presets(&presets).unwrap();

        let groups = store.list_contact_groups().unwrap();
        assert_eq!(groups.len(), 3);
        let poland = groups
            .iter()
            .find(|g| g.id == "bulk:p-eu:g-pl")
            .expect("Poland group should sync automatically");
        assert_eq!(poland.name, "Poland");
        assert_eq!(poland.source, "bulk");
        assert_eq!(poland.source_preset_name, "Europe Agents");
        assert_eq!(
            poland.members,
            vec!["a@pl.example", "b@pl.example", "c@pl.example"]
        );
        // Global CC must NOT be leaked into per-group members
        assert!(!poland.members.iter().any(|m| m == "boss@mycompany.com"));

        let unnamed = groups
            .iter()
            .find(|g| g.id == "bulk:p-eu:g-de")
            .expect("Unnamed group gets default label");
        assert_eq!(unnamed.name, "Europe Agents - 第 2 组");

        // Editing a synced group converts it to manual and protects it from overwrite
        let mut edited = poland.clone();
        edited.name = "Poland VIP".into();
        edited.members.push("extra@pl.example".into());
        store.save_contact_group(&edited).unwrap();

        // Syncing again with extra draft group shouldn't duplicate preset group or overwrite manual
        let extra = vec![
            BulkRecipientGroup {
                id: "g-pl".into(),
                name: "Poland".into(),
                to: "a@pl.example, b@pl.example".into(),
                cc: "c@pl.example".into(),
            },
            BulkRecipientGroup {
                id: "g-draft".into(),
                name: "Ad-hoc Turkey".into(),
                to: "tr@example.com".into(),
                cc: String::new(),
            },
        ];
        let synced = store
            .sync_bulk_groups_to_contacts(Some(&extra), Some("Europe Agents"))
            .unwrap();
        let poland_after = synced.iter().find(|g| g.id == "bulk:p-eu:g-pl").unwrap();
        assert_eq!(poland_after.name, "Poland VIP");
        assert_eq!(poland_after.source, "manual");
        assert!(synced.iter().any(|g| g.id == "bulk:draft:g-draft"));
        assert!(!synced.iter().any(|g| g.id == "bulk:draft:g-pl"));

        // Removing a preset cleans up non-manual preset groups while keeping manual + draft
        store.save_bulk_send_presets(&[]).unwrap();
        let after_clear = store.list_contact_groups().unwrap();
        assert!(after_clear.iter().any(|g| g.id == manual.id));
        assert!(after_clear.iter().any(|g| g.id == "bulk:p-eu:g-pl"));
        assert!(!after_clear.iter().any(|g| g.id == "bulk:p-eu:g-de"));
    }
}
