//! IMAP 协议边界脱敏诊断开关（默认关闭）。
//!
//! 状态只记录 IMAP 库已确认的结果；未确认时记 unknown，不从原始响应造解析器。
//! 命令只记录白名单动词，参数/密码/正文不落盘。每条协议事件显式传入实际
//! `Session::trace_id()`；流层 EOF/I/O/Drop 事件使用创建该 stream 时的同一 ID。
//! EOF 只证明客户端读到流结束，不证明 TCP 哪一端先关。
//!
//! `ANSER_IMAP_TRACE=1` 启用；日志默认 `~/Library/Logs/anser/imap-trace.log`，
//! `ANSER_IMAP_TRACE_LOG` 可覆盖。测试用 `ring_structured()` 读取结构化字段，
//! 不解析日志字符串。
use std::collections::HashMap;
use std::io::{Read, Write};
use imap::extensions::idle::SetReadTimeout;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static INIT_DONE: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static RING: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static LAST_CMD: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
#[cfg(test)]
static TEST_LOCK: Mutex<()> = Mutex::new(());
const RING_MAX: usize = 2048;

#[derive(Debug, Clone)]
pub struct TraceEvent {
    pub conn: u64,
    pub kind: &'static str,
    pub detail: String,
    pub elapsed_ms: Option<u128>,
}
struct Event {
    text: String,
    structured: TraceEvent,
}

fn ensure_init() {
    if INIT_DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    if std::env::var("ANSER_IMAP_TRACE").as_deref() == Ok("1") {
        ENABLED.store(true, Ordering::Relaxed);
    }
}

pub fn enable() {
    ensure_init();
    ENABLED.store(true, Ordering::Relaxed);
}

fn trace_log_path() -> String {
    std::env::var("ANSER_IMAP_TRACE_LOG").unwrap_or_else(|_| {
        format!(
            "{}/Library/Logs/anser/imap-trace.log",
            std::env::var("HOME").unwrap_or_default()
        )
    })
}

fn log_event(conn: u64, kind: &'static str, detail: String, elapsed_ms: Option<u128>) {
    let text = match elapsed_ms {
        Some(ms) => format!("c{conn} {kind} {detail} +{ms}ms"),
        None => format!("c{conn} {kind} {detail}"),
    };
    if let Ok(mut ring) = RING.lock() {
        ring.push(Event {
            text: text.clone(),
            structured: TraceEvent {
                conn,
                kind,
                detail: detail.clone(),
                elapsed_ms,
            },
        });
        let len = ring.len();
        if len > RING_MAX {
            ring.drain(..len - RING_MAX);
        }
    }
    let path = trace_log_path();
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(text.as_bytes());
        let _ = f.write_all(b"\n");
    }
}

pub fn ring_events() -> Vec<String> {
    RING.lock().map(|r| r.iter().map(|e| e.text.clone()).collect()).unwrap_or_default()
}

pub fn ring_structured() -> Vec<TraceEvent> {
    RING.lock().map(|r| r.iter().map(|e| e.structured.clone()).collect()).unwrap_or_default()
}

pub fn clear_ring() {
    if let Ok(mut r) = RING.lock() {
        r.clear();
    }
    if let Ok(mut last) = LAST_CMD.lock() {
        *last = None;
    }
}

#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().expect("trace test lock poisoned")
}

const COMMAND_WHITELIST: [&str; 15] = [
    "LOGIN", "AUTHENTICATE", "CAPABILITY", "NOOP", "LOGOUT", "ID", "IDLE", "STARTTLS",
    "LIST", "EXAMINE", "SELECT", "STATUS", "UID", "SEARCH", "FETCH",
];
const STATUS_WHITELIST: [&str; 4] = ["OK", "NO", "BAD", "BYE"];

