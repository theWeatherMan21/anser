//! 列表预览的持久退避账本。
//!
//! 有些邮件服务端确实给不出可读正文（纯图片、日历邀请、只有样式表的 HTML），
//! 旧实现每 40 秒把它们重取一遍、每封写一条日志，纯空转。这里给每封失败过的
//! 邮件记一条 `(账号, 文件夹, 来源)` 的退避记录：失败次数越多，下次重试越晚，
//! 成功后立即删除。`pending_previews` / `pending_recent_previews` /
//! `preview_missing` 都会读取这张表，没到点的邮件连 IMAP 请求都不会发。
//!
//! 全部时间用 UTC 秒级时间戳，SQL 里可以直接比较，不依赖字符串排序。
use crate::models::{err, Result};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};

/// 服务端应答了、但切片里没有可读正文：5 分钟起步，最长 3 天。
const EMPTY_MINUTES: [i64; 6] = [5, 30, 120, 360, 1440, 4320];
/// 服务端没应答 / 连接错误：1 分钟起步，最长 1 天。
const ERROR_MINUTES: [i64; 6] = [1, 5, 15, 60, 240, 1440];

pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS preview_retry(
            account_id TEXT NOT NULL,
            folder TEXT NOT NULL,
            remote_id TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 1,
            next_attempt_at INTEGER NOT NULL,
            last_kind TEXT NOT NULL DEFAULT 'empty',
            updated_at INTEGER NOT NULL,
            PRIMARY KEY(account_id, folder, remote_id)
        );
        CREATE INDEX IF NOT EXISTS preview_retry_due
            ON preview_retry(account_id, next_attempt_at);",
    )
    .map_err(err)
}

/// 第 `attempts` 次失败后到下一次重试的时间。纯函数，夹具直接断言阶梯与封顶。
pub fn next_attempt_at(attempts: u32, kind: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    let ladder = if kind == "error" {
        &ERROR_MINUTES
    } else {
        &EMPTY_MINUTES
    };
    let index = attempts.saturating_sub(1) as usize;
    let minutes = ladder[index.min(ladder.len() - 1)];
    now + Duration::minutes(minutes)
}

pub(crate) fn attempts_in(
    conn: &Connection,
    account: &str,
    folder: &str,
    remote: &str,
) -> Result<u32> {
    conn.query_row(
        "SELECT attempts FROM preview_retry
         WHERE account_id=?1 AND folder=?2 AND remote_id=?3",
        params![account, folder, remote],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .map(|value| value.unwrap_or(0).max(0) as u32)
    .map_err(err)
}

pub(crate) fn next_due_in(
    conn: &Connection,
    account: &str,
    folder: &str,
    remote: &str,
) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT next_attempt_at FROM preview_retry
         WHERE account_id=?1 AND folder=?2 AND remote_id=?3",
        params![account, folder, remote],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .map_err(err)
}

/// 记一次失败；返回累计失败次数。调用方在同一事务里批量写入时直接用它。
pub(crate) fn record_miss_in(
    conn: &Connection,
    account: &str,
    folder: &str,
    remote: &str,
    kind: &str,
    now: DateTime<Utc>,
) -> Result<u32> {
    let attempts = attempts_in(conn, account, folder, remote)? + 1;
    let next = next_attempt_at(attempts, kind, now);
    conn.execute(
        "INSERT INTO preview_retry(account_id,folder,remote_id,attempts,next_attempt_at,last_kind,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(account_id,folder,remote_id) DO UPDATE SET
            attempts=excluded.attempts,
            next_attempt_at=excluded.next_attempt_at,
            last_kind=excluded.last_kind,
            updated_at=excluded.updated_at",
        params![
            account,
            folder,
            remote,
            attempts as i64,
            next.timestamp(),
            kind,
            now.timestamp()
        ],
    )
    .map_err(err)?;
    Ok(attempts)
}

pub(crate) fn clear_in(conn: &Connection, account: &str, folder: &str, remote: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM preview_retry WHERE account_id=?1 AND folder=?2 AND remote_id=?3",
        params![account, folder, remote],
    )
    .map_err(err)?;
    Ok(())
}

/// 现在该不该为这封邮件重取预览：没有记录、或已到重试时间才放行。
pub(crate) fn retry_due_in(
    conn: &Connection,
    account: &str,
    folder: &str,
    remote: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    Ok(next_due_in(conn, account, folder, remote)?.map_or(true, |at| at <= now.timestamp()))
}

impl crate::store::Store {
    /// 夹具与诊断用：返回 (失败次数, 下次重试时间戳)。
    #[cfg(test)]
    pub(crate) fn preview_retry_state(
        &self,
        account: &str,
        folder: &str,
        remote: &str,
    ) -> Result<(u32, Option<i64>)> {
        let db = self.db()?;
        let attempts = attempts_in(&db, account, folder, remote)?;
        Ok((attempts, next_due_in(&db, account, folder, remote)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_schedule_backs_off_and_caps() {
        let now = Utc::now();
        let first = next_attempt_at(1, "empty", now);
        let second = next_attempt_at(2, "empty", now);
        let last = next_attempt_at(99, "empty", now);
        assert_eq!(first - now, Duration::minutes(5));
        assert_eq!(second - now, Duration::minutes(30));
        assert_eq!(last - now, Duration::minutes(4320));
        assert!(first < second && second <= last);
        let error_first = next_attempt_at(1, "error", now);
        assert_eq!(error_first - now, Duration::minutes(1));
    }
}