/// 返回命令动词白名单（UID FETCH 等可为两词）。只返回内部常量/规范化词。
pub fn classify_command(cmd_line: &str) -> String {
    let words: Vec<&str> = cmd_line.split_whitespace().collect();
    if words.is_empty() {
        return "?".into();
    }
    let idx = if words[0].len() <= 8
        && words[0].chars().all(|c| c.is_ascii_alphanumeric())
        && !COMMAND_WHITELIST.iter().any(|w| words[0].eq_ignore_ascii_case(w))
    {
        1
    } else {
        0
    };
    let Some(w0) = words.get(idx) else { return "?".into() };
    let Some(w) = COMMAND_WHITELIST.iter().find(|c| w0.eq_ignore_ascii_case(c)) else {
        return "?".into();
    };
    if w.eq_ignore_ascii_case("UID") {
        if let Some(w1) = words.get(idx + 1) {
            if matches!(w1.to_ascii_uppercase().as_str(), "FETCH" | "SEARCH" | "STORE" | "COPY") {
                return format!("UID {}", w1.to_ascii_uppercase());
            }
        }
    }
    (*w).into()
}

/// 记录一条完整命令，conn 必须来自当前实际 session.trace_id()。
pub fn record_command(conn: u64, cmd_line: &str) {
    record_command_at(conn, cmd_line, Instant::now());
}

fn record_command_at(conn: u64, cmd_line: &str, now: Instant) {
    if conn == 0 || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut slot) = LAST_CMD.lock() {
        slot.get_or_insert_with(HashMap::new).insert(conn, now);
    }
    log_event(conn, "cmd", classify_command(cmd_line), None);
}

fn elapsed_since(conn: u64, now: Instant) -> Option<u128> {
    LAST_CMD.lock().ok().and_then(|slot| {
        slot.as_ref()
            .and_then(|map| map.get(&conn))
            .map(|then| now.duration_since(*then).as_millis())
    })
}

/// 记录只有 IMAP 库已确认的白名单状态。未知/未确认调用点用 record_unknown。
pub fn record_status(conn: u64, state: &str) {
    record_status_at(conn, state, Instant::now());
}

fn record_status_at(conn: u64, state: &str, now: Instant) {
    if conn == 0 || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let Some(status) = STATUS_WHITELIST.iter().find(|s| state.eq_ignore_ascii_case(*s)) else {
        return;
    };
    log_event(conn, "resp", (*status).into(), elapsed_since(conn, now));
}

pub fn record_unknown(conn: u64) {
    if conn == 0 || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    log_event(conn, "resp", "unknown".into(), elapsed_since(conn, Instant::now()));
}

pub struct TracedStream<T: Read + Write> {
    inner: T,
    id: u64,
    closed: bool,
}

impl<T: Read + Write> TracedStream<T> {
    pub fn new(inner: T) -> Self {
        ensure_init();
        Self {
            inner,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1,
            closed: false,
        }
    }

    pub fn conn_id(&self) -> u64 {
        self.id
    }
}

impl<T: Read + Write> Read for TracedStream<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let result = self.inner.read(buf);
        if ENABLED.load(Ordering::Relaxed) {
            match &result {
                Ok(0) => {
                    log_event(self.id, "read-eof", String::new(), None);
                    self.closed = true;
                }
                Ok(_) => {}
                Err(e) => {
                    log_event(self.id, "read-err", e.kind().to_string(), None);
                    self.closed = true;
                }
            }
        }
        result
    }
}

impl<T: Read + Write> Write for TracedStream<T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let result = self.inner.write(buf);
        if ENABLED.load(Ordering::Relaxed) {
            if let Err(e) = &result {
                log_event(self.id, "write-err", e.kind().to_string(), None);
                self.closed = true;
            }
        }
        result
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl<T: Read + Write> Drop for TracedStream<T> {
    fn drop(&mut self) {
        if ENABLED.load(Ordering::Relaxed) && !self.closed {
            log_event(self.id, "close", "client-drop".into(), None);
        }
    }
}

// 实时收件连接（watch_imap）的流是 TracedStream<ObservedStream<Tls>>：
// 这两条 impl 让它满足 watch_session 的 T: TimedStream 与 IMAP 会话所需的
// SetReadTimeout，全部委托内层，行为与不包 trace 时一致。
impl<T: crate::idle::TimedStream> crate::idle::TimedStream for TracedStream<T> {
    fn read_timeout(&self, timeout: Option<std::time::Duration>) -> std::io::Result<()> {
        self.inner.read_timeout(timeout)
    }
}

impl<T: Read + Write + imap::extensions::idle::SetReadTimeout>
    imap::extensions::idle::SetReadTimeout for TracedStream<T>
{
    fn set_read_timeout(
        &mut self,
        timeout: Option<std::time::Duration>,
    ) -> imap::error::Result<()> {
        self.inner.set_read_timeout(timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn command_and_status_fields_are_redacted_and_validated() {
        let _guard = test_lock();
        enable();
        clear_ring();
        let id = 42;
        record_command(id, "a1 UID FETCH 3:5 (UID FLAGS)");
        record_status(id, "OK");
        record_status(id, "* BYE logging out");
        record_status(id, "not-a-status");
        let events = ring_structured();
        assert_eq!(events[0].conn, id);
        assert_eq!(events[0].detail, "UID FETCH");
        assert_eq!(events[1].conn, id);
        assert_eq!(events[1].detail, "OK");
        assert_eq!(events.len(), 2);
        assert!(!ring_events().join("\n").contains("logging out"));
        assert_eq!(classify_command("a2 LOGIN probe ANSER_SECRET_MARKER"), "LOGIN");
    }

    #[test]
    fn unconfirmed_status_is_unknown_and_redacted() {
        let _guard = test_lock();
        enable();
        clear_ring();
        record_command(7, "a9 UID FETCH 3:5 (UID FLAGS)");
        record_unknown(7);
        let events = ring_structured();
        assert_eq!(events[0].conn, 7);
        assert_eq!(events[0].detail, "UID FETCH");
        assert_eq!(events[1].conn, 7);
        assert_eq!(events[1].detail, "unknown");
    }

    #[test]
    fn per_connection_clock_is_deterministic() {
        let _guard = test_lock();
        enable();
        clear_ring();
        let t0 = Instant::now();
        let t10 = t0 + Duration::from_millis(10);
        let t70 = t0 + Duration::from_millis(70);
        let t90 = t0 + Duration::from_millis(90);
        record_command_at(11, "a1 NOOP", t0);
        record_command_at(22, "a1 NOOP", t10);
        record_status_at(22, "OK", t70);
        record_status_at(11, "OK", t90);
        let events = ring_structured();
        let a = events.iter().find(|e| e.conn == 11 && e.kind == "resp").unwrap();
        let b = events.iter().find(|e| e.conn == 22 && e.kind == "resp").unwrap();
        assert_eq!(a.elapsed_ms, Some(90));
        assert_eq!(b.elapsed_ms, Some(60));
    }

    #[test]
    fn same_thread_two_live_sessions_explicitly_bind_a_b_a_and_eof() {
        let _guard = test_lock();
        enable();
        clear_ring();
        let mut a = TracedStream::new(std::io::Cursor::new(Vec::<u8>::new()));
        let b = TracedStream::new(std::io::Cursor::new(Vec::<u8>::new()));
        let aid = a.conn_id();
        let bid = b.conn_id();
        assert_ne!(aid, bid);
        record_command(aid, "a1 NOOP");
        record_command(bid, "a2 EXAMINE INBOX");
        record_command(aid, "a3 UID FETCH 1 (UID FLAGS)");
        let mut byte = [0u8; 1];
        assert_eq!(a.read(&mut byte).unwrap(), 0);
        let events = ring_structured();
        let cmds: Vec<_> = events.iter().filter(|e| e.kind == "cmd").collect();
        assert_eq!(cmds.len(), 3);
        assert_eq!((cmds[0].conn, cmds[0].detail.as_str()), (aid, "NOOP"));
        assert_eq!((cmds[1].conn, cmds[1].detail.as_str()), (bid, "EXAMINE"));
        assert_eq!((cmds[2].conn, cmds[2].detail.as_str()), (aid, "UID FETCH"));
        let eof = events.iter().find(|e| e.kind == "read-eof").unwrap();
        assert_eq!(eof.conn, aid);
    }

    #[test]
    fn byte_marker_never_enters_trace_events() {
        let _guard = test_lock();
        enable();
        clear_ring();
        record_command(3, "a1 LOGIN user ANSER_SECRET_MARKER_password");
        record_unknown(3);
        let joined = ring_events().join("\n");
        assert!(!joined.contains("ANSER_SECRET_MARKER"));
        assert!(!joined.contains("password"));
    }
}
