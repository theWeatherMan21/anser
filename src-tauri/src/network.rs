use crate::{
    archive,
    auth::{self, Secret},
    idle::{ConnectionControl, MailboxActivity, ObservedStream, ProbeDeadline, TimedStream},
    models::*,
    store::Store,
};
use base64::Engine;
use lettre::{
    message::{
        header::{ContentTransferEncoding, ContentType},
        Attachment, Body, MultiPart, SinglePart,
    },
    transport::smtp::authentication::{Credentials, Mechanism},
    transport::smtp::client::{Tls, TlsParameters},
    Message, SmtpTransport, Transport,
};
use native_tls::{TlsConnector, TlsStream};
use scraper::{Html, Selector};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpStream, ToSocketAddrs},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Mutex},
    time::Duration,
};
fn imap_error(error: imap::error::Error) -> String {
    match error {
        imap::error::Error::Parse(imap::error::ParseError::Unexpected(_)) => {
            "IMAP 服务器返回了与当前命令不匹配的回执，连接已丢弃；请重试，若仍失败请检查代理或服务器兼容性".into()
        }
        other => other.to_string(),
    }
}

/// 收件 TLS 连接器。仅调试构建、且显式置了 ANSER_PROBE_TLS 并连本机地址时，
/// 接受自签证书——无屏取样实例配本地假 IMAP 用，绝不读真实凭据。
/// release 构建（debug_assertions=false）里没有接受自签证书的分支。
fn inbound_tls(host: &str) -> Result<TlsConnector> {
    #[cfg(debug_assertions)]
    {
        let probe = std::env::var("ANSER_PROBE_TLS")
            .is_ok_and(|value| !value.trim().is_empty() && value.trim() != "0");
        if probe && (host == "127.0.0.1" || host == "localhost") {
            return TlsConnector::builder()
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true)
                .build()
                .map_err(|e| format!("初始化收件 TLS 失败：{e}"));
        }
    }
    let _ = host;
    TlsConnector::new().map_err(|e| format!("初始化收件 TLS 失败：{e}"))
}

fn socket(host: &str, port: u16) -> Result<TcpStream> {
    let route = crate::proxy::route(host, port)
        .map_err(|e| format!("建立代理路由失败（{host}:{port}）：{e}"))?;
    let addresses = if let Some(local_port) = route {
        ("127.0.0.1", local_port)
            .to_socket_addrs()
            .map_err(|e| format!("解析本地代理转发地址失败（{host}:{port}）：{e}"))?
    } else {
        (host, port)
            .to_socket_addrs()
            .map_err(|e| format!("解析服务器地址失败（{host}:{port}）：{e}"))?
    };
    let mut last = format!("服务器没有可用地址（{host}:{port}）");
    for address in addresses {
        match TcpStream::connect_timeout(&address, Duration::from_secs(12)) {
            Ok(s) => {
                s.set_read_timeout(Some(Duration::from_secs(45)))
                    .map_err(|e| format!("设置连接读取超时失败（{host}:{port}）：{e}"))?;
                s.set_write_timeout(Some(Duration::from_secs(45)))
                    .map_err(|e| format!("设置连接写入超时失败（{host}:{port}）：{e}"))?;
                return Ok(s);
            }
            Err(e) => {
                last = if route.is_some() {
                    format!("连接本地代理转发失败（{host}:{port}）：{e}")
                } else {
                    format!("连接服务器失败（{host}:{port}）：{e}")
                };
            }
        }
    }
    Err(last)
}
struct Xoauth {
    user: String,
    token: String,
}
impl imap::Authenticator for Xoauth {
    type Response = String;
    fn process(&self, challenge: &[u8]) -> String {
        if challenge.is_empty() {
            format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
        } else {
            String::new()
        }
    }
}
fn prepare_starttls(tcp: TcpStream) -> Result<TcpStream> {
    let mut reader = BufReader::new(tcp);
    fn line(reader: &mut BufReader<TcpStream>) -> Result<String> {
        let mut bytes = Vec::new();
        std::io::Read::take(&mut *reader, 64 * 1024)
            .read_until(b'\n', &mut bytes)
            .map_err(|e| format!("读取 IMAP STARTTLS 响应失败：{e}"))?;
        if bytes.is_empty() || !bytes.ends_with(b"\n") {
            return Err("IMAP STARTTLS 响应中断或超出大小限制".into());
        }
        String::from_utf8(bytes).map_err(|e| format!("解析 IMAP STARTTLS 响应失败：{e}"))
    }
    let greeting = line(&mut reader)?;
    let greeting_fields = greeting.split_whitespace().collect::<Vec<_>>();
    if greeting_fields.first() != Some(&"*")
        || !greeting_fields
            .get(1)
            .is_some_and(|s| s.eq_ignore_ascii_case("OK"))
    {
        return Err("IMAP STARTTLS 服务器问候无效".into());
    }
    reader
        .get_mut()
        .write_all(b"yxTLS STARTTLS\r\n")
        .map_err(|e| format!("发送 IMAP STARTTLS 命令失败：{e}"))?;
    reader
        .get_mut()
        .flush()
        .map_err(|e| format!("刷新 IMAP STARTTLS 命令失败：{e}"))?;
    let mut rejected = String::new();
    for _ in 0..100 {
        let line = line(&mut reader)?;
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.first() == Some(&"yxTLS") {
            if fields
                .get(1)
                .is_some_and(|status| status.eq_ignore_ascii_case("OK"))
            {
                return Ok(reader.into_inner());
            }
            let detail = crate::diagnostics::sanitize_message(&line);
            return Err(format!("服务器拒绝 IMAP STARTTLS 加密升级（{detail}）"));
        }
        if rejected.is_empty()
            && fields.first() == Some(&"*")
            && fields
                .get(1)
                .is_some_and(|s| s.eq_ignore_ascii_case("BAD") || s.eq_ignore_ascii_case("NO"))
        {
            rejected = crate::diagnostics::sanitize_message(&line);
            break;
        }
        if line.to_ascii_uppercase().starts_with("* BYE") {
            rejected = crate::diagnostics::sanitize_message(&line);
            break;
        }
    }
    if rejected.is_empty() {
        Err("IMAP STARTTLS 响应无效".into())
    } else {
        Err(format!("服务器拒绝 IMAP STARTTLS 加密升级（{rejected}）"))
    }
}
fn imap_session_using<T: std::io::Read + Write>(
    a: &Account,
    s: &Secret,
    control: Option<&ConnectionControl>,
    wrap: impl FnOnce(TlsStream<TcpStream>) -> T,
) -> Result<imap::Session<T>> {
    let tcp = socket(&a.incoming_host, a.incoming_port)?;
    if let Some(control) = control {
        control.attach(&tcp)?;
    }
    let tls = inbound_tls(&a.incoming_host)?;
    let starttls = a.incoming_tls == "starttls";
    let tcp = if starttls {
        prepare_starttls(tcp)?
    } else {
        tcp
    };
    let stream = tls.connect(&a.incoming_host, tcp).map_err(|e| {
        format!(
            "收件 TLS 握手失败（{}:{}）：{e}",
            a.incoming_host, a.incoming_port
        )
    })?;
    let mut client = imap::Client::new(wrap(stream));
    if !starttls {
        client.read_greeting().map_err(|e| {
            format!(
                "读取 IMAP 欢迎响应失败（{}:{}）：{e}",
                a.incoming_host, a.incoming_port
            )
        })?;
    }
    let mut session = if a.auth == "oauth" {
        client
            .authenticate(
                "XOAUTH2",
                &Xoauth {
                    user: a.username.clone(),
                    token: s.access_token.clone(),
                },
            )
            .map_err(|(e, _)| format!("IMAP 授权失败：{}", imap_error(e)))
    } else {
        client.login(&a.username, &s.password).map_err(|(e, _)| {
            let exmail = a.provider == "exmail"
                || a.incoming_host.eq_ignore_ascii_case("imap.exmail.qq.com")
                || a.incoming_host.eq_ignore_ascii_case("hwimap.exmail.qq.com");
            let icloud = a.provider == "icloud"
                || a.incoming_host.eq_ignore_ascii_case("imap.mail.me.com");
            if exmail && matches!(e, imap::error::Error::No(_)) {
                format!(
                    "IMAP 登录失败：{e}（请确认已开启 IMAP/SMTP 服务并使用客户端专用密码/授权码；海外企业邮可尝试 hwimap.exmail.qq.com / hwsmtp.exmail.qq.com）"
                )
            } else if icloud && matches!(e, imap::error::Error::No(_)) {
                format!(
                    "IMAP 登录失败：{e}（请确认：① 使用在 account.apple.com 生成的「App 专用密码」而非 Apple 账户登录密码；② 已在 icloud.com 开启「iCloud 邮件」；③ 若 Apple 账户与 @icloud.com 不同，可在高级设置中填写完整 Apple 账户邮箱作为用户名）"
                )
            } else {
                format!("IMAP 登录失败：{}", imap_error(e))
            }
        })
    }?;
    if (a.provider == "netease" || a.provider == "neteaseWork")
        && session
            .capabilities()
            .map_err(|error| format!("查询 IMAP ID 能力失败：{}", imap_error(error)))?
            .iter()
            .any(|cap| matches!(cap, imap_proto::types::Capability::Atom(name) if name.eq_ignore_ascii_case("ID")))
    {
        session
            .run_command_and_check_ok(concat!(
                "ID (\"name\" \"Anser\" \"version\" \"",
                env!("CARGO_PKG_VERSION"),
                "\")"
            ))
            .map_err(|error| {
                format!("网易邮箱 IMAP 客户端识别失败：{}", imap_error(error))
            })?;
    }
    Ok(session)
}

fn imap_session(
    a: &Account,
    s: &Secret,
) -> Result<imap::Session<crate::imap_trace::TracedStream<TlsStream<TcpStream>>>> {
    // 脱敏协议取证（默认关闭，ANSER_IMAP_TRACE=1 才记）：
    // 只记命令类型 / 响应状态 token / 读写时刻 / 关闭原因。
    // Bind this exact Session to its actual stream; event and EOF/Drop IDs now match.
    let mut session = imap_session_using(a, s, None, crate::imap_trace::TracedStream::new)?;
    let trace_id = session.transport_ref().conn_id();
    session.set_trace_id(trace_id);
    Ok(session)
}

// Ask for RFC 6154 attributes only when the server advertises SPECIAL-USE.
// A tagged NO/BAD is synchronized and permits ordinary LIST fallback;
// parse/transport errors must discard the connection instead.
fn discover_remote_folders<T: std::io::Read + Write>(
    account: &str,
    session: &mut imap::Session<T>,
) -> Result<Vec<RemoteFolder>> {
    let special_use = session.capabilities().map_err(err)?.iter().any(|cap| {
        matches!(cap, imap_proto::types::Capability::Atom(name) if name.eq_ignore_ascii_case("SPECIAL-USE"))
    });
    if special_use {
        crate::imap_trace::record_command(session.trace_id(), "LIST \"\" \"*\" RETURN (SPECIAL-USE)");
        match session.run_command_and_read_response("LIST \"\" \"*\" RETURN (SPECIAL-USE)") {
            Ok(response) => {
                crate::imap_trace::record_unknown(session.trace_id());
                let mut remaining = response.as_slice();
                let mut folders = Vec::new();
                while !remaining.is_empty() {
                    let (rest, response) = imap_proto::parse_response(remaining)
                        .map_err(|_| "特殊文件夹响应无法解析".to_string())?;
                    remaining = rest;
                    if let imap_proto::Response::MailboxData(imap_proto::MailboxDatum::List {
                        flags,
                        delimiter,
                        name,
                    }) = response
                    {
                        let mut folder = RemoteFolder {
                            account_id: account.into(),
                            detected_roles: None,
                            sync_error: None,
                            name: name.into(),
                            display_name: crate::remote::display_name(name),
                            delimiter: delimiter.map(str::to_string),
                            selectable: !flags
                                .iter()
                                .any(|flag| flag.eq_ignore_ascii_case("\\Noselect")),
                            roles: crate::remote::folder_roles(
                                name,
                                delimiter,
                                flags.iter().copied(),
                            ),
                        };
                        crate::remote::normalize_folder(&mut folder);
                        folders.push(folder);
                    }
                }
                return Ok(folders);
            }
            Err(imap::error::Error::No(_) | imap::error::Error::Bad(_)) => {}
            Err(e) => return Err(format!("特殊文件夹查询失败：{e}")),
        }
    }
    Ok(session
        .list(None, Some("*"))
        .map_err(err)?
        .iter()
        .map(|name| crate::remote::listed_folder(account, name))
        .collect())
}

#[derive(Debug, PartialEq, Eq)]
pub enum WatchOutcome {
    Stopped,
    Unsupported,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchSignal {
    CatchUp,
    MailboxChanged,
    RefreshChanged,
    Poll,
}
/// The transport of the one IMAP connection an account uses for INBOX.
pub type WatchSession =
    imap::Session<crate::imap_trace::TracedStream<ObservedStream<TlsStream<TcpStream>>>>;

// Read-only directory refresh while idling. The same connection that listens
// also downloads the inbox: desktop clients keep one INBOX session per account,
// and providers that route new-mail notifications to the newest INBOX
// selection (observed with QQ) drop them when a poll or a push handler opens a
// short-lived download session instead.
const WATCH_REFRESH: Duration = Duration::from_secs(60);
// RFC 2177: renew IDLE before servers drop an inactive client.
const WATCH_KEEPALIVE: Duration = Duration::from_secs(29 * 60);
// Longest break between two independent inbox checks.
const WATCH_POLL_FLOOR: Duration = Duration::from_secs(60);
// 补历史期间收件箱轮询要退到很稀：一次目录检查实测 5–27 秒，每分钟跑一次
// 等于把一半时间从补历史手里抢走。补完立刻恢复。
static SWEEP_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_sweep_active(on: bool) {
    SWEEP_ACTIVE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn sweep_active() -> bool {
    SWEEP_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

fn poll_floor() -> Duration {
    if SWEEP_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        Duration::from_secs(600)
    } else {
        WATCH_POLL_FLOOR
    }
}

fn take_changed(activity: &Arc<Mutex<MailboxActivity>>) -> bool {
    activity.lock().is_ok_and(|mut state| state.take_changed())
}
fn refresh_snapshot<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    activity: &Arc<Mutex<MailboxActivity>>,
) -> Result<bool> {
    // A quiet server must not hang the listener on one EXAMINE response.
    let deadline = ProbeDeadline::register(activity, Duration::from_secs(45))?;
    let result = examine_verified(session, "INBOX");
    drop(deadline);
    result.map_err(|e| format!("实时连接补查失败：{e}"))?;
    Ok(take_changed(activity))
}
fn watch_session<T: TimedStream>(
    session: &mut imap::Session<crate::imap_trace::TracedStream<ObservedStream<T>>>,
    activity: &Arc<Mutex<MailboxActivity>>,
    control: &ConnectionControl,
    mut ready: impl FnMut(),
    mut sync: impl FnMut(WatchSignal, &mut imap::Session<crate::imap_trace::TracedStream<ObservedStream<T>>>) -> Result<()>,
    interval: impl Fn() -> Duration,
    refresh: Duration,
) -> Result<WatchOutcome> {
    if !session.capabilities().map_err(|e| match e {
        other => format!("查询 IDLE 能力失败：{other}"),
    })?.iter().any(|cap| matches!(cap, imap_proto::types::Capability::Atom(name) if name.eq_ignore_ascii_case("IDLE"))) {
        return Ok(WatchOutcome::Unsupported);
    }
    examine_verified(session, "INBOX").map_err(|e| format!("打开实时收件箱失败：{e}"))?;
    activity.lock().map_err(err)?.take_changed();
    ready();
    // The catch-up runs on this connection before the first IDLE so the
    // listener never competes with a second INBOX session for notifications.
    let mut pending = Some(WatchSignal::CatchUp);
    let mut next_refresh = std::time::Instant::now() + refresh;
    let mut next_poll = std::time::Instant::now() + interval().max(poll_floor());
    while !control.stopped() {
        if let Some(trigger) = pending.take() {
            sync(trigger, session)?;
            if control.stopped() {
                break;
            }
            // The download left the folder selected with its own snapshot;
            // re-read it so its responses cannot look like new mail.
            if refresh_snapshot(session, activity)? {
                pending = Some(WatchSignal::RefreshChanged);
            }
            next_refresh = std::time::Instant::now() + refresh;
            // A completed download is itself a full inbox check; the next
            // independent poll starts a whole interval later.
            next_poll = std::time::Instant::now() + interval().max(poll_floor());
            continue;
        }
        let now = std::time::Instant::now();
        if now >= next_refresh {
            // A quiet connection may keep stale metadata after NOOP, so the
            // read-only selection itself is refreshed; UIDNEXT also detects
            // arrivals that deletions leave without an EXISTS change.
            if refresh_snapshot(session, activity)? {
                pending = Some(WatchSignal::RefreshChanged);
            }
            next_refresh = std::time::Instant::now() + refresh;
            continue;
        }
        if now >= next_poll {
            next_poll = now + interval().max(poll_floor());
            pending = Some(WatchSignal::Poll);
            continue;
        }
        let deadline = [next_refresh, next_poll, now + WATCH_KEEPALIVE]
            .into_iter()
            .min()
            .unwrap_or(next_refresh);
        let idle = match session.idle() {
            Ok(idle) => idle,
            Err(_) if control.stopped() => break,
            Err(error) => return Err(format!("启动 IDLE 失败：{error}")),
        };
        let outcome = idle.wait_with_timeout(
            deadline
                .saturating_duration_since(std::time::Instant::now())
                .max(Duration::from_millis(1)),
        );
        if control.stopped() {
            break;
        }
        let outcome = outcome.map_err(|e| format!("等待 IDLE 通知失败：{e}"))?;
        // Servers may wake IDLE with status lines that do not change the
        // mailbox; only a tracked EXISTS/EXPUNGE/UID change starts a download.
        if outcome == imap::extensions::idle::WaitOutcome::MailboxChanged && take_changed(activity)
        {
            pending = Some(WatchSignal::MailboxChanged);
        }
    }
    Ok(WatchOutcome::Stopped)
}
pub fn watch_imap(
    a: &Account,
    secret: &Secret,
    control: &ConnectionControl,
    ready: impl FnMut(),
    sync: impl FnMut(WatchSignal, &mut WatchSession) -> Result<()>,
    interval: impl Fn() -> Duration,
) -> Result<WatchOutcome> {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let activity = Arc::new(Mutex::new(MailboxActivity::default()));
        let observed = activity.clone();
        let mut session =
            imap_session_using(a, secret, Some(control), |stream| {
                crate::imap_trace::TracedStream::new(ObservedStream::new(stream, observed))
            })?;
        let trace_id = session.transport_ref().conn_id();
        session.set_trace_id(trace_id);
        watch_session(
            &mut session,
            &activity,
            control,
            ready,
            sync,
            interval,
            WATCH_REFRESH,
        )
    }))
    .unwrap_or_else(|_| Err("服务器实时通知响应不兼容，继续使用定时补查".into()));
    control.clear();
    result
}
pub(crate) const SYNC_STOPPED_BY_ACCOUNT_CHANGE: &str =
    "账号已暂停或连接配置已修改，停止旧收取任务";

fn account_stopped(store: &Store, a: &Account) -> bool {
    store
        .account(&a.id)
        .is_ok_and(|current| !current.enabled || !current.same_connection(a))
}

/// Download the inbox on the connection that owns it. The caller keeps the
/// session listening afterwards, so this never opens a second INBOX session.
pub fn sync_inbox_session<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    control: &Arc<ConnectionControl>,
    updated: impl Fn(),
) -> Result<u32> {
    catch_unwind(AssertUnwindSafe(|| {
        sync_imap_scope_controlled(store, a, session, &updated, Some("INBOX"), Some(control))
    }))
    .unwrap_or_else(|_| Err("邮件协议库处理响应异常；已下载的本地存档已保留".into()))
}
fn smtp_hello_name() -> lettre::transport::smtp::extension::ClientId {
    use lettre::transport::smtp::extension::ClientId;
    ClientId::Domain("localhost".into())
}
fn smtp(a: &Account, s: &Secret) -> Result<SmtpTransport> {
    let route = crate::proxy::route(&a.smtp_host, a.smtp_port).map_err(|e| {
        format!(
            "建立 SMTP 代理路由失败（{}:{}）：{e}",
            a.smtp_host, a.smtp_port
        )
    })?;
    let builder = if let Some(local_port) = route {
        let parameters = TlsParameters::new(a.smtp_host.clone()).map_err(|e| {
            format!(
                "初始化 SMTP TLS 参数失败（{}:{}）：{e}",
                a.smtp_host, a.smtp_port
            )
        })?;
        let tls = if a.smtp_tls == "starttls" {
            Tls::Required(parameters)
        } else {
            Tls::Wrapper(parameters)
        };
        SmtpTransport::builder_dangerous("127.0.0.1")
            .port(local_port)
            .tls(tls)
    } else if a.smtp_tls == "starttls" {
        SmtpTransport::starttls_relay(&a.smtp_host).map_err(|e| {
            format!(
                "初始化 SMTP STARTTLS 连接失败（{}:{}）：{e}",
                a.smtp_host, a.smtp_port
            )
        })?
    } else {
        SmtpTransport::relay(&a.smtp_host).map_err(|e| {
            format!(
                "初始化 SMTP TLS 连接失败（{}:{}）：{e}",
                a.smtp_host, a.smtp_port
            )
        })?
    };
    let user = if a.smtp_username.is_empty() {
        a.username.clone()
    } else {
        a.smtp_username.clone()
    };
    let pass = if a.auth == "oauth" {
        s.access_token.clone()
    } else if s.smtp_password.is_empty() {
        s.password.clone()
    } else {
        s.smtp_password.clone()
    };
    let mut builder = builder
        .hello_name(smtp_hello_name())
        .port(route.unwrap_or(a.smtp_port))
        .timeout(Some(Duration::from_secs(45)))
        .credentials(Credentials::new(user, pass));
    if a.auth == "oauth" {
        builder = builder.authentication(vec![Mechanism::Xoauth2]);
    }
    Ok(builder.build())
}
fn pop_line<T: BufRead>(r: &mut T) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::Read::take(&mut *r, 100 * 1024 * 1024)
        .read_until(b'\n', &mut bytes)
        .map_err(|e| format!("读取 POP3 响应失败：{e}"))?;
    if bytes.is_empty() || !bytes.ends_with(b"\n") {
        return Err("POP3 响应中断或超过大小限制".into());
    }
    Ok(bytes)
}
fn pop_command<T: std::io::Read + Write>(r: &mut BufReader<T>, command: &str) -> Result<()> {
    if command.contains(['\r', '\n']) {
        return Err("无效 POP3 命令".into());
    }
    r.get_mut()
        .write_all(format!("{command}\r\n").as_bytes())
        .map_err(|e| format!("发送 POP3 命令失败：{e}"))?;
    r.get_mut()
        .flush()
        .map_err(|e| format!("刷新 POP3 命令失败：{e}"))?;
    let response = pop_line(r)?;
    if !response.starts_with(b"+OK") {
        let detail: String =
            crate::diagnostics::sanitize_message(&String::from_utf8_lossy(&response))
                .chars()
                .take(240)
                .collect();
        return Err(if detail.is_empty() {
            "POP3 服务器拒绝操作，请检查认证信息与协议开通状态".into()
        } else {
            format!("POP3 服务器拒绝操作（{detail}），请检查认证信息与协议开通状态")
        });
    }
    Ok(())
}
fn pop_multiline<T: BufRead>(r: &mut T) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    loop {
        let mut line = pop_line(r)?;
        if line == b".\r\n" || line == b".\n" {
            break;
        }
        if line.starts_with(b"..") {
            line.remove(0);
        }
        if all.len() + line.len() > 100 * 1024 * 1024 {
            return Err("单封邮件超过当前 100 MB 收取上限".into());
        }
        all.extend(line);
    }
    Ok(all)
}
fn pop_session(a: &Account, s: &Secret) -> Result<BufReader<TlsStream<TcpStream>>> {
    pop_session_using(a, s, None)
}
fn pop_session_using(
    a: &Account,
    s: &Secret,
    control: Option<&ConnectionControl>,
) -> Result<BufReader<TlsStream<TcpStream>>> {
    let tcp = socket(&a.incoming_host, a.incoming_port)?;
    if let Some(control) = control {
        control.attach(&tcp)?;
    }
    let tls = inbound_tls(&a.incoming_host)?;
    let mut r = if a.incoming_tls == "starttls" {
        let mut p = BufReader::new(tcp);
        if !pop_line(&mut p)?.starts_with(b"+OK") {
            return Err("POP3 欢迎响应无效".into());
        }
        pop_command(&mut p, "STLS")?;
        BufReader::new(tls.connect(&a.incoming_host, p.into_inner()).map_err(|e| {
            format!(
                "收件 TLS 握手失败（{}:{}）：{e}",
                a.incoming_host, a.incoming_port
            )
        })?)
    } else {
        let mut p = BufReader::new(tls.connect(&a.incoming_host, tcp).map_err(|e| {
            format!(
                "收件 TLS 握手失败（{}:{}）：{e}",
                a.incoming_host, a.incoming_port
            )
        })?);
        if !pop_line(&mut p)?.starts_with(b"+OK") {
            return Err("POP3 欢迎响应无效".into());
        }
        p
    };
    if a.auth == "oauth" {
        use base64::Engine;
        let token = base64::engine::general_purpose::STANDARD.encode(format!(
            "user={}\x01auth=Bearer {}\x01\x01",
            a.username, s.access_token
        ));
        pop_command(&mut r, &format!("AUTH XOAUTH2 {token}"))?;
    } else {
        pop_command(&mut r, &format!("USER {}", a.username))?;
        pop_command(&mut r, &format!("PASS {}", s.password))?;
    }
    Ok(r)
}
pub fn test_with_progress(a: &Account, s: &Secret, progress: &impl Fn(&str)) -> Result<()> {
    a.validate()?;
    progress("incoming");
    if a.protocol == "imap" {
        let session = imap_session(a, s)?;
        best_effort_imap_logout(session);
    } else {
        let mut pop = pop_session(a, s)?;
        pop_command(&mut pop, "QUIT").map_err(|e| {
            format!(
                "POP3 登录成功，但退出测试连接失败（{}:{}）：{e}",
                a.incoming_host, a.incoming_port
            )
        })?;
    }
    progress("smtp");
    if !smtp(a, s)
        .map_err(|e| format!("收件成功，但{e}"))?
        .test_connection()
        .map_err(|e| {
            format!(
                "收件成功，但 SMTP 连接失败（{}:{}）：{e}",
                a.smtp_host, a.smtp_port
            )
        })?
    {
        return Err("SMTP 未通过连接测试".into());
    }
    Ok(())
}

fn best_effort_imap_logout<T: std::io::Read + Write>(mut session: imap::Session<T>) {
    // Some servers, including iCloud, close after an untagged BYE without
    // sending the tagged LOGOUT completion. Authentication has already
    // succeeded, so logout transport or parse errors must not negate it.
    let _ = catch_unwind(AssertUnwindSafe(|| session.logout()));
}
// A tagged OK alone is not a successful mailbox selection. Some servers
// acknowledge a hierarchy container without the required EXISTS response; the
// library otherwise returns a default Mailbox and subsequent commands can read
// the previously selected directory. Keep presence distinct from EXISTS 0.
const INCONSISTENT_SELECTION: &str =
    "服务器报告该文件夹为空，但又返回邮件 UID，目录响应相互矛盾；已停止读取，原来源与本地存档保留";
const EMPTY_SEARCH_WITH_MESSAGES: &str =
    "服务器报告该文件夹有邮件，但 UID SEARCH 未返回任何 UID，目录响应相互矛盾；已停止读取，原来源与本地存档保留";
const UNVERIFIED_EMPTY_SELECTION: &str =
    "目录先前响应异常，本次空目录响应仍缺少 UIDVALIDITY，无法核对旧来源；继续隔离并保留本地存档";
fn unreliable_selection(e: &str) -> bool {
    matches!(
        e,
        MISSING_SELECTION
            | INCONSISTENT_SELECTION
            | EMPTY_SEARCH_WITH_MESSAGES
            | UNVERIFIED_EMPTY_SELECTION
    )
}
const MISSING_SELECTION: &str =
    "服务器未返回该文件夹的邮件数量，无法确认目录已打开；已停止读取，原来源与本地存档保留";
pub(crate) fn examine_verified<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
) -> Result<imap::types::Mailbox> {
    examine_verified_with_modseq(session, folder).map(|(mailbox, _)| mailbox)
}

pub(crate) fn examine_verified_with_modseq<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
) -> Result<(imap::types::Mailbox, Option<u64>)> {
    use imap_proto::{MailboxDatum, Response, ResponseCode};
    if folder.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Err("文件夹名称无效".into());
    }
    let quoted = folder.replace('\\', "\\\\").replace('"', "\\\"");
    crate::imap_trace::record_command(session.trace_id(), &format!("EXAMINE \"{quoted}\""));
    let response = session
        .run_command_and_read_response(format!("EXAMINE \"{quoted}\""))
        .map_err(err)?;
    crate::imap_trace::record_unknown(session.trace_id());
    let mut remaining = response.as_slice();
    let mut mailbox = imap::types::Mailbox::default();
    let mut highest_modseq: Option<u64> = None;
    let mut exists = false;
    while !remaining.is_empty() {
        let (rest, parsed) = imap_proto::parse_response(remaining)
            .map_err(|_| "打开文件夹的响应无效或未完整传输".to_string())?;
        remaining = rest;
        match parsed {
            Response::MailboxData(MailboxDatum::Exists(n)) => {
                mailbox.exists = n;
                exists = true;
            }
            Response::MailboxData(MailboxDatum::Recent(n)) => mailbox.recent = n,
            Response::MailboxData(MailboxDatum::Flags(flags)) => mailbox.flags.extend(
                flags
                    .into_iter()
                    .map(String::from)
                    .map(imap::types::Flag::from),
            ),
            Response::Data {
                code: Some(code), ..
            } => match code {
                ResponseCode::UidValidity(v) => mailbox.uid_validity = Some(v),
                ResponseCode::UidNext(v) => mailbox.uid_next = Some(v),
                ResponseCode::Unseen(v) => mailbox.unseen = Some(v),
                ResponseCode::HighestModSeq(v) if v > 0 => highest_modseq = Some(v),
                ResponseCode::PermanentFlags(flags) => mailbox.permanent_flags.extend(
                    flags
                        .into_iter()
                        .map(String::from)
                        .map(imap::types::Flag::from),
                ),
                _ => {}
            },
            _ => {}
        }
    }
    if !exists {
        return Err(MISSING_SELECTION.into());
    }
    Ok((mailbox, highest_modseq))
}

fn mailbox_uid_validity<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
    mailbox: &imap::types::Mailbox,
) -> Result<Option<u32>> {
    if let Some(validity) = mailbox.uid_validity.filter(|v| *v != 0) {
        return Ok(Some(validity));
    }

    // imap 2.4 sends STATUS attributes to unsolicited_responses instead of
    // filling the returned Mailbox. Discard older events before this query.
    for _ in session.unsolicited_responses.try_iter() {}
    crate::imap_trace::record_command(session.trace_id(), &format!("STATUS \"{folder}\" (UIDVALIDITY)"));
    let status = match session.status(folder, "(UIDVALIDITY)") {
        Ok(status) => {
            crate::imap_trace::record_status(session.trace_id(), "OK");
            status
        }
        // Some servers omit or do not implement this item. Re-fetch content
        // rather than trusting a made-up UID namespace across sessions.
        Err(imap::error::Error::No(_)) | Err(imap::error::Error::Bad(_)) => {
            imap::types::Mailbox::default()
        }
        Err(imap::error::Error::Parse(imap::error::ParseError::Invalid(data))) => {
            let diagnostic: String = String::from_utf8_lossy(&data).chars().take(256).collect();
            return Err(format!("查询 UIDVALIDITY 响应无法解析：{diagnostic:?}"));
        }
        Err(e) => return Err(format!("查询 UIDVALIDITY 失败：{e}")),
    };
    let mut validity = status.uid_validity.filter(|v| *v != 0);
    for response in session.unsolicited_responses.try_iter() {
        if let imap::types::UnsolicitedResponse::Status {
            mailbox,
            attributes,
        } = response
        {
            if mailbox != folder
                && !(mailbox.eq_ignore_ascii_case("INBOX") && folder.eq_ignore_ascii_case("INBOX"))
            {
                continue;
            }
            for attribute in attributes {
                if let imap::types::StatusAttribute::UidValidity(v) = attribute {
                    validity = (v != 0).then_some(v);
                }
            }
        }
    }
    // Some servers clear the selected mailbox when STATUS is issued for it.
    // Restore read-only selection before SEARCH/FETCH. Never use CLOSE (which
    // can expunge messages), and reject a namespace rollover between queries.
    let reopened =
        examine_verified(session, folder).map_err(|e| format!("重新打开文件夹失败：{e}"))?;
    if let Some(current) = reopened.uid_validity.filter(|v| *v != 0) {
        if validity.is_some_and(|previous| previous != current) {
            return Err("文件夹在查询期间已重建，请重新收取".into());
        }
        validity = Some(current);
    }
    Ok(validity)
}

fn response_outline(data: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() && out.len() < 600 {
        match data[i] {
            b'"' => {
                i += 1;
                let start = i;
                let mut escaped = false;
                while i < data.len() {
                    if data[i] == b'\\' {
                        escaped = true;
                        i = (i + 2).min(data.len());
                    } else if data[i] == b'"' {
                        break;
                    } else {
                        i += 1;
                    }
                }
                let value = &data[start..i];
                let text = std::str::from_utf8(value);
                // Only fixed MIME grammar tokens can be shown. Parameters,
                // names, IDs, boundaries and dates remain redacted.
                const MIME_TOKENS: &[&str] = &[
                    "TEXT",
                    "PLAIN",
                    "HTML",
                    "APPLICATION",
                    "OCTET-STREAM",
                    "IMAGE",
                    "JPEG",
                    "PNG",
                    "GIF",
                    "MESSAGE",
                    "RFC822",
                    "MULTIPART",
                    "MIXED",
                    "ALTERNATIVE",
                    "RELATED",
                    "INLINE",
                    "ATTACHMENT",
                    "7BIT",
                    "8BIT",
                    "BINARY",
                    "BASE64",
                    "QUOTED-PRINTABLE",
                    "CHARSET",
                    "BOUNDARY",
                    "NAME",
                    "FILENAME",
                ];
                if !escaped
                    && text.is_ok_and(|s| MIME_TOKENS.contains(&s.to_ascii_uppercase().as_str()))
                {
                    out.push('"');
                    out.push_str(text.unwrap());
                    out.push('"');
                } else if text.is_err() {
                    out.push_str(&format!("\"<non-utf8:{} bytes>\"", value.len()));
                } else {
                    out.push_str("\"…\"");
                }
                if i < data.len() {
                    i += 1;
                }
            }
            b'{' => {
                if let Some(end) = data[i..].iter().position(|&b| b == b'}') {
                    let length = std::str::from_utf8(&data[i + 1..i + end])
                        .ok()
                        .and_then(|n| n.parse::<usize>().ok());
                    if let Some(length) = length {
                        let start = i + end + 1;
                        if data.get(start..start + 2) == Some(b"\r\n") {
                            out.push_str(&format!("{{{length}}}<literal>"));
                            i = (start + 2).saturating_add(length).min(data.len());
                            continue;
                        }
                    }
                }
                out.push('{');
                i += 1;
            }
            b'\r' | b'\n' => {
                out.push(' ');
                i += 1;
            }
            b if b.is_ascii_digit() || b.is_ascii_whitespace() || b"*()[]\\{}".contains(&b) => {
                out.push(b as char);
                i += 1;
            }
            _ => {
                let start = i;
                while i < data.len()
                    && (data[i].is_ascii_alphanumeric() || b"._-/".contains(&data[i]))
                {
                    i += 1;
                }
                if start == i {
                    i += 1;
                    out.push('?');
                    continue;
                }
                let atom = String::from_utf8_lossy(&data[start..i]);
                if [
                    "FETCH",
                    "UID",
                    "FLAGS",
                    "INTERNALDATE",
                    "RFC822.SIZE",
                    "BODYSTRUCTURE",
                    "BODY",
                    "HEADER",
                    "NIL",
                    "SEEN",
                    "ANSWERED",
                    "FLAGGED",
                    "DELETED",
                    "DRAFT",
                    "RECENT",
                ]
                .contains(&atom.to_ascii_uppercase().as_str())
                {
                    out.push_str(&atom);
                } else {
                    out.push_str("<atom>");
                }
            }
        }
    }
    out
}

struct ParsedFullFetch<'a> {
    raw: &'a [u8],
    size: Option<u32>,
    read: bool,
    star: bool,
    has_flags: bool,
    server_date: Option<String>,
}

/// 单遍解析批量 `UID FETCH ... (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])` 响应。
fn parse_full_fetch_multi(response: &[u8]) -> Result<std::collections::HashMap<u32, ParsedFullFetch<'_>>> {
    use imap_proto::{AttributeValue, Response};
    let mut remaining = response;
    let mut out = std::collections::HashMap::new();
    while !remaining.is_empty() {
        let (rest, parsed) = imap_proto::parse_response(remaining)
            .map_err(|_| "服务器邮件响应无效或未完整传输".to_string())?;
        remaining = rest;
        if let Response::Fetch(_, attributes) = parsed {
            let mut uid = None;
            let mut body = None;
            let mut size = None;
            let mut read = false;
            let mut star = false;
            let mut has_flags = false;
            let mut server_date = None;
            for attribute in attributes {
                match attribute {
                    AttributeValue::Uid(v) if v > 0 => uid = Some(v),
                    AttributeValue::BodySection {
                        section: None,
                        index: Some(_),
                        ..
                    } => {
                        return Err("服务器仅返回了部分邮件，未标记为完整保存".into());
                    }
                    AttributeValue::BodySection {
                        section: None,
                        index: None,
                        data: Some(raw),
                    }
                    | AttributeValue::Rfc822(Some(raw)) => body = Some(raw),
                    AttributeValue::Rfc822Size(v) => size = Some(v),
                    AttributeValue::Flags(flags) => {
                        has_flags = true;
                        read = flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen"));
                        star = flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged"));
                    }
                    AttributeValue::InternalDate(date) => {
                        if let Ok(dt) =
                            chrono::DateTime::parse_from_str(date, "%d-%b-%Y %H:%M:%S %z")
                        {
                            server_date = Some(dt.to_rfc3339());
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(uid), Some(raw)) = (uid, body) {
                out.insert(
                    uid,
                    ParsedFullFetch {
                        raw,
                        size,
                        read,
                        star,
                        has_flags,
                        server_date,
                    },
                );
            }
        }
    }
    Ok(out)
}

/// 将 UID 列表压缩为 RFC 3501 区间格式（如 `1:500,502:1000`），避免把数千个
/// 逗号分隔 UID 塞进命令行触发长度上限，单个 UID 仍输出原样（如 `12`）。
pub(crate) fn format_uid_ranges(uids: &[u32]) -> String {
    if uids.is_empty() {
        return String::new();
    }
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut out = String::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];
    for &uid in &sorted[1..] {
        if uid == prev.saturating_add(1) {
            prev = uid;
        } else {
            if !out.is_empty() {
                out.push(',');
            }
            if start == prev {
                out.push_str(&start.to_string());
            } else {
                out.push_str(&format!("{start}:{prev}"));
            }
            start = uid;
            prev = uid;
        }
    }
    if !out.is_empty() {
        out.push(',');
    }
    if start == prev {
        out.push_str(&start.to_string());
    } else {
        out.push_str(&format!("{start}:{prev}"));
    }
    out
}

/// 按「单批 UID 上限 + 命令字节上限」打包压缩区间批次，供 FLAGS / INTERNALDATE 回读使用。
pub(crate) fn pack_uid_chunks(
    uids: &[u32],
    max_uids: usize,
    max_bytes: usize,
) -> Vec<(String, std::collections::HashSet<u32>)> {
    if uids.is_empty() {
        return Vec::new();
    }
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];
    for &uid in &sorted[1..] {
        if uid == prev.saturating_add(1) {
            prev = uid;
        } else {
            runs.push((start, prev));
            start = uid;
            prev = uid;
        }
    }
    runs.push((start, prev));

    let mut chunks = Vec::new();
    let mut cur_cmd = String::new();
    let mut cur_set = std::collections::HashSet::new();
    for (mut r_start, r_end) in runs {
        while r_start <= r_end {
            let remaining_cap = max_uids.saturating_sub(cur_set.len());
            if remaining_cap == 0 {
                chunks.push((std::mem::take(&mut cur_cmd), std::mem::take(&mut cur_set)));
                continue;
            }
            let take_end = r_start
                .saturating_add((remaining_cap - 1) as u32)
                .min(r_end);
            let token = if r_start == take_end {
                r_start.to_string()
            } else {
                format!("{r_start}:{take_end}")
            };
            let extra = if cur_cmd.is_empty() { 0 } else { 1 } + token.len();
            if !cur_cmd.is_empty() && cur_cmd.len() + extra > max_bytes {
                chunks.push((std::mem::take(&mut cur_cmd), std::mem::take(&mut cur_set)));
                continue;
            }
            if !cur_cmd.is_empty() {
                cur_cmd.push(',');
            }
            cur_cmd.push_str(&token);
            for u in r_start..=take_end {
                cur_set.insert(u);
            }
            if take_end == u32::MAX {
                break;
            }
            r_start = take_end + 1;
        }
    }
    if !cur_set.is_empty() {
        chunks.push((cur_cmd, cur_set));
    }
    chunks
}

fn parse_full_fetch(response: &[u8], uid: u32) -> Result<(&[u8], Option<u32>, bool)> {
    use imap_proto::{AttributeValue, Response};
    let mut remaining = response;
    let mut body = None;
    let mut size = None;
    let mut read = false;
    while !remaining.is_empty() {
        let (rest, response) = imap_proto::parse_response(remaining)
            .map_err(|_| "服务器邮件响应无效或未完整传输".to_string())?;
        remaining = rest;
        if let Response::Fetch(_, attributes) = response {
            if !attributes
                .iter()
                .any(|a| matches!(a, AttributeValue::Uid(v) if *v == uid))
            {
                continue;
            }
            for attribute in attributes {
                match attribute {
                    AttributeValue::BodySection {
                        section: None,
                        index: Some(_),
                        ..
                    } => {
                        return Err("服务器仅返回了部分邮件，未标记为完整保存".into());
                    }
                    AttributeValue::BodySection {
                        section: None,
                        index: None,
                        data: Some(raw),
                    }
                    | AttributeValue::Rfc822(Some(raw)) => body = Some(raw),
                    AttributeValue::Rfc822Size(v) => size = Some(v),
                    AttributeValue::Flags(flags) => read = flags.contains(&"\\Seen"),
                    _ => {}
                }
            }
        }
    }
    // The parser consumes precisely the literal's {N} bytes. This is the
    // transport completeness check; RFC822.SIZE is separate server metadata.
    Ok((body.ok_or("服务器未返回完整邮件内容")?, size, read))
}

// UID and FLAGS must occur together in the same FETCH. Missing FLAGS is not
// evidence that either flag was cleared; unsolicited/out-of-set rows are ignored
// by the caller, and malformed responses are rejected before any store update.
fn remote_flags(response: &[u8]) -> Result<Vec<(u32, bool, bool)>> {
    use imap_proto::{AttributeValue, Response};
    let mut remaining = response;
    let mut rows = Vec::new();
    while !remaining.is_empty() {
        let (rest, parsed) = imap_proto::parse_response(remaining)
            .map_err(|_| "服务器标记响应无效或未完整传输".to_string())?;
        remaining = rest;
        if let Response::Fetch(_, attributes) = parsed {
            let uid = attributes.iter().find_map(|a| match a {
                AttributeValue::Uid(v) if *v > 0 => Some(*v),
                _ => None,
            });
            let flags = attributes.iter().find_map(|a| match a {
                AttributeValue::Flags(v) => Some(v),
                _ => None,
            });
            if let (Some(uid), Some(flags)) = (uid, flags) {
                rows.push((
                    uid,
                    flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen")),
                    flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged")),
                ));
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
fn sync_imap<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
) -> Result<u32> {
    sync_imap_with_updates(store, a, session, &|| {})
}
#[cfg(test)]
fn sync_imap_with_updates<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
) -> Result<u32> {
    sync_imap_scope(store, a, session, updated, None)
}
#[cfg(test)]
pub(crate) fn sync_imap_scope<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
) -> Result<u32> {
    sync_with_same_round_reconnect(store, a, session, updated, only, None, || {
        Err("夹具未提供重连闭包".into())
    })
}
pub(crate) type ParallelWorkerFactory<'a, T> =
    &'a (dyn Fn(&Arc<ConnectionControl>) -> Result<imap::Session<T>> + Sync);

/// 同轮有限重连：传输中断后不再弃轮，重建会话并重扫全部文件夹补齐断点——
/// 已收文件夹按 sources 幂等跳过，不会重复下载；重连前清游标，保证断点
/// 文件夹一定在重扫范围内；额度（3 次）用尽必须显式报「本轮收取未完成」，
/// 绝不静默当成功。全量 sweep（sync_inner）与夹具实测共用此入口。
#[allow(dead_code)]
pub(crate) fn sync_with_same_round_reconnect<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
    mut reconnect: impl FnMut() -> Result<imap::Session<T>>,
) -> Result<u32> {
    const SAME_ROUND_RECONNECTS: usize = 3;
    let mut reconnects = 0usize;
    let mut count = 0u32;
    let cursor_key = format!("sync-cursor:{}", a.id);
    loop {
        let attempt = sync_imap_scope_controlled_accumulated(
            store, a, session, updated, only, control, &mut count,
        );
        match attempt {
            Ok(()) => return Ok(count),
            Err(reason)
                if is_transport_failure(&reason)
                    && reconnects < SAME_ROUND_RECONNECTS
                    && !sync_cancelled()
                    && !account_stopped(store, a) =>
            {
                reconnects += 1;
                // 清游标：重连轮从清单头整轮重扫，断点文件夹一定在内。
                let _ = store.set_setting(&cursor_key, "");
                store.log(&format!(
                    "{} 传输中断（{reason}）；同轮有限重连 {reconnects}/{SAME_ROUND_RECONNECTS}，重连后重扫全部文件夹补齐断点",
                    a.email
                ))?;
                match reconnect() {
                    Ok(fresh) => {
                        *session = fresh;
                        continue;
                    }
                    Err(e) => {
                        store.log(&format!("{} 同轮重连失败：{e}", a.email))?;
                        return Err(format!(
                            "{} 本轮收取未完成：同轮重连失败（{e}）；已收邮件已保留，缺项待下一轮补齐",
                            a.email
                        ));
                    }
                }
            }
            Err(_) if account_stopped(store, a) => {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            Err(_) if sync_cancelled() => {
                return Ok(count);
            }
            Err(reason) if is_transport_failure(&reason) => {
                return Err(format!(
                    "{} 本轮收取未完成：同轮重连额度用尽（{SAME_ROUND_RECONNECTS} 次后仍中断：{reason}）；已收邮件已保留，缺项待下一轮补齐",
                    a.email
                ));
            }
            other => return other.map(|()| count),
        }
    }
}

/// 同轮有限重连 + 多连接并行拉取流水线入口：供生产全夹同步、单夹刷新与并发夹具共用。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_with_same_round_reconnect_parallel<T: std::io::Read + Write + Send + 'static>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
    mut reconnect: impl FnMut() -> Result<imap::Session<T>>,
    worker_factory: Option<ParallelWorkerFactory<'_, T>>,
) -> Result<u32> {
    const SAME_ROUND_RECONNECTS: usize = 3;
    let mut reconnects = 0usize;
    let mut count = 0u32;
    let cursor_key = format!("sync-cursor:{}", a.id);
    loop {
        let attempt = sync_imap_scope_controlled_accumulated_parallel(
            store,
            a,
            session,
            updated,
            only,
            control,
            &mut count,
            worker_factory,
        );
        match attempt {
            Ok(()) => return Ok(count),
            Err(reason)
                if is_transport_failure(&reason)
                    && reconnects < SAME_ROUND_RECONNECTS
                    && !sync_cancelled()
                    && !account_stopped(store, a) =>
            {
                reconnects += 1;
                let _ = store.set_setting(&cursor_key, "");
                store.log(&format!(
                    "{} 传输中断（{reason}）；同轮有限重连 {reconnects}/{SAME_ROUND_RECONNECTS}，重连后重扫全部文件夹补齐断点",
                    a.email
                ))?;
                match reconnect() {
                    Ok(fresh) => {
                        *session = fresh;
                        continue;
                    }
                    Err(e) => {
                        store.log(&format!("{} 同轮重连失败：{e}", a.email))?;
                        return Err(format!(
                            "{} 本轮收取未完成：同轮重连失败（{e}）；已收邮件已保留，缺项待下一轮补齐",
                            a.email
                        ));
                    }
                }
            }
            Err(_) if account_stopped(store, a) => {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            Err(_) if sync_cancelled() => {
                return Ok(count);
            }
            Err(reason) if is_transport_failure(&reason) => {
                return Err(format!(
                    "{} 本轮收取未完成：同轮重连额度用尽（{SAME_ROUND_RECONNECTS} 次后仍中断：{reason}）；已收邮件已保留，缺项待下一轮补齐",
                    a.email
                ));
            }
            other => return other.map(|()| count),
        }
    }
}

fn sync_imap_scope_controlled<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
) -> Result<u32> {
    let mut count = 0u32;
    sync_imap_scope_controlled_accumulated(store, a, session, updated, only, control, &mut count)?;
    Ok(count)
}

#[allow(clippy::too_many_arguments)]
fn sync_imap_scope_controlled_accumulated<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
    count: &mut u32,
) -> Result<()> {
    sync_imap_scope_core(
        store,
        a,
        session,
        updated,
        only,
        control,
        count,
        None::<&dyn Fn(ParallelDispatch<'_>) -> Result<ParallelOutcome>>,
    )
}

#[allow(clippy::too_many_arguments)]
fn sync_imap_scope_controlled_accumulated_parallel<T: std::io::Read + Write + Send + 'static>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
    count: &mut u32,
    worker_factory: Option<ParallelWorkerFactory<'_, T>>,
) -> Result<()> {
    let runner = worker_factory.map(|factory| {
        move |req: ParallelDispatch<'_>| run_parallel_folder_pool(req, factory)
    });
    let runner_ref: Option<&dyn Fn(ParallelDispatch<'_>) -> Result<ParallelOutcome>> =
        runner.as_ref().map(|f| f as &dyn Fn(ParallelDispatch<'_>) -> Result<ParallelOutcome>);
    sync_imap_scope_core(store, a, session, updated, only, control, count, runner_ref)
}

enum ParallelWorkKind {
    Headers(Vec<HeaderBatchItem>),
    Full(Vec<FullBatchItem>),
}

struct ParallelDispatch<'a> {
    store: &'a Store,
    account: &'a Account,
    folder: &'a str,
    validity: u32,
    work: ParallelWorkKind,
    has_sync_failures: bool,
    track_progress: bool,
    control: Option<&'a Arc<ConnectionControl>>,
    should_yield: &'a dyn Fn() -> bool,
    folder_started: std::time::Instant,
    count: &'a mut u32,
    updated: &'a dyn Fn(),
    remote_ids: &'a mut Vec<String>,
    cached_flags: &'a mut Vec<(String, bool, bool)>,
}

struct ParallelOutcome {
    partial: bool,
    interrupted: bool,
    fallback_headers: Vec<HeaderBatchItem>,
    fallback_full: Vec<FullBatchItem>,
}

#[allow(clippy::too_many_arguments)]
fn sync_imap_scope_core<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    updated: &impl Fn(),
    only: Option<&str>,
    control: Option<&Arc<ConnectionControl>>,
    count: &mut u32,
    parallel_runner: Option<&dyn Fn(ParallelDispatch<'_>) -> Result<ParallelOutcome>>,
) -> Result<()> {
    let scope_started = std::time::Instant::now();
    let mut selection_errors = Vec::new();
    let remote_folders = discover_remote_folders(&a.id, session)?;
    store.save_remote_folders(&a.id, &remote_folders)?;
    let remote_folders = store.remote_folders(Some(&a.id))?;
    let saved_folders = store
        .retention_overrides(&a.id)?
        .into_iter()
        .filter(|item| item.save_locally)
        .map(|item| item.folder)
        .collect::<std::collections::HashSet<_>>();
    let mut folders = remote_folders
        .iter()
        .filter(|folder| folder.selectable)
        .filter(|folder| {
            // The listener owns INBOX while it is connected: its own periodic
            // check keeps the inbox current, and a sweep on another connection
            // must not become the INBOX session that receives notifications.
            let listened =
                folder.name.eq_ignore_ascii_case("INBOX") && crate::realtime::inbox_watched(&a.id);
            // 爹地 11-30 明确：所有文件夹都要收，不再挑着收。
            only.is_some() || !listened || saved_folders.contains(&folder.name)
        })
        .map(|folder| folder.name.clone())
        .collect::<Vec<_>>();
    // 单账号库自动迁移历史遗留无账号前缀的 server-total:<folder> 键，
    // 避免其余夹未扫完前进度条一直显示「统计待更新」。
    if only.is_none() && store.accounts().map(|list| list.len() == 1).unwrap_or(false) {
        for folder in &folders {
            let legacy_key = format!("server-total:{folder}");
            let scoped_key = format!("server-total:{}:{folder}", a.id);
            if let Ok(Some(val)) = store.setting(&legacy_key) {
                if store.setting(&scoped_key).ok().flatten().is_none() {
                    let _ = store.set_setting(&scoped_key, &val);
                }
                let _ = store.clear_setting(&legacy_key);
            }
        }
    }
    // 排序策略：INBOX 永远第 1 位（几封新邮件 <1s 立即可见）；其余文件夹按本地已有封数
    // 从小到大排序（已发送/Reports/SOA/Marketing 等秒级扫完），最后才是 10 万+ 封大夹。
    // 仅当上轮有大夹超时积压（sync-backlog=1）时才轮转非 INBOX 文件夹，避免单个超大夹饿死其他大夹。
    let local_counts: std::collections::HashMap<String, u32> = store
        .folder_mail_counts(&a.id)
        .unwrap_or_default()
        .into_iter()
        .collect();
    folders.sort_by(|left, right| {
        let left_inbox = left.eq_ignore_ascii_case("INBOX");
        let right_inbox = right.eq_ignore_ascii_case("INBOX");
        right_inbox
            .cmp(&left_inbox)
            .then_with(|| {
                local_counts
                    .get(left)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&local_counts.get(right).copied().unwrap_or(0))
            })
            .then_with(|| left.cmp(right))
    });
    let cursor_key = format!("sync-cursor:{}", a.id);
    if only.is_none()
        && store
            .setting("sync-backlog")
            .ok()
            .flatten()
            .is_some_and(|v| v == "1")
    {
        let cursor = store
            .setting(&cursor_key)
            .unwrap_or_default()
            .unwrap_or_default();
        if !cursor.is_empty() && folders.len() > 2 {
            let start = usize::from(folders[0].eq_ignore_ascii_case("INBOX"));
            let rest = &mut folders[start..];
            if let Some(pos) = rest.iter().position(|f| f == &cursor) {
                let len = rest.len();
                rest.rotate_left((pos + 1) % len);
            }
        }
    }
    let mut any_partial = false;
    let mut server_mail_total: u32 = 0;
    let folder_count = folders.len() as u32;
    if only.is_none() && folder_count > 0 {
        set_sync_account(&a.id);
        begin_folder_progress("", 0, folder_count);
    }
    for (position, folder) in folders.into_iter().enumerate() {
        let folder_index = position as u32 + 1;
        if only.is_some_and(|name| name != folder) {
            continue;
        }
        if sync_cancelled() {
            let _ = store.log(&format!("{} 已按用户要求停止本轮收取", a.email));
            break;
        }
        let current = store.account(&a.id)?;
        if !current.enabled || !current.same_connection(a) {
            return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
        }
        // A listener that claimed INBOX after the folder list was built owns
        // the folder; selecting it here would make this sweep the newest
        // INBOX session and divert the provider's push notifications.
        if only.is_none()
            && folder.eq_ignore_ascii_case("INBOX")
            && crate::realtime::inbox_watched(&a.id)
        {
            continue;
        }
        let folder_gate = crate::sync_control::folder_gate(&store.root, &a.id, &folder)?;
        let gate_started = std::time::Instant::now();
        let _folder_guard = folder_gate.lock().map_err(err)?;
        let observed_activity = folder_gate.activity();
        let should_yield =
            || folder.eq_ignore_ascii_case("INBOX") && folder_gate.activity() != observed_activity;
        if only.is_some_and(|name| name.eq_ignore_ascii_case("INBOX")) {
            let _ = store.log(&format!(
                "{} 收件诊断：目录准备 {} 毫秒；等待收件箱任务 {} 毫秒，开始检查邮件",
                a.email,
                scope_started.elapsed().as_millis(),
                gate_started.elapsed().as_millis(),
            ));
        }
        let mut stage = "打开文件夹".to_string();
        let mut evidence = crate::folder_health::SelectionEvidence::default();
        let mut active_uid: Option<(u32, String)> = None;
        let mut sync_folder = || -> Result<()> {
            let (mailbox, highest_modseq) = examine_verified_with_modseq(session, &folder)?;
            let modseq_key = format!("folder-modseq:{}:{}", a.id, folder);
            let folder_saves_now = store.should_save_folder(&store.account(&a.id)?, &folder)?;
            let has_sync_failures_now = store.has_sync_failures(&a.id, &folder).unwrap_or(true);
            // RFC 4551/7162 CONDSTORE 无变更快跳：服务器被动返回有效 HIGHESTMODSEQ 且
            // (uidvalidity, exists, uidnext, highestmodseq, 保存策略) 与上次完整收齐完全一致、
            // 且无隔离/无挂起失败时，1 次 EXAMINE RTT（~30–50ms）即确认本夹无新增无删除无标记变化。
            let current_modseq_sig = match (
                mailbox.uid_validity.filter(|&v| v > 0),
                mailbox.uid_next.filter(|&v| v > 0),
                highest_modseq.filter(|&v| v > 0),
            ) {
                (Some(v), Some(next), Some(ms)) => {
                    Some(format!("{v}:{}:{next}:{ms}:{}", mailbox.exists, u8::from(folder_saves_now)))
                }
                _ => None,
            };
            if let Some(ref sig) = current_modseq_sig {
                if !has_sync_failures_now
                    && store.folder_isolated_reason(&a.id, &folder)?.is_none()
                    && store.setting(&modseq_key).ok().flatten().as_deref() == Some(sig.as_str())
                    && store.count_folder_mail(&a.id, &folder).unwrap_or(u32::MAX) == mailbox.exists
                {
                    if only.is_none() {
                        begin_folder_progress(
                            &crate::remote::display_name(&folder),
                            folder_index,
                            folder_count,
                        );
                        set_folder_totals(mailbox.exists, mailbox.exists);
                    }
                    server_mail_total = server_mail_total.saturating_add(mailbox.exists);
                    let _ = store.set_setting(
                        &format!("server-total:{}:{}", a.id, folder),
                        &mailbox.exists.to_string(),
                    );
                    let _ = store.clear_setting(&format!("server-total:{}", folder));
                    if only.is_none() && server_mail_total > 0 {
                        let _ = store.set_setting("server-mail-total", &server_mail_total.to_string());
                    }
                    return Ok(());
                }
            }
            stage = "查询邮件 UID".into();
            let mut ids = session
                .uid_search("ALL")
                .map_err(err)?
                .into_iter()
                .collect::<Vec<_>>();
            // SEARCH may include a newer unsolicited EXISTS when mail arrived
            // after EXAMINE. Otherwise an empty mailbox returning UIDs cannot
            // safely identify this directory (observed on Tencent/QQ containers).
            let mut exists = mailbox.exists;
            for response in session.unsolicited_responses.try_iter() {
                if let imap::types::UnsolicitedResponse::Exists(n) = response {
                    exists = n;
                }
            }
            evidence.exists = Some(exists);
            evidence.uid_count = Some(ids.len());
            if exists == 0 && !ids.is_empty() {
                store.log(&format!("文件夹「{folder}」目录诊断：EXAMINE/EXISTS=0，UID SEARCH={} 项；未执行 FETCH，也未更新来源",ids.len()))?;
                return Err(INCONSISTENT_SELECTION.into());
            }
            // Empty mailboxes need no UID namespace. Tencent returns STATUS
            // () here, which older IMAP parsers cannot consume safely.
            if ids.is_empty() {
                if account_stopped(store, a) {
                    return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                }
                // EXISTS > 0 with an empty UID SEARCH ALL is a contradictory
                // directory, not an empty mailbox. Reconciling [] here would
                // deactivate every source in the folder (the messages would
                // vanish from the list) on one bad server response.
                if exists > 0 {
                    store.log(&format!(
                        "文件夹「{folder}」目录诊断：EXISTS={exists}，UID SEARCH 为空；未执行 FETCH，也未更新来源"
                    ))?;
                    return Err(EMPTY_SEARCH_WITH_MESSAGES.into());
                }
                if mailbox.uid_validity.filter(|v| *v > 0).is_none()
                    && store.folder_isolated_reason(&a.id, &folder)?.is_some()
                {
                    return Err(UNVERIFIED_EMPTY_SELECTION.into());
                }
                // 空夹也要留痕：没有这行，服务端本来就空的文件夹（如草稿箱、
                // Notes）在一轮里零日志，对账时无法证明「扫过」。
                store.log(&format!(
                    "{} 文件夹「{folder}」目录为空（EXISTS={exists}，UID SEARCH 0 项），来源对齐为空",
                    a.email
                ))?;
                let _ = store.set_setting(&format!("server-total:{}:{}", a.id, folder), "0");
                let _ = store.clear_setting(&format!("server-total:{folder}"));
                store.reconcile_folder(&a.id, &folder, &[])?;
                return store.restore_folder_trust(a, &folder);
            }
            stage = "查询 UIDVALIDITY".into();
            let validity = mailbox_uid_validity(session, &folder, &mailbox)?;
            if validity.is_none() {
                store.log(&format!(
                    "文件夹「{folder}」未提供 UIDVALIDITY，使用完整内容核对与去重（每次重新下载）；只读打开响应：EXISTS={}，FLAGS={} 项，UID SEARCH={} 项",
                    mailbox.exists, mailbox.flags.len(), ids.len()
                ))?;
            }
            let mut cached_flags = Vec::new();
            // Freeze the old UID set before ingesting new mail, then download
            // newest mail before the many network round trips for old flags.
            let prior_cached = validity
                .map(|v| store.cached_flag_uids(a, &folder, v))
                .transpose()?
                .unwrap_or_default();
            ids.sort_unstable();
            ids.reverse();
            let mut remote_ids = Vec::with_capacity(ids.len());
            let lookup = crate::remote::ReceiveLookup::new(store)?;
            let (bypassed, _failure_keys) = store.folder_sync_failure_keys(&a.id, &folder)?;
            // 刚失败过的邮件先晾一会儿，别让同一封每轮都阻塞后面的文件夹。
            // 只在整个邮箱的批量收取里启用冷却跳过：收件箱单folder每轮仍要重试。
            let cooling = if only.is_none() {
                let cutoff = (chrono::Utc::now()
                    - chrono::Duration::minutes(FAILED_RETRY_COOLDOWN_MINUTES))
                .to_rfc3339();
                store.cooling_sync_failures(&a.id, &folder, &cutoff)?
            } else {
                std::collections::HashSet::new()
            };
            // 本地已有的 UID 一次读进来。以前逐封 source_available 查库，
            // 17.8 万封全走一遍，一轮 465 秒只进了 100 封——时间全花在
            // 早就下过的邮件上。
            let local_uids = match validity {
                Some(v) => store.folder_uids(&a.id, &folder, v)?,
                None => std::collections::HashSet::new(),
            };
            // Only the whole-mailbox sweep drives the sidebar bar. The inbox
            // has its own fast loop; letting it write here made the numbers
            // jump between rounds every few seconds.
            if only.is_none() {
                // 先初始化当前文件夹进度，再写入本夹 server_total/local_total，避免首夹
                // SYNC_PROGRESS 仍为 None 时丢掉初始计数。
                begin_folder_progress(
                    &crate::remote::display_name(&folder),
                    folder_index,
                    folder_count,
                );
                set_folder_totals(ids.len() as u32, local_uids.len() as u32);
            }
            let missing_estimate = if validity.is_some() {
                ids.iter().filter(|uid| !local_uids.contains(uid)).count()
            } else {
                ids.len()
            };
            if !local_uids.is_empty() {
                let _ = store.log(&format!(
                    "{} 文件夹「{}」目录 {} 个 UID，本地已有 {}，待收 {} 封",
                    a.email,
                    folder,
                    ids.len(),
                    local_uids.len(),
                    missing_estimate
                ));
            }
            let folder_started = std::time::Instant::now();
            server_mail_total = server_mail_total.saturating_add(ids.len() as u32);
            // 每个文件夹的服务器总数单独存一份：这样进度条任何时刻都能把
            // 所有文件夹加起来，而不是只算「本轮扫到哪儿」。以前只累加本轮，
            // 一轮没跑完时「服务器」是残缺的，本地却是全库，两边对不上。
            let _ = store.set_setting(
                // 12-14 起键带账号维度：多账号同名文件夹不再互相覆盖。
                &format!("server-total:{}:{}", a.id, folder),
                &(ids.len() as u32).to_string(),
            );
            // 旧格式键（无账号段）在同名新键写入时退役，避免两代键对同一夹重复求和；
            // 还没扫到的文件夹旧键暂时保留，扫到即替换。
            let _ = store.clear_setting(&format!("server-total:{}", folder));
            if only.is_none() && server_mail_total > 0 {
                // Publish the running total: the sidebar can show a whole
                // mailbox number minutes after startup, not 50 minutes later.
                let _ = store.set_setting("server-mail-total", &server_mail_total.to_string());
            }
            let mut partial = false;
            let folder_saves_bodies = store.should_save_folder(&store.account(&a.id)?, &folder)?;
            let has_sync_failures = store.has_sync_failures(&a.id, &folder).unwrap_or(true);
            let use_full_batch = folder_saves_bodies
                && validity.is_some()
                && missing_estimate >= FULL_BATCH_MIN_TRIGGER;
            let mut header_batch: Vec<HeaderBatchItem> = Vec::new();
            let mut full_batch: Vec<FullBatchItem> = Vec::new();
            let mut preview_backfill = 0usize;
            // A batch fetch must register the same preemption as a single-message
            // download: an INBOX notification has to be able to cut it short
            // without publishing a half-written batch.
            macro_rules! flush_header_batch {
                ($with_preview:expr) => {{
                    if !header_batch.is_empty() {
                        let registration = control
                            .map(|control| {
                                folder_gate.interruptible_download(observed_activity, control)
                            })
                            .transpose()?;
                        let result = sync_header_batch(
                            store,
                            a,
                            session,
                            &folder,
                            validity,
                            &header_batch,
                            has_sync_failures,
                            $with_preview,
                            count,
                            updated,
                            &mut remote_ids,
                            &mut cached_flags,
                        );
                        drop(registration);
                        header_batch.clear();
                        // 每批写完后看 WAL 体积：涨到 512MB 就摊一次 PASSIVE checkpoint。
                        store.maybe_checkpoint_wal(512);
                        match result {
                            Ok(()) => {}
                            Err(_) if control.is_some_and(|control| control.stopped()) => {
                                if account_stopped(store, a) {
                                    return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                                }
                                store.log(&format!(
                                    "{} 新实时通知已到达，中断本批只读下载；未完整数据未保存，下轮继续",
                                    a.email
                                ))?;
                                return Ok(());
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }};
            }
            macro_rules! fetch_single_uid_full {
                ($uid:expr, $stable_remote:expr, $failure_key:expr) => {{
                    let uid = $uid;
                    let stable_remote = $stable_remote;
                    let failure_key = $failure_key;
                    active_uid = Some((uid, failure_key.clone()));
                    stage = format!("下载 UID {uid} 的完整邮件");
                    let (fetched, full, latest) = loop {
                        let current = store.account(&a.id)?;
                        let full = store.should_save_folder(&current, &folder)?;
                        stage = format!(
                            "下载 UID {uid} 的{}",
                            if full {
                                "完整邮件"
                            } else {
                                "邮件头与结构"
                            }
                        );
                        let registration = control
                            .map(|control| {
                                folder_gate.interruptible_download(observed_activity, control)
                            })
                            .transpose()?;
                        let interrupted = || control.is_some_and(|control| control.stopped());
                        let fetch_cmd = if full {
                            format!("UID FETCH {uid} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")
                        } else {
                            format!("UID FETCH {uid} (UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE BODY.PEEK[HEADER])")
                        };
                        crate::imap_trace::record_command(session.trace_id(), &fetch_cmd);
                        let fetched = if interrupted() {
                            None
                        } else {
                            Some(session.run_command_and_read_response(fetch_cmd))
                        };
                        drop(registration);
                        if interrupted() {
                            if account_stopped(store, a) {
                                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                            }
                            store.log(&format!("{} 新实时通知已到达，中断当前只读下载并关闭连接；未完整原件不保存，旧来源与存档保留，剩余邮件下轮继续",a.email))?;
                            return Ok(());
                        }
                        let fetched = fetched.ok_or("只读下载已取消")?.map_err(|e| match e {
                            imap::error::Error::Parse(imap::error::ParseError::Invalid(data)) => {
                                let outline = response_outline(&data);
                                let _ = store.log(&format!("文件夹「{folder}」UID {uid} 协议诊断（正文与地址已隐藏）：{outline}"));
                                "服务器邮件响应格式不兼容，已保留诊断信息".into()
                            }
                            imap::error::Error::Parse(_) => "服务器邮件响应无效或未完整传输".into(),
                            other => err(other),
                        })?;
                        let mut latest = store.account(&a.id)?;
                        if !latest.enabled || !latest.same_connection(a) {
                            return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                        }
                        if store.should_save_folder(&latest, &folder)? && !full {
                            continue;
                        }
                        latest.save_locally = full;
                        break (fetched, full, latest);
                    };
                    let (raw, size, read) = if full {
                        parse_full_fetch(&fetched, uid)?
                    } else {
                        parse_header_fetch(&fetched, uid)?
                    };
                    if let Some(size) = size.filter(|_| full) {
                        if raw.len() != size as usize {
                            store.log(&format!("文件夹「{folder}」UID {uid}：RFC822.SIZE 为 {size}，完整响应为 {} 字节；按完整响应保存", raw.len()))?;
                        }
                    }
                    let remote = stable_remote
                        .unwrap_or_else(|| format!("content:{uid}:{}", archive::digest(raw)));
                    let flags = remote_flags(&fetched)?
                        .into_iter()
                        .find(|(v, _, _)| *v == uid);
                    let star = flags.is_some_and(|(_, _, star)| star);
                    let read = flags.map_or(read, |(_, read, _)| read);
                    let is_new = store
                        .ingest_with_flags(&latest, &folder, &remote, raw, read, star)
                        .map_err(|e| format!("UID {uid}：{e}"))?;
                    if is_new {
                        *count += 1;
                        if only.is_none() {
                            increment_folder_local(1);
                        }
                        updated();
                    } else if flags.is_some()
                        && store.merge_remote_flags(
                            &latest,
                            &folder,
                            &[(remote.clone(), read, star)],
                        )? > 0
                    {
                        updated();
                    }
                    if flags.is_some() {
                        cached_flags.push((remote.clone(), read, star));
                    }
                    if !full {
                        let attachments = header_attachments(&fetched, uid)?;
                        let (cc, priority, sender_on_behalf_of) =
                            archive::header_metadata(raw).map_err(err)?;
                        store.set_remote_metadata(
                            &a.id,
                            &folder,
                            &remote,
                            size,
                            attachments,
                            &cc,
                            &priority,
                            &sender_on_behalf_of,
                        )?;
                    }
                    for (_, date) in internal_dates(&fetched)? {
                        store.set_server_date(&a.id, &folder, &remote, &date)?;
                    }
                    if has_sync_failures {
                        let _ = store.clear_sync_failure(&a.id, &folder, &failure_key);
                    }
                    active_uid = None;
                    remote_ids.push(remote);
                }};
            }
            macro_rules! flush_full_batch {
                () => {{
                    if !full_batch.is_empty() {
                        let batch_items = std::mem::take(&mut full_batch);
                        stage = format!("批量下载 {} 封完整邮件", batch_items.len());
                        let registration = control
                            .map(|control| {
                                folder_gate.interruptible_download(observed_activity, control)
                            })
                            .transpose()?;
                        let outcome = sync_full_batch(
                            store,
                            a,
                            session,
                            &folder,
                            &batch_items,
                            has_sync_failures,
                            only.is_none(),
                            control,
                            count,
                            updated,
                            &mut remote_ids,
                            &mut cached_flags,
                        );
                        drop(registration);
                        store.maybe_checkpoint_wal(512);
                        match outcome {
                            Ok(FullBatchOutcome::Done(fallback)) => {
                                for item in fallback {
                                    fetch_single_uid_full!(
                                        item.uid,
                                        Some(item.stable_remote),
                                        item.failure_key
                                    );
                                }
                            }
                            Ok(FullBatchOutcome::Interrupted) => {
                                if account_stopped(store, a) {
                                    return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                                }
                                store.log(&format!(
                                    "{} 新实时通知已到达，中断本批完整邮件下载；未完整原件未保存，旧来源与存档保留，剩余邮件下轮继续",
                                    a.email
                                ))?;
                                return Ok(());
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }};
            }
            let mut header_new_seen = 0usize;
            let mut ran_parallel = false;
            if let (Some(v), Some(run_parallel)) = (validity, parallel_runner) {
                let threshold = if folder_saves_bodies {
                    FULL_PARALLEL_MIN_UIDS
                } else {
                    HEADER_PARALLEL_MIN_UIDS
                };
                if missing_estimate >= threshold {
                    let current_acc = lookup.account(&a.id)?;
                    if !current_acc.enabled || !current_acc.same_connection(a) {
                        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                    }
                    let mut p_headers = Vec::new();
                    let mut p_full = Vec::new();
                    for &uid in &ids {
                        if local_uids.contains(&uid) {
                            continue;
                        }
                        let stable_remote = format!("{v}:{uid}");
                        let failure_key = stable_remote.clone();
                        if bypassed.contains(&failure_key) || cooling.contains(&failure_key) {
                            remote_ids.push(stable_remote);
                            continue;
                        }
                        if lookup.source_available(&current_acc, &folder, &stable_remote)? {
                            if has_sync_failures {
                                let _ = store.clear_sync_failure(&a.id, &folder, &failure_key);
                            }
                            remote_ids.push(stable_remote.clone());
                            if !folder_saves_bodies
                                && preview_backfill < PREVIEW_BACKFILL_PER_FOLDER
                                && lookup.preview_missing(&current_acc, &folder, &stable_remote)?
                            {
                                preview_backfill += 1;
                                p_headers.push(HeaderBatchItem {
                                    uid,
                                    stable_remote: Some(stable_remote),
                                    failure_key,
                                    needs_header: false,
                                    with_preview: true,
                                });
                            }
                            continue;
                        }
                        if folder_saves_bodies {
                            p_full.push(FullBatchItem {
                                uid,
                                stable_remote,
                                failure_key,
                            });
                        } else {
                            let with_preview = header_new_seen < HEADER_PREVIEW_NEWEST_LIMIT;
                            header_new_seen += 1;
                            p_headers.push(HeaderBatchItem {
                                uid,
                                stable_remote: Some(stable_remote),
                                failure_key,
                                needs_header: true,
                                with_preview,
                            });
                        }
                    }
                    let ready_count = if folder_saves_bodies {
                        p_full.len()
                    } else {
                        p_headers.len()
                    };
                    if ready_count >= threshold {
                        ran_parallel = true;
                        let work = if folder_saves_bodies {
                            ParallelWorkKind::Full(p_full)
                        } else {
                            ParallelWorkKind::Headers(p_headers)
                        };
                        let outcome = run_parallel(ParallelDispatch {
                            store,
                            account: a,
                            folder: &folder,
                            validity: v,
                            work,
                            has_sync_failures,
                            track_progress: only.is_none(),
                            control,
                            should_yield: &should_yield,
                            folder_started,
                            count,
                            updated,
                            remote_ids: &mut remote_ids,
                            cached_flags: &mut cached_flags,
                        })?;
                        if outcome.interrupted {
                            if account_stopped(store, a) {
                                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                            }
                            store.log(&format!(
                                "{} 新实时通知已到达，中断并行只读下载；未完整数据未保存，下轮继续",
                                a.email
                            ))?;
                            return Ok(());
                        }
                        if outcome.partial {
                            partial = true;
                        }
                        if !partial {
                            for item in outcome.fallback_full {
                                fetch_single_uid_full!(
                                    item.uid,
                                    Some(item.stable_remote),
                                    item.failure_key
                                );
                            }
                            if !outcome.fallback_headers.is_empty() {
                                let mut with_prev = Vec::new();
                                let mut without_prev = Vec::new();
                                for item in outcome.fallback_headers {
                                    if item.with_preview || !item.needs_header {
                                        with_prev.push(item);
                                    } else {
                                        without_prev.push(item);
                                    }
                                }
                                for chunk in with_prev.chunks(HEADER_BATCH_SIZE) {
                                    header_batch.extend_from_slice(chunk);
                                    flush_header_batch!(true);
                                }
                                for chunk in without_prev.chunks(HEADER_BATCH_SIZE) {
                                    header_batch.extend_from_slice(chunk);
                                    flush_header_batch!(false);
                                }
                            }
                        }
                    }
                }
            }
            let mut header_batch_with_preview = true;
            if !ran_parallel {
            for &uid in &ids {
                // 已有的一律跳过，只把 UID 记进全集（reconcile 需要完整目录）。
                if let Some(v) = validity {
                    if local_uids.contains(&uid) {
                        let _ = v;
                        continue;
                    }
                }
                let current = lookup.account(&a.id)?;
                if !current.enabled || !current.same_connection(a) {
                    return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                }
                if should_yield() {
                    store.log(&format!(
                        "{} 新邮件通知已到达，文件夹「{folder}」让出；本轮继续下一个文件夹，剩余邮件下轮接着收",
                        a.email
                    ))?;
                    partial = true;
                    break;
                }
                if sync_cancelled() {
                    partial = true;
                    break;
                }
                if only.is_none() && folder_started.elapsed() > FOLDER_SYNC_BUDGET {
                    store.log(&format!(
                        "{} 文件夹「{folder}」本轮已收满 {} 秒，先去下一个文件夹，剩余下轮接着收",
                        a.email,
                        FOLDER_SYNC_BUDGET.as_secs()
                    ))?;
                    partial = true;
                    break;
                }
                let stable_remote = validity.map(|v| format!("{v}:{uid}"));
                let failure_key = stable_remote
                    .clone()
                    .unwrap_or_else(|| format!("uid:{uid}"));
                if bypassed.contains(&failure_key) || cooling.contains(&failure_key) {
                    if let Some(ref remote) = stable_remote {
                        remote_ids.push(remote.clone());
                    }
                    continue;
                }
                if let Some(ref remote) = stable_remote {
                    if lookup.source_available(&current, &folder, remote)? {
                        if has_sync_failures {
                            let _ = store.clear_sync_failure(&a.id, &folder, &failure_key);
                        }
                        remote_ids.push(remote.clone());
                        if !folder_saves_bodies
                            && preview_backfill < PREVIEW_BACKFILL_PER_FOLDER
                            && lookup.preview_missing(&current, &folder, remote)?
                        {
                            preview_backfill += 1;
                            if !header_batch.is_empty() && !header_batch_with_preview {
                                flush_header_batch!(header_batch_with_preview);
                            }
                            header_batch_with_preview = true;
                            header_batch.push(HeaderBatchItem {
                                uid,
                                stable_remote: Some(remote.clone()),
                                failure_key: failure_key.clone(),
                                needs_header: false,
                                with_preview: true,
                            });
                            if header_batch.len() >= HEADER_BATCH_SIZE {
                                flush_header_batch!(header_batch_with_preview);
                            }
                        }
                        continue;
                    }
                }
                if !folder_saves_bodies {
                    let want_preview = header_new_seen < HEADER_PREVIEW_NEWEST_LIMIT;
                    header_new_seen += 1;
                    if !header_batch.is_empty() && header_batch_with_preview != want_preview {
                        flush_header_batch!(header_batch_with_preview);
                    }
                    header_batch_with_preview = want_preview;
                    header_batch.push(HeaderBatchItem {
                        uid,
                        stable_remote: stable_remote.clone(),
                        failure_key: failure_key.clone(),
                        needs_header: true,
                        with_preview: want_preview,
                    });
                    if header_batch.len() >= HEADER_BATCH_SIZE {
                        flush_header_batch!(header_batch_with_preview);
                    }
                    continue;
                }
                if use_full_batch {
                    if let Some(remote) = stable_remote {
                        full_batch.push(FullBatchItem {
                            uid,
                            stable_remote: remote,
                            failure_key,
                        });
                        if full_batch.len() >= FULL_BATCH_MAX_COUNT {
                            flush_full_batch!();
                        }
                        continue;
                    }
                }
                fetch_single_uid_full!(uid, stable_remote, failure_key);
            }
            }
            if !header_batch.is_empty() {
                flush_header_batch!(header_batch_with_preview);
            }
            if !full_batch.is_empty() {
                flush_full_batch!();
            }
            if only.is_some_and(|name| name.eq_ignore_ascii_case("INBOX")) {
                let _ = store.log(&format!("{} 收件诊断：新邮件检查已完成，新增 {} 封，目录阶段 {} 毫秒；继续回读旧邮件状态", a.email, *count, scope_started.elapsed().as_millis()));
            }
            // 未收完（取消 / 让出 / 本夹预算到点）的半轮跳过旧邮件 FLAGS 与日期回读，
            // 避免大夹首次从 0 同步时每 5 分钟重复回读刚入库的数万封旧标记。
            if !partial {
            if let Some(validity) = validity {
                let cached = ids
                    .iter()
                    .copied()
                    .filter(|uid| prior_cached.contains(uid))
                    .collect::<Vec<_>>();
                // 使用 RFC 3501 区间压缩 + 10,000 UID / 1,500 字节分批，移除此前网络循环里
                // 白等 60+ 秒的 80ms sleep（写库在下方无锁差集过滤后才执行，网络段不占写锁）。
                for (set, chunk_set) in pack_uid_chunks(&cached, 10_000, 1500) {
                    if sync_cancelled() {
                        partial = true;
                        break;
                    }
                    stage = "回读已读与星标状态".into();
                    let current = store.account(&a.id)?;
                    if !current.enabled || !current.same_connection(a) {
                        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                    }
                    if should_yield() {
                        partial = true;
                        let _ = store.log(&format!(
                            "{} 新实时通知已到达，文件夹「{folder}」暂停回读旧邮件状态；本轮目录快照已过期，不做对账",
                            a.email
                        ));
                        break;
                    }
                    let flags_cmd = format!("UID FETCH {set} (UID FLAGS)");
                    crate::imap_trace::record_command(session.trace_id(), &flags_cmd);
                    let fetched = match session.run_command_and_read_response(flags_cmd) {
                        Ok(fetched) => {
                            crate::imap_trace::record_unknown(session.trace_id());
                            fetched
                        }
                        Err(e) => {
                            let _ = store.log(&format!(
                                "{} 文件夹「{}」回读已读/星标中断（{}），跳过这一段，收取继续",
                                a.email, folder, e
                            ));
                            if is_transport_failure(&e.to_string()) {
                                return Err(e.to_string());
                            }
                            partial = true;
                            break;
                        }
                    };
                    let flags = match remote_flags(&fetched) {
                        Ok(flags) => flags,
                        Err(e) => {
                            let _ = store.log(&format!(
                                "{} 文件夹「{}」标记解析失败（{}），跳过这一段，收取继续",
                                a.email, folder, e
                            ));
                            partial = true;
                            break;
                        }
                    };
                    let flags = flags
                        .into_iter()
                        .filter(|(uid, _, _)| chunk_set.contains(uid))
                        .map(|(uid, read, star)| (format!("{validity}:{uid}"), read, star))
                        .collect::<Vec<_>>();
                    cached_flags.extend(flags);
                }
            }
            // Repair previously downloaded messages that had no Date header.
            // Batch requests avoid one network round trip per old message.
            if let Some(validity) = validity {
                let missing = store
                    .unknown_dates(&a.id, &folder)?
                    .into_iter()
                    .filter_map(|remote| {
                        remote
                            .strip_prefix(&format!("{validity}:"))
                            .and_then(|s| s.parse::<u32>().ok())
                    })
                    .collect::<Vec<_>>();
                for (set, _) in pack_uid_chunks(&missing, 2000, 1500) {
                    if sync_cancelled() {
                        partial = true;
                        break;
                    }
                    let current = store.account(&a.id)?;
                    if !current.enabled || !current.same_connection(a) {
                        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                    }
                    if should_yield() {
                        partial = true;
                        break;
                    }
                    if folder_started.elapsed() > FOLDER_SYNC_BUDGET {
                        partial = true;
                        let _ = store.set_setting("sync-backlog", "1");
                        let _ = store.log(&format!(
                            "{} 文件夹「{folder}」补齐旧邮件日期到点让出，本文件夹下轮接着补",
                            a.email
                        ));
                        break;
                    }
                    let response = match session.run_command_and_read_response(format!(
                        "UID FETCH {set} (UID INTERNALDATE)"
                    )) {
                        Ok(response) => response,
                        Err(e) => {
                            let _ = store.log(&format!(
                                "{} 文件夹「{}」补齐旧邮件日期中断（{}），跳过这一段，收取继续",
                                a.email, folder, e
                            ));
                            if is_transport_failure(&e.to_string()) {
                                return Err(e.to_string());
                            }
                            partial = true;
                            break;
                        }
                    };
                    let batch_dates: Vec<(String, String)> = internal_dates(&response)?
                        .into_iter()
                        .map(|(uid, date)| (format!("{validity}:{uid}"), date))
                        .collect();
                    store.set_server_dates_batch(&a.id, &folder, &batch_dates)?;
                }
            }
            } // end if !partial
            // Only replace the current server locations after every fetch and
            // archive write succeeds. Prior local MIME files always remain.
            let current = store.account(&a.id)?;
            if !current.enabled || !current.same_connection(a) {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            if partial {
                // 还有没下完的历史邮件：让调度器收完这轮立刻接着开下一轮。
                any_partial = true;
                let _ = store.set_setting("sync-backlog", "1");
            }
            if !partial {
                // 全集一次生成：循环里为了省时间没逐封 push，这里补回来。
                if let Some(v) = validity {
                    remote_ids = ids.iter().map(|uid| format!("{v}:{uid}")).collect();
                }
                store.reconcile_folder(&a.id, &folder, &remote_ids)?;
                let _ = store.prune_sync_failures(&a.id, &folder, &ids);
                store.restore_folder_trust(a, &folder)?;
                if let Some(ref sig) = current_modseq_sig {
                    if !store.has_sync_failures(&a.id, &folder).unwrap_or(true) {
                        let _ = store.set_setting(&modseq_key, sig);
                    }
                } else {
                    let _ = store.clear_setting(&modseq_key);
                }
            } else {
                let _ = store.clear_setting(&modseq_key);
            }
            for chunk in cached_flags.chunks(20000) {
                if account_stopped(store, a) {
                    return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                }
                if should_yield() {
                    any_partial = true;
                    let _ = store.set_setting("sync-backlog", "1");
                    let _ = store.log(&format!(
                        "{} 新实时通知已到达，旧邮件状态回读让出收件箱；未检查部分下轮继续",
                        a.email
                    ));
                    break;
                }
                // 标志回读也是按块往返：14 万封的文件夹会在连接被服务器掐断前
                // 一直跑下去，所以和主循环共用同一个时间预算。
                if folder_started.elapsed() > FOLDER_SYNC_BUDGET {
                    any_partial = true;
                    let _ = store.set_setting("sync-backlog", "1");
                    let _ = store.log(&format!(
                        "{} 文件夹「{folder}」旧邮件状态回读到点让出，本文件夹下轮接着回读",
                        a.email
                    ));
                    break;
                }
                if store.merge_remote_flags(a, &folder, chunk)? > 0 {
                    updated();
                }
            }
            Ok(())
        };
        let result = catch_unwind(AssertUnwindSafe(&mut sync_folder)).unwrap_or_else(|_| {
            Err(format!(
                "{stage}时，邮件协议库处理响应异常；已下载的本地存档已保留"
            ))
        });
        if control.is_some_and(|control| control.stopped()) {
            // Interrupted literal/tagged response: discard the entire session,
            // skip reconciliation and never select another folder on it.
            if result.is_err() && account_stopped(store, a) {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            result?;
            break;
        }
        if let Err(reason) = &result {
            if unreliable_selection(reason) {
                store.isolate_folder(a, &folder, reason, &evidence)?;
                updated();
            } else if let Some((uid, failure_key)) = active_uid.take() {
                if reason != SYNC_STOPPED_BY_ACCOUNT_CHANGE
                    && reason != "只读下载已取消"
                    && !account_stopped(store, a)
                {
                    // 首次失败后先自动重试（300ms 冷却 × 10），全失败才记录并通知。
                    if auto_retry_uid(store, a, &folder, &failure_key, uid).is_ok() {
                        let _ = store.clear_sync_failure(&a.id, &folder, &failure_key);
                        updated();
                        *count += 1;
                        return Ok(());
                    }
                    let envelope = fetch_uid_envelope(a, &folder, uid);
                    // 传输级失败（断连/超时）是连接问题，不是这一封邮件的问题。
                    // 若记进冷却名单，下一轮 sweep 会直接跳过该 UID——夹具实锤：
                    // 中途断连后恢复轮 missing=1，5 分钟内补不上，全量对账
                    // 也因此要多轮才能磨齐。坏邮件（协议/大小问题）才记异常名单。
                    if !is_transport_failure(reason) {
                        let _ = store.record_sync_failure(
                            &a.id,
                            &folder,
                            &failure_key,
                            uid,
                            &stage,
                            reason,
                            envelope.as_ref(),
                        );
                    }
                    let message = crate::sync_failures::format_uid_failure_message(
                        &folder,
                        uid,
                        &stage,
                        reason,
                        envelope.as_ref(),
                    );
                    return Err(message);
                }
            }
        }
        if only.is_none() && result.as_ref().is_err_and(|e| unreliable_selection(e)) {
            // This tagged OK response was fully consumed. Opening the next
            // folder is safe; transport/parse failures still abandon the socket.
            let message = format!("文件夹「{folder}」{stage}失败：{}", result.unwrap_err());
            store.log(&message)?;
            selection_errors.push(message);
            continue;
        }
        if let Err(reason) = result {
            // 记下卡住的文件夹，下一轮从它的下一个开始，别每次都从头撞同一封。
            let _ = store.set_setting(&cursor_key, &folder);
            if reason == SYNC_STOPPED_BY_ACCOUNT_CHANGE {
                return Err(reason);
            }
            // A dropped socket invalidates every later folder too: stop the
            // round and let the next one reconnect instead of burning the
            // remaining folders on a dead connection.
            if is_transport_failure(&reason) {
                let _ = store.log(&format!(
                    "{} 文件夹「{folder}」{stage}失败：{reason}；传输中断，中止本次扫描",
                    a.email
                ));
                // 如实冒泡，不得静默返回 Ok：断连轮没有完成，上层和用户都必须
                // 知道「本轮没做完」——夹具实锤 Ok(0) 会把断连藏成「无新邮件」。
                return Err(reason);
            }
            let message = format!("文件夹「{folder}」{stage}失败：{reason}");
            let _ = store.log(&message);
            selection_errors.push(message);
            continue;
        }
        let _ = store.set_setting(&cursor_key, &folder);
    }
    if only.is_none() && server_mail_total > 0 {
        // The sidebar wants one number for the whole account, not per folder.
        let _ = store.set_setting("server-mail-total", &server_mail_total.to_string());
    }
    clear_folder_progress();
    if !any_partial && only.is_none() {
        let _ = store.set_setting("sync-backlog", "0");
    }
    if !selection_errors.is_empty() {
        return Err(format!(
            "{}；其余文件夹已继续检查，本次新增 {} 封邮件",
            selection_errors.join("；"),
            *count
        ));
    }
    Ok(())
}

pub fn sync_with_updates(store: &Store, a: &Account, updated: impl Fn()) -> Result<u32> {
    catch_unwind(AssertUnwindSafe(|| sync_inner(store, a, &updated))).unwrap_or_else(|_| {
        Err("邮件协议库处理响应异常；已下载的本地存档已保留，请重新收取".into())
    })
}

fn sync_inner(store: &Store, a: &Account, updated: &impl Fn()) -> Result<u32> {
    let secret = auth::credentials(a)?;
    let mut count = 0;
    if a.protocol == "imap" {
        let control = Arc::new(ConnectionControl::default());
        let mut session = imap_session_using(a, &secret, Some(&control), |stream| stream)?;
        let mut reconnect = || -> Result<imap::Session<TlsStream<TcpStream>>> {
            imap_session_using(a, &secret, Some(&control), |stream| stream)
        };
        let worker_factory = |w_ctrl: &Arc<ConnectionControl>| -> Result<imap::Session<TlsStream<TcpStream>>> {
            imap_session_using(a, &secret, Some(w_ctrl), |stream| stream)
        };
        let result = sync_with_same_round_reconnect_parallel(
            store,
            a,
            &mut session,
            updated,
            None,
            Some(&control),
            &mut reconnect,
            Some(&worker_factory),
        );
        count = finish_readonly_sync(&mut session, &control, result)?;
    } else {
        let folder_gate = crate::sync_control::folder_gate(&store.root, &a.id, "INBOX")?;
        let _folder_guard = folder_gate.lock().map_err(err)?;
        let mut pop = pop_session(a, &secret)?;
        pop_command(&mut pop, "UIDL")?;
        let uidl = String::from_utf8(pop_multiline(&mut pop)?).map_err(err)?;
        let mut remote_ids = Vec::new();
        for line in uidl.lines().rev() {
            let columns = line.split_whitespace().collect::<Vec<_>>();
            if columns.len() != 2 || columns[0].parse::<u32>().is_err() {
                return Err("POP3 UIDL 响应无效".into());
            }
            let current = store.account(&a.id)?;
            if !current.enabled || !current.same_connection(a) {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            remote_ids.push(columns[1].to_string());
            if store.source_available(&current, "INBOX", columns[1])? {
                continue;
            }
            pop_command(&mut pop, &format!("RETR {}", columns[0]))?;
            let raw = pop_multiline(&mut pop)?;
            let latest = store.account(&a.id)?;
            if !latest.enabled || !latest.same_connection(a) {
                return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
            }
            if store.ingest(&latest, "INBOX", columns[1], &raw, false)? {
                count += 1;
                updated();
            }
        }
        let current = store.account(&a.id)?;
        if !current.enabled || !current.same_connection(a) {
            return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
        }
        store.reconcile_folder(&a.id, "INBOX", &remote_ids)?;
        pop_command(&mut pop, "QUIT")?;
    }
    Ok(count)
}
fn inline_images(html: &str) -> Result<(String, Vec<SinglePart>, usize)> {
    let doc = Html::parse_document(html);
    let selector = Selector::parse("img[src]").map_err(err)?;
    let mut output = html.to_owned();
    let mut images = Vec::new();
    let mut sources = std::collections::HashSet::new();
    let mut total = 0usize;
    for image in doc.select(&selector) {
        let source = image.value().attr("src").unwrap_or_default();
        let Some(data) = source.strip_prefix("data:") else {
            continue;
        };
        let Some((mime, encoded)) = data.split_once(";base64,") else {
            continue;
        };
        if !mime.starts_with("image/") || !sources.insert(source.to_owned()) {
            continue;
        }
        let content_type = ContentType::parse(mime).map_err(err)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(err)?;
        total += bytes.len();
        if total > 50 * 1024 * 1024 {
            return Err("开发版单封附件总大小上限为 50 MB".into());
        }
        let cid = format!("anser-{}@local", uuid::Uuid::new_v4());
        output = output.replace(source, &format!("cid:{cid}"));
        let encoded = Body::new_with_encoding(bytes, ContentTransferEncoding::Base64)
            .map_err(|_| "内嵌图片编码失败")?;
        images.push(Attachment::new_inline(cid).body(encoded, content_type));
    }
    Ok((output, images, total))
}

#[cfg(test)]
pub(crate) fn build_message(a: &Account, c: &Compose) -> Result<Message> {
    if c.forward_source.is_some() || c.forward_files.iter().any(|f| f.included) {
        return Err("原附件需要经草稿归属核对后准备".into());
    }
    build_message_parts(a, c, &[], None)
}
pub(crate) fn build_prepared_message(store: &Store, a: &Account, c: &Compose) -> Result<Message> {
    let files = store.forward_payloads(c)?;
    let extra_key = if c.pgp_attach_public_key {
        crate::openpgp::sender_public_key_attachment(store, a)?
    } else {
        None
    };
    build_message_parts(a, c, &files, extra_key)
}
fn build_prepared_raw(
    store: &Store,
    a: &Account,
    c: &Compose,
) -> Result<(lettre::address::Envelope, Vec<u8>)> {
    let message = build_prepared_message(store, a, c)?;
    let envelope = message.envelope().clone();
    let formatted = message.formatted();
    if !c.pgp_sign && !c.pgp_encrypt {
        return Ok((envelope, formatted));
    }
    let recipients: Vec<String> = [&c.to, &c.cc, &c.bcc]
        .into_iter()
        .map(|v| archive::addresses(&v.replace(['，', '；'], ",")))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .map(|addr| addr.email)
        .collect();
    let protected = crate::openpgp::protect_outgoing_mime(
        store,
        a,
        &formatted,
        &recipients,
        c.pgp_sign,
        c.pgp_encrypt,
    )?;
    Ok((envelope, protected))
}
fn build_message_parts(
    a: &Account,
    c: &Compose,
    files: &[crate::compose_files::AttachmentBytes],
    extra_pgp_key: Option<(String, Vec<u8>)>,
) -> Result<Message> {
    let mut builder = Message::builder()
        .from(a.email.parse().map_err(err)?)
        .message_id(Some(format!(
            "<{}@{}>",
            archive::digest(format!("{}\0{}", a.id, c.id).as_bytes()),
            a.email.rsplit('@').next().unwrap_or("anser.local")
        )))
        .subject(&c.subject);
    if !c.in_reply_to.is_empty() {
        if archive::message_ids(&c.in_reply_to) != vec![c.in_reply_to.clone()] {
            return Err("回复邮件标识无效".into());
        }
        builder = builder.in_reply_to(c.in_reply_to.clone());
        let mut references = c.references.clone();
        if !references.contains(&c.in_reply_to) {
            references.push(c.in_reply_to.clone());
        }
        if references.len() > 100
            || references
                .iter()
                .any(|id| archive::message_ids(id) != vec![id.clone()])
        {
            return Err("邮件对话引用无效".into());
        }
        builder = builder.references(references.join(" "));
    } else if !c.references.is_empty() {
        return Err("邮件引用缺少回复目标".into());
    }
    let to = archive::addresses(&c.to.replace(['，', '；'], ","))?;
    if to.is_empty() {
        return Err("请填写收件人".into());
    }
    for v in to {
        builder = builder.to(lettre::message::Mailbox::new(
            if v.name.is_empty() {
                None
            } else {
                Some(v.name)
            },
            v.email.parse().map_err(err)?,
        ));
    }
    for v in archive::addresses(&c.cc.replace(['，', '；'], ","))? {
        builder = builder.cc(lettre::message::Mailbox::new(
            if v.name.is_empty() {
                None
            } else {
                Some(v.name)
            },
            v.email.parse().map_err(err)?,
        ));
    }
    for v in archive::addresses(&c.bcc.replace(['，', '；'], ","))? {
        builder = builder.bcc(lettre::message::Mailbox::new(
            if v.name.is_empty() {
                None
            } else {
                Some(v.name)
            },
            v.email.parse().map_err(err)?,
        ));
    }
    let body = c.delivery_body.as_deref().unwrap_or(&c.body);
    let html = c.delivery_html.as_deref().unwrap_or(&c.html);
    let (html, inline, mut total) = inline_images(html)?;
    let mut parts = if html.trim().is_empty() {
        MultiPart::mixed().singlepart(SinglePart::plain(body.to_owned()))
    } else if !inline.is_empty() {
        let mut related = MultiPart::related().singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_HTML)
                .body(html),
        );
        for image in inline {
            related = related.singlepart(image);
        }
        MultiPart::mixed().multipart(
            MultiPart::alternative()
                .singlepart(SinglePart::plain(body.to_owned()))
                .multipart(related),
        )
    } else {
        MultiPart::mixed().multipart(MultiPart::alternative_plain_html(body.to_owned(), html))
    };
    for path in &c.attachments {
        let p = std::path::Path::new(path);
        let bytes = std::fs::read(p).map_err(err)?;
        total += bytes.len();
        if total > 50 * 1024 * 1024 {
            return Err("开发版单封附件总大小上限为 50 MB".into());
        }
        parts = parts.singlepart(
            Attachment::new(
                p.file_name()
                    .ok_or("附件路径无效")?
                    .to_string_lossy()
                    .into(),
            )
            .body(
                Body::new_with_encoding(bytes, ContentTransferEncoding::Base64)
                    .map_err(|_| "附件编码失败")?,
                ContentType::parse("application/octet-stream").map_err(err)?,
            ),
        );
    }
    for file in files {
        total += file.bytes.len();
        if total > 50 * 1024 * 1024 {
            return Err("开发版单封附件总大小上限为50 MB".into());
        }
        parts = parts.singlepart(
            Attachment::new(file.name.clone()).body(
                Body::new_with_encoding(file.bytes.clone(), ContentTransferEncoding::Base64)
                    .map_err(|_| "附件编码失败")?,
                ContentType::parse(&file.mime).map_err(err)?,
            ),
        );
    }
    if let Some((key_name, key_bytes)) = extra_pgp_key {
        parts = parts.singlepart(
            Attachment::new(key_name).body(
                Body::new_with_encoding(key_bytes, ContentTransferEncoding::SevenBit)
                    .map_err(|_| "公钥附件编码失败")?,
                ContentType::parse("application/pgp-keys").map_err(err)?,
            ),
        );
    }
    builder.multipart(parts).map_err(err)
}
pub fn send(store: &Store, c: &Compose) -> Result<String> {
    if c.pgp_sign || c.pgp_encrypt {
        let db = store.db()?;
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM outbox WHERE id=?1)",
                [&c.id],
                |r| r.get(0),
            )
            .map_err(err)?;
        if exists {
            return Err("这封邮件已有发送记录，请在发送记录中检查状态或准备重发".into());
        }
        let a = store.account(&c.account_id)?;
        if !a.enabled {
            return Err("此账号已暂停，请先启用".into());
        }
        let (envelope, raw) = build_prepared_raw(store, &a, c)?;
        let transport = smtp(&a, &auth::credentials(&a)?)?;
        store.save_draft(c)?;
        db.execute(
            "INSERT INTO outbox(id,status,data,raw,updated_at,raw_hash) VALUES(?1,'sending',?2,?3,?4,?5)",
            rusqlite::params![
                c.id,
                serde_json::to_string(c).map_err(err)?,
                raw,
                chrono::Utc::now().to_rfc3339(),
                archive::digest(&raw)
            ],
        )
        .map_err(err)?;
        if let Err(error) = transport.send_raw(&envelope, &raw) {
            let status = if error.is_permanent() || error.is_transient() {
                "failed"
            } else {
                "uncertain"
            };
            db.execute(
                "UPDATE outbox SET status=?2,error=?3,updated_at=?4 WHERE id=?1",
                rusqlite::params![
                    c.id,
                    status,
                    error.to_string(),
                    chrono::Utc::now().to_rfc3339()
                ],
            )
            .map_err(err)?;
            return Err(format!(
                "发送未完成：{error}。草稿和发送记录已保留，请检查发送记录。"
            ));
        }
        store.confirm_smtp(&a, &c.id)?;
        let mut sent_account = a.clone();
        sent_account.save_locally = true;
        let saved = store.ingest(&sent_account, "Sent", &c.id, &raw, true);
        db.execute("DELETE FROM drafts WHERE id=?1", [&c.id])
            .map_err(err)?;
        return match saved {
            Ok(_) => Ok("邮件已提交 SMTP，本地已发送副本已保存".into()),
            Err(e) => Ok(format!(
                "邮件已提交 SMTP，但本地归档失败：{e}。原始邮件仍保存在发件记录中，请勿重复发送。"
            )),
        };
    }
    send_with(
        store,
        c,
        |account| smtp(account, &auth::credentials(account)?),
        |transport, message| {
            transport.send(message).map(|_| ()).map_err(|error| {
                let status = if error.is_permanent() || error.is_transient() {
                    "failed"
                } else {
                    "uncertain"
                };
                (status, error.to_string())
            })
        },
    )
}
// Injectable transport allows tests to verify submission and duplicate protection
// without sending a message to an actual mailbox.
pub(crate) fn send_with<T>(
    store: &Store,
    c: &Compose,
    prepare: impl FnOnce(&Account) -> Result<T>,
    deliver: impl FnOnce(T, &Message) -> std::result::Result<(), (&'static str, String)>,
) -> Result<String> {
    let db = store.db()?;
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE id=?1)",
            [&c.id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if exists {
        return Err("这封邮件已有发送记录，请在发送记录中检查状态或准备重发".into());
    }
    let a = store.account(&c.account_id)?;
    if !a.enabled {
        return Err("此账号已暂停，请先启用".into());
    }
    let message = build_prepared_message(store, &a, c)?;
    let transport = prepare(&a)?;
    let raw = message.formatted();
    store.save_draft(c)?;
    db.execute(
        "INSERT INTO outbox(id,status,data,raw,updated_at,raw_hash) VALUES(?1,'sending',?2,?3,?4,?5)",
        rusqlite::params![
            c.id,
            serde_json::to_string(c).map_err(err)?,
            raw,
            chrono::Utc::now().to_rfc3339(),
            archive::digest(&raw)
        ],
    )
    .map_err(err)?;
    if let Err((status, error)) = deliver(transport, &message) {
        db.execute(
            "UPDATE outbox SET status=?2,error=?3,updated_at=?4 WHERE id=?1",
            rusqlite::params![c.id, status, error, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(err)?;
        return Err(format!(
            "发送未完成：{error}。草稿和发送记录已保留，请检查发送记录。"
        ));
    }
    store.confirm_smtp(&a, &c.id)?;
    let mut sent_account = a.clone();
    sent_account.save_locally = true;
    let saved = store.ingest(&sent_account, "Sent", &c.id, &raw, true);
    db.execute("DELETE FROM drafts WHERE id=?1", [&c.id])
        .map_err(err)?;
    match saved {
        Ok(_) => Ok("邮件已提交 SMTP，本地已发送副本已保存".into()),
        Err(e) => Ok(format!(
            "邮件已提交 SMTP，但本地归档失败：{e}。原始邮件仍保存在发件记录中，请勿重复发送。"
        )),
    }
}

pub fn schedule(store: &Store, c: &Compose, at: &str) -> Result<()> {
    let a = store.account(&c.account_id)?;
    let (_, raw) = build_prepared_raw(store, &a, c)?;
    store.schedule_mail(c, &raw, at, chrono::Utc::now())
}
pub fn queue_send(store: &Store, c: &Compose) -> Result<String> {
    let a = store.account(&c.account_id)?;
    let (_, raw) = build_prepared_raw(store, &a, c)?;
    store.queue_send(c, &raw, chrono::Utc::now())
}

// MIME and attachments are frozen at scheduling time, independent of source files.
pub(crate) fn deliver_scheduled(
    store: &Store,
    scheduled: crate::scheduling::ScheduledMail,
    deliver: impl FnOnce(
        &lettre::address::Envelope,
        &[u8],
    ) -> std::result::Result<(), (&'static str, String)>,
) -> Result<String> {
    let c = &scheduled.draft;
    let a = store.account(&c.account_id)?;
    let recipients = [&c.to, &c.cc, &c.bcc]
        .into_iter()
        .map(|v| archive::addresses(&v.replace(['，', '；'], ",")))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .map(|v| v.email.parse::<lettre::Address>().map_err(err))
        .collect::<Result<Vec<_>>>()?;
    let envelope = lettre::address::Envelope::new(Some(a.email.parse().map_err(err)?), recipients)
        .map_err(err)?;
    if let Err((status, error)) = deliver(&envelope, &scheduled.raw) {
        store.finish_send(&c.id, status, &error)?;
        return Err(error);
    }
    store.confirm_smtp(&a, &c.id)?;
    let mut sent_account = a.clone();
    sent_account.save_locally = true;
    match store.ingest(&sent_account, "Sent", &c.id, &scheduled.raw, true) {
        Ok(_) => Ok("定时邮件已提交 SMTP，本地副本已保存".into()),
        Err(e) => Ok(format!(
            "SMTP 已确认，但本地归档失败：{e}，可从发送记录恢复副本"
        )),
    }
}
pub fn send_scheduled(
    store: &Store,
    scheduled: crate::scheduling::ScheduledMail,
) -> Result<String> {
    let id = scheduled.draft.id.clone();
    let transport = (|| {
        let a = store.account(&scheduled.draft.account_id)?;
        if !a.enabled {
            return Err("此账号已暂停".into());
        }
        smtp(&a, &auth::credentials(&a)?)
    })();
    let transport = match transport {
        Ok(t) => t,
        Err(e) => {
            store.finish_send(&id, "failed", &e)?;
            return Err(e);
        }
    };
    deliver_scheduled(store, scheduled, |envelope, raw| {
        transport.send_raw(envelope, raw).map(|_| ()).map_err(|e| {
            let status = if e.is_permanent() || e.is_transient() {
                "failed"
            } else {
                "uncertain"
            };
            (status, e.to_string())
        })
    })
}
// ---- 邮件列表退订（RFC 2369 / RFC 8058） ----

/// 可注入传输：(url, content_type, body) → HTTP 状态码。
/// 签名上没有 auth 参数：退订请求结构上就不携带凭据。
pub type UnsubscribeTransport = dyn Fn(&str, &str, &str) -> std::result::Result<u16, String>;

/// 一键退订 POST 固定正文；manual https 与 mailto-only 分支零请求。
pub fn unsubscribe_with(
    t: &UnsubscribeTransport,
    info: &crate::unsubscribe::UnsubscribeInfo,
) -> Result<crate::unsubscribe::UnsubscribeOutcome> {
    use crate::unsubscribe::UnsubscribeOutcome;
    if let (true, Some(url)) = (info.one_click, info.https_url.as_deref()) {
        let status = t(
            url,
            "application/x-www-form-urlencoded",
            "List-Unsubscribe=One-Click",
        )?;
        if (200..300).contains(&status) {
            return Ok(UnsubscribeOutcome {
                status: "unsubscribed".into(),
                https_url: Some(url.to_string()),
                mailto: None,
            });
        }
        return Err(format!("Unsubscribe server returned HTTP {status}"));
    }
    if let Some(url) = info.https_url.as_deref() {
        return Ok(UnsubscribeOutcome {
            status: "manual".into(),
            https_url: Some(url.to_string()),
            mailto: None,
        });
    }
    if let Some(mailto) = info.mailto.as_deref() {
        return Ok(UnsubscribeOutcome {
            status: "mailto-only".into(),
            https_url: None,
            mailto: Some(mailto.to_string()),
        });
    }
    Err("Message has no List-Unsubscribe headers".into())
}

/// 生产客户端：系统 TLS 信任、不跟随重定向、60 秒超时；
/// 代理复用全局配置（密码为调用方传入的已解密值）。不开 cookie store。
pub fn unsubscribe_http_client(
    proxy: Option<&crate::models::ProxyConfig>,
    proxy_password: &str,
) -> Result<reqwest::blocking::Client> {
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(60));
    if let Some(config) = proxy {
        builder = builder.proxy(crate::proxy::http_proxy(config, proxy_password)?);
    }
    builder
        .build()
        .map_err(|e| format!("Unsubscribe HTTP client init failed: {e}"))
}

/// 生产传输：POST 固定正文，无认证头、无 Cookie。
/// reqwest 错误 Display 可能内嵌完整 URL（含令牌），只回错误类别。
pub fn unsubscribe_http_transport(
    client: reqwest::blocking::Client,
) -> impl Fn(&str, &str, &str) -> std::result::Result<u16, String> {
    move |url, content_type, body| {
        let resp = client
            .post(url)
            .header("Content-Type", content_type)
            .body(body.to_owned())
            .send()
            .map_err(|e| {
                let kind = if e.is_timeout() {
                    "timeout"
                } else if e.is_connect() {
                    "connection failed"
                } else if e.is_decode() {
                    "invalid response"
                } else {
                    "request failed"
                };
                format!("Unsubscribe network error: {kind}")
            })?;
        Ok(resp.status().as_u16())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};
    use std::sync::{Arc, Mutex};

    // ---- 退订：合成注入传输，绝不触碰真实服务器 ----

    fn unsub_info(
        https: Option<&str>,
        mailto: Option<&str>,
        one_click: bool,
    ) -> crate::unsubscribe::UnsubscribeInfo {
        crate::unsubscribe::UnsubscribeInfo {
            https_url: https.map(str::to_owned),
            mailto: mailto.map(str::to_owned),
            one_click,
        }
    }

    #[test]
    fn unsubscribe_one_click_posts_exact_body_and_content_type_once() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorder = seen.clone();
        let t = move |url: &str, content_type: &str, body: &str| {
            recorder.borrow_mut().push((
                url.to_string(),
                content_type.to_string(),
                body.to_string(),
            ));
            Ok(200u16)
        };
        let out = unsubscribe_with(
            &t,
            &unsub_info(Some("https://list.example.com/unsub?t=token"), None, true),
        )
        .unwrap();
        assert_eq!(out.status, "unsubscribed");
        assert_eq!(
            out.https_url.as_deref(),
            Some("https://list.example.com/unsub?t=token")
        );
        assert_eq!(
            *seen.borrow(),
            vec![(
                "https://list.example.com/unsub?t=token".to_string(),
                "application/x-www-form-urlencoded".to_string(),
                "List-Unsubscribe=One-Click".to_string(),
            )]
        );
    }

    #[test]
    fn unsubscribe_one_click_accepts_any_2xx() {
        let t = |_: &str, _: &str, _: &str| Ok(204u16);
        let out = unsubscribe_with(
            &t,
            &unsub_info(Some("https://list.example.com/u"), None, true),
        )
        .unwrap();
        assert_eq!(out.status, "unsubscribed");
    }

    #[test]
    fn unsubscribe_one_click_non_2xx_is_err_with_status() {
        for status in [500u16, 404, 302] {
            let t = move |_: &str, _: &str, _: &str| Ok(status);
            let err = unsubscribe_with(
                &t,
                &unsub_info(Some("https://list.example.com/u"), None, true),
            )
            .unwrap_err();
            assert!(err.contains(&status.to_string()), "err={err}");
        }
    }

    #[test]
    fn unsubscribe_one_click_transport_error_propagates() {
        let t = |_: &str, _: &str, _: &str| Err("synthetic transport failure".to_string());
        let err = unsubscribe_with(
            &t,
            &unsub_info(Some("https://list.example.com/u"), None, true),
        )
        .unwrap_err();
        assert!(err.contains("synthetic transport failure"));
    }

    #[test]
    fn unsubscribe_manual_https_makes_zero_requests() {
        let t = |_: &str, _: &str, _: &str| -> std::result::Result<u16, String> {
            panic!("manual 退订不得发起任何请求")
        };
        let out = unsubscribe_with(
            &t,
            &unsub_info(Some("https://list.example.com/manual"), None, false),
        )
        .unwrap();
        assert_eq!(out.status, "manual");
        assert_eq!(
            out.https_url.as_deref(),
            Some("https://list.example.com/manual")
        );
    }

    #[test]
    fn unsubscribe_mailto_only_makes_zero_requests_and_never_sends() {
        let t = |_: &str, _: &str, _: &str| -> std::result::Result<u16, String> {
            panic!("mailto-only 退订不得发起任何请求")
        };
        let out =
            unsubscribe_with(&t, &unsub_info(None, Some("leave@list.example.com"), false)).unwrap();
        assert_eq!(out.status, "mailto-only");
        assert_eq!(out.mailto.as_deref(), Some("leave@list.example.com"));
        assert_eq!(out.https_url, None);
    }

    #[test]
    fn unsubscribe_without_headers_is_err() {
        let t = |_: &str, _: &str, _: &str| -> std::result::Result<u16, String> {
            panic!("无退订头不得发起任何请求")
        };
        assert!(unsubscribe_with(&t, &unsub_info(None, None, false)).is_err());
    }

    fn idle_round(mode: &'static str) -> (Result<WatchOutcome>, usize, Vec<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(socket);
            reader.get_mut().write_all(b"* OK Test IMAP\r\n").unwrap();
            let mut commands = Vec::new();
            let mut cycles = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                commands.push(line.trim().to_owned());
                let tag = line.split_whitespace().next().unwrap();
                let response = if line.contains("LOGIN") {
                    format!("{tag} OK Logged in\r\n")
                } else if line.contains("CAPABILITY") {
                    format!(
                        "* CAPABILITY {}\r\n{tag} OK Capabilities\r\n",
                        if mode == "unsupported" {
                            "IMAP4rev1"
                        } else if mode == "trailing-space" {
                            "IMAP4 IMAP4rev1 XLIST MOVE IDLE XAPPLEPUSHSERVICE NAMESPACE CHILDREN ID UIDPLUS "
                        } else {
                            "IMAP4rev1 idle"
                        }
                    )
                } else if line.contains("EXAMINE") {
                    format!("* FLAGS (\\Seen)\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n{tag} OK [READ-ONLY] Opened\r\n")
                } else if line.contains("NOOP") {
                    format!("* 1 EXISTS\r\n{tag} OK Still unchanged\r\n")
                } else if line.contains("IDLE") {
                    if mode == "rejected" {
                        reader
                            .get_mut()
                            .write_all(format!("{tag} NO IDLE disabled\r\n").as_bytes())
                            .unwrap();
                        break;
                    }
                    reader.get_mut().write_all(b"+ idling\r\n").unwrap();
                    if mode == "disconnected" {
                        break;
                    }
                    if mode == "keepalive" && cycles == 0 {
                        for _ in 0..8 {
                            reader.get_mut().write_all(b"* OK Still here\r\n").unwrap();
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    } else {
                        reader
                            .get_mut()
                            .write_all(match cycles {
                                0 => b"* 1 EXISTS\r\n" as &[u8],
                                1 if mode != "keepalive" => b"* OK Still here\r\n* 0 RECENT\r\n",
                                _ => b"* 2 EXISTS\r\n",
                            })
                            .unwrap();
                    }
                    let mut done = String::new();
                    if reader.read_line(&mut done).unwrap_or(0) == 0 {
                        break;
                    }
                    assert_eq!(done, "DONE\r\n");
                    commands.push("DONE".into());
                    cycles += 1;
                    format!("{tag} OK Idle completed\r\n")
                } else {
                    panic!("unexpected command: {line}")
                };
                if reader.get_mut().write_all(response.as_bytes()).is_err() {
                    break;
                }
            }
            commands
        });
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let control = Arc::new(ConnectionControl::default());
        control.attach(&socket).unwrap();
        let activity = Arc::new(Mutex::new(MailboxActivity::default()));
        let mut client = imap::Client::new(crate::imap_trace::TracedStream::new(ObservedStream::new(socket, activity.clone())));
        client.read_greeting().unwrap();
        let mut session = client.login("test", "test").map_err(|(e, _)| e).unwrap();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let notified = changes.clone();
        let cancelled = control.clone();
        let result = watch_session(
            &mut session,
            &activity,
            &control,
            || {},
            move |_signal, _session| {
                if notified.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                    cancelled.stop();
                }
                Ok(())
            },
            || Duration::from_secs(60 * 60),
            if mode == "keepalive" {
                Duration::from_millis(25)
            } else {
                Duration::from_secs(1)
            },
        );
        control.stop();
        drop(session);
        (
            result,
            changes.load(std::sync::atomic::Ordering::SeqCst),
            server.join().unwrap(),
        )
    }
    #[test]
    fn idle_push_queues_catchup_and_new_mail_but_ignores_repeated_counts_and_keepalives() {
        let (result, changes, commands) = idle_round("notifications");
        assert_eq!(result.unwrap(), WatchOutcome::Stopped);
        assert_eq!(changes, 2);
        assert_eq!(commands.iter().filter(|c| c.ends_with("IDLE")).count(), 3);
        assert_eq!(commands.iter().filter(|c| *c == "DONE").count(), 3);
    }
    #[test]
    fn parse_envelope_fetch_extracts_subject_sender_date_and_size() {
        let header = b"Subject: =?UTF-8?B?6ZmE5Lu25rWL6K+V?=\r\nFrom: Alice <alice@example.com>\r\nDate: Fri, 27 Nov 2026 09:00:00 +0800\r\n\r\n";
        let mut response = format!(
            "* 1 FETCH (UID 42 RFC822.SIZE 12582912 INTERNALDATE \"27-Nov-2026 09:00:00 +0800\" BODY[HEADER.FIELDS (Subject From Date)] {{{}}}\r\n",
            header.len()
        )
        .into_bytes();
        response.extend_from_slice(header);
        response.extend_from_slice(b")\r\n");
        let env = parse_envelope_fetch(&response, 42).unwrap();
        assert_eq!(env.subject, "附件测试");
        assert_eq!(env.sender, "Alice <alice@example.com>");
        assert_eq!(env.size, Some(12_582_912));
        assert!(env.date.starts_with("2026-11-27"));
    }

    #[test]
    fn sync_records_failed_uid_and_skips_it_once_bypassed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();

        // First round: UID 20 returns no body -> records sync_failure.
        let bad_script = b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 2 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK Opened\r\n* SEARCH 10 20\r\na5 OK Searched\r\n* 2 FETCH (UID 20 FLAGS ())\r\na6 OK Empty body\r\n".to_vec();
        let bad_stream = ImapTranscript {
            responses: Cursor::new(bad_script),
            commands: Arc::new(Mutex::new(Vec::new())),
        };
        let mut session = imap::Client::new(bad_stream).login("a", "b").unwrap();
        let err = sync_imap(&store, &a, &mut session).unwrap_err();
        assert!(err.contains("UID 20"));
        assert!(err.contains("邮件收取异常"));
        let failures = store.sync_failures().unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].uid, 20);
        assert_eq!(failures[0].status, "failed");

        // User skips UID 20 -> next round downloads UID 10 cleanly without retrying UID 20.
        store
            .set_sync_failure_status(&a.id, "INBOX", "7:20", "skipped")
            .unwrap();
        let raw = crate::tests::raw();
        let mut ok_script = format!(
            "a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 2 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK Opened\r\n* SEARCH 10 20\r\na5 OK Searched\r\n* 1 FETCH (UID 10 FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n",
            raw.len(),
            raw.len()
        )
        .into_bytes();
        ok_script.extend_from_slice(&raw);
        ok_script.extend_from_slice(b")\r\na6 OK Fetched\r\n");
        let written = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(ok_script),
            commands: written.clone(),
        };
        let mut session = imap::Client::new(stream).login("a", "b").unwrap();
        assert_eq!(sync_imap(&store, &a, &mut session).unwrap(), 1);
        let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
        assert!(commands.contains("UID FETCH 10"));
        assert!(!commands.contains("UID FETCH 20"));
    }

    #[test]
    fn tencent_post_login_capability_trailing_space_keeps_connection_usable_for_idle() {
        let (result, changes, commands) = idle_round("trailing-space");
        assert_eq!(result.unwrap(), WatchOutcome::Stopped);
        assert_eq!(changes, 2);
        assert!(commands.iter().any(|c| c.ends_with("IDLE")));
    }
    #[test]
    fn idle_capability_is_required_and_server_rejection_or_disconnect_is_recoverable() {
        let (result, changes, commands) = idle_round("unsupported");
        assert_eq!(result.unwrap(), WatchOutcome::Unsupported);
        assert_eq!(changes, 0);
        assert!(!commands.iter().any(|c| c.ends_with("IDLE")));
        for mode in ["rejected", "disconnected"] {
            assert!(idle_round(mode).0.is_err());
        }
    }
    #[test]
    fn idle_renewal_uses_a_deadline_even_if_server_sends_periodic_keepalive_lines() {
        let (result, changes, commands) = idle_round("keepalive");
        assert_eq!(result.unwrap(), WatchOutcome::Stopped);
        assert_eq!(changes, 2);
        assert_eq!(commands.iter().filter(|c| c.ends_with("IDLE")).count(), 2);
    }
    #[test]
    fn quiet_idle_refreshes_stale_selection_and_detects_uid_changes_without_count_changes() {
        for change in ["count", "uidnext", "uidvalidity"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut peer = BufReader::new(socket);
                peer.get_mut().write_all(b"* OK Fixture\r\n").unwrap();
                let mut commands = Vec::new();
                let mut examinations = 0;
                let mut idle_tag = String::new();
                loop {
                    let mut line = String::new();
                    if peer.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    commands.push(line.trim().to_owned());
                    let tag = line.split_whitespace().next().unwrap();
                    let response = if line.contains("LOGIN") {
                        format!("{tag} OK Login\r\n")
                    } else if line.contains("CAPABILITY") {
                        format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK Caps\r\n")
                    } else if line.contains("EXAMINE") {
                        examinations += 1;
                        // Only the third fresh selection reveals the change.
                        // NOOP deliberately returns no unsolicited metadata.
                        let changed = examinations >= 3;
                        let count = if changed && change == "count" { 2 } else { 1 };
                        let next = if changed && change == "uidnext" { 3 } else { 2 };
                        let validity = if changed && change == "uidvalidity" {
                            8
                        } else {
                            7
                        };
                        format!("* {count} EXISTS\r\n* OK [UIDNEXT {next}] Next\r\n* OK [UIDVALIDITY {validity}] Valid\r\n{tag} OK [READ-ONLY] Opened\r\n")
                    } else if line.contains("NOOP") {
                        format!("{tag} OK Alive\r\n")
                    } else if line.contains("IDLE") {
                        idle_tag = tag.to_owned();
                        "+ idling\r\n".into()
                    } else if line == "DONE\r\n" {
                        format!("{idle_tag} OK Done\r\n")
                    } else {
                        panic!("unexpected command: {line}");
                    };
                    if peer.get_mut().write_all(response.as_bytes()).is_err() {
                        break;
                    }
                }
                commands
            });
            let socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let control = Arc::new(ConnectionControl::default());
            control.attach(&socket).unwrap();
            let activity = Arc::new(Mutex::new(MailboxActivity::default()));
            let mut client = imap::Client::new(crate::imap_trace::TracedStream::new(ObservedStream::new(socket, activity.clone())));
            client.read_greeting().unwrap();
            let mut session = client
                .login("fixture", "fixture-only")
                .map_err(|(e, _)| e)
                .unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let stopped = control.clone();
            let cancelled = control.clone();
            let thread = std::thread::spawn(move || {
                let result = watch_session(
                    &mut session,
                    &activity,
                    &stopped,
                    || {},
                    move |signal, _session| {
                        let _ = tx.send(signal);
                        if signal == WatchSignal::RefreshChanged {
                            cancelled.stop();
                        }
                        Ok(())
                    },
                    || Duration::from_secs(60 * 60),
                    Duration::from_millis(20),
                );
                drop(session);
                result
            });
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                WatchSignal::CatchUp
            );
            let signal = rx.recv_timeout(Duration::from_secs(2));
            control.stop();
            let result = thread.join().unwrap();
            let commands = server.join().unwrap();
            assert_eq!(signal.unwrap(), WatchSignal::RefreshChanged, "{change}");
            assert_eq!(result.unwrap(), WatchOutcome::Stopped);
            assert_eq!(commands.iter().filter(|c| c.contains("LOGIN")).count(), 1);
            assert_eq!(commands.iter().filter(|c| c.contains("EXAMINE")).count(), 3);
            assert_eq!(commands.iter().filter(|c| c.ends_with("NOOP")).count(), 0);
            assert!(!commands
                .iter()
                .any(|c| ["FETCH", "STORE", "SELECT ", "EXPUNGE", "LOGOUT"]
                    .iter()
                    .any(|s| c.contains(s))));
        }
    }
    #[test]
    fn rejected_readonly_refresh_discards_the_session_instead_of_reusing_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut peer = BufReader::new(socket);
            peer.get_mut().write_all(b"* OK Fixture\r\n").unwrap();
            let mut commands = Vec::new();
            let mut examinations = 0;
            loop {
                let mut line = String::new();
                if peer.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                commands.push(line.trim().to_owned());
                let tag = line.split_whitespace().next().unwrap();
                let response = if line.contains("LOGIN") {
                    format!("{tag} OK Login\r\n")
                } else if line.contains("CAPABILITY") {
                    format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK Caps\r\n")
                } else if line.contains("EXAMINE") {
                    examinations += 1;
                    if examinations == 1 {
                        format!("* 1 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\n{tag} OK Opened\r\n")
                    } else {
                        // The catch-up snapshot cannot be re-read: the session
                        // must be abandoned instead of reused for listening.
                        format!("{tag} NO Rejected\r\n")
                    }
                } else {
                    panic!("unexpected command: {line}");
                };
                if peer.get_mut().write_all(response.as_bytes()).is_err() {
                    break;
                }
            }
            commands
        });
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let control = Arc::new(ConnectionControl::default());
        control.attach(&socket).unwrap();
        let activity = Arc::new(Mutex::new(MailboxActivity::default()));
        let mut client = imap::Client::new(crate::imap_trace::TracedStream::new(ObservedStream::new(socket, activity.clone())));
        client.read_greeting().unwrap();
        let mut session = client
            .login("fixture", "fixture-only")
            .map_err(|(e, _)| e)
            .unwrap();
        let result = watch_session(
            &mut session,
            &activity,
            &control,
            || {},
            |_, _| Ok(()),
            || Duration::from_secs(60 * 60),
            Duration::from_secs(1),
        );
        control.stop();
        drop(session);
        let commands = server.join().unwrap();
        assert!(result.unwrap_err().contains("实时连接补查失败"));
        assert_eq!(commands.iter().filter(|c| c.contains("EXAMINE")).count(), 2);
        assert!(!commands.iter().any(|c| c.ends_with("IDLE")));
    }
    #[test]
    fn push_download_runs_on_the_listening_connection_after_done_ack() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let control = Arc::new(ConnectionControl::default());
        control.attach(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(socket);
            reader.get_mut().write_all(b"* OK Test IMAP\r\n").unwrap();
            let mut commands = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                commands.push(line.trim().to_owned());
                let tag = line.split_whitespace().next().unwrap();
                let response = if line.contains("LOGIN") {
                    format!("{tag} OK Login\r\n")
                } else if line.contains("CAPABILITY") {
                    format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK Caps\r\n")
                } else if line.contains("EXAMINE") {
                    format!("* 1 EXISTS\r\n{tag} OK [READ-ONLY] Open\r\n")
                } else if line.contains("IDLE") {
                    reader
                        .get_mut()
                        .write_all(b"+ idling\r\n* 2 EXISTS\r\n")
                        .unwrap();
                    let mut done = String::new();
                    reader.read_line(&mut done).unwrap();
                    assert_eq!(done, "DONE\r\n");
                    commands.push("DONE".into());
                    // The inbox download must wait for this acknowledgement
                    // and then use this very connection.
                    format!("{tag} OK Done\r\n")
                } else if line.contains("NOOP") {
                    format!("{tag} OK Alive\r\n")
                } else {
                    panic!("Unexpected command: {line}");
                };
                if reader.get_mut().write_all(response.as_bytes()).is_err() {
                    break;
                }
            }
            commands
        });
        let activity = Arc::new(Mutex::new(MailboxActivity::default()));
        let signals = Arc::new(Mutex::new(Vec::new()));
        let received = signals.clone();
        let cancelled = control.clone();
        let mut client = imap::Client::new(crate::imap_trace::TracedStream::new(ObservedStream::new(socket, activity.clone())));
        client.read_greeting().unwrap();
        let mut session = client.login("test", "test").map_err(|(e, _)| e).unwrap();
        let result = watch_session(
            &mut session,
            &activity,
            &control,
            || {},
            move |signal, session| {
                received.lock().unwrap().push(signal);
                if signal == WatchSignal::CatchUp {
                    return Ok(());
                }
                assert_eq!(signal, WatchSignal::MailboxChanged);
                session.noop().map_err(err)?;
                cancelled.stop();
                Ok(())
            },
            || Duration::from_secs(60 * 60),
            Duration::from_secs(1),
        );
        control.stop();
        let commands = server.join().unwrap();
        assert_eq!(result.unwrap(), WatchOutcome::Stopped);
        assert_eq!(
            *signals.lock().unwrap(),
            vec![WatchSignal::CatchUp, WatchSignal::MailboxChanged]
        );
        let done = commands.iter().position(|c| c == "DONE").unwrap();
        let noop = commands.iter().position(|c| c.ends_with("NOOP")).unwrap();
        assert!(
            done < noop,
            "download must follow the DONE ack: {commands:?}"
        );
        assert_eq!(commands.iter().filter(|c| c.contains("LOGIN")).count(), 1);
    }
    #[test]
    fn starttls_never_returns_a_plain_connection_after_rejection() {
        for accepted in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(socket);
                reader
                    .get_mut()
                    .write_all(b"* OK [CAPABILITY IMAP4rev1 STARTTLS] Server ready\r\n")
                    .unwrap();
                let mut command = String::new();
                reader.read_line(&mut command).unwrap();
                assert_eq!(command, "yxTLS STARTTLS\r\n");
                reader
                    .get_mut()
                    .write_all(if accepted {
                        b"yxTLS OK Begin TLS\r\n"
                    } else {
                        b"yxTLS NO Denied\r\n"
                    })
                    .unwrap();
            });
            assert_eq!(
                prepare_starttls(TcpStream::connect(address).unwrap()).is_ok(),
                accepted
            );
            server.join().unwrap();
        }
    }

    #[derive(Debug)]
    struct ImapTranscript {
        responses: Cursor<Vec<u8>>,
        commands: Arc<Mutex<Vec<u8>>>,
    }
    impl Read for ImapTranscript {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.responses.read(buf)
        }
    }
    impl Write for ImapTranscript {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.commands.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn netease_id_response_keeps_the_session_ready_for_mailbox_access() {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(
                b"a1 OK Login\r\n* CAPABILITY IMAP4rev1 ID\r\na1 OK Caps\r\n* ID (\"name\" \"Coremail Imap\" \"vendor\" \"Mailtech\")\r\na2 OK ID completed\r\n* 16 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\na3 OK [READ-ONLY] Opened\r\n"
                    .to_vec(),
            ),
            commands: commands.clone(),
        };
        let mut session = {
            let mut client = imap::Client::new(stream);
            client.read_greeting().unwrap();
            client.login("fixture", "fixture-only").unwrap()
        };
        session
            .run_command_and_check_ok("ID (\"name\" \"Anser\" \"version\" \"0.1.50\")")
            .unwrap();
        let response = session
            .run_command_and_read_response("EXAMINE \"INBOX\"")
            .unwrap();
        assert!(String::from_utf8_lossy(&response).contains("16 EXISTS"));
        let written = String::from_utf8_lossy(&commands.lock().unwrap()).into_owned();
        assert!(written.contains("a2 ID "));
        assert!(written.contains("a3 EXAMINE "));
        assert!(!written.contains("a4 "));
    }

    #[test]
    fn unexpected_tagged_completion_returns_an_error_without_reusing_the_stream() {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(
                b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na1 OK Caps\r\na3 NO Unexpected prior completion\r\na4 OK Must not be consumed\r\n"
                    .to_vec(),
            ),
            commands: commands.clone(),
        };
        let mut client = imap::Client::new(stream);
        client.read_greeting().unwrap();
        let mut session = client.login("fixture", "fixture-only").unwrap();
        let error = session.run_command_and_check_ok("NOOP").unwrap_err();
        assert!(matches!(
            error,
            imap::error::Error::Parse(imap::error::ParseError::Unexpected(_))
        ));
        assert_eq!(
            imap_error(error),
            "IMAP 服务器返回了与当前命令不匹配的回执，连接已丢弃；请重试，若仍失败请检查代理或服务器兼容性"
        );
        let written = String::from_utf8_lossy(&commands.lock().unwrap()).into_owned();
        assert_eq!(written.matches(" NOOP\r\n").count(), 1);
        assert!(!written.contains("a4"));
    }

    fn flag_round(
        responses: &[u8],
        remote: &str,
        action: &str,
        value: bool,
    ) -> (std::result::Result<(), crate::operations::Failure>, String) {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(responses.to_vec()),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("fixture", "fixture-only")
            .unwrap();
        let op = crate::operations::Operation {
            id: "fixture".into(),
            account_id: "fixture".into(),
            account_email: "fixture@example.com".into(),
            mail_id: "fixture".into(),
            subject: "fixture".into(),
            folder: "INBOX".into(),
            remote_id: remote.into(),
            action: action.into(),
            value,
            identity: String::new(),
            revision: 1,
            status: "queued".into(),
            attempts: 0,
            error: String::new(),
            updated_at: 0,
        };
        let result = apply_flag_session(&mut session, &op);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        (result, written)
    }
    const FLAG_SELECT: &str = "a1 OK Login\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na2 OK [READ-WRITE] Selected\r\n";
    #[test]
    fn flag_store_is_uid_scoped_additive_and_confirmed_without_expunge() {
        for (action, name, value, initial, final_flags) in [
            ("read", "\\Seen", true, "\\Flagged", "\\Seen \\Flagged"),
            ("star", "\\Flagged", false, "\\Seen \\Flagged", "\\Seen"),
        ] {
            let text=format!("{FLAG_SELECT}* 1 FETCH (UID 12 FLAGS ({initial}))\r\na3 OK Fetch\r\na4 OK Stored\r\n* 1 FETCH (UID 12 FLAGS ({final_flags}))\r\na5 OK Confirmed\r\n");
            let (result, written) = flag_round(text.as_bytes(), "7:12", action, value);
            assert!(result.is_ok());
            assert!(written.contains("a2 SELECT \"INBOX\""));
            assert!(written.contains(&format!(
                "UID STORE 12 {}FLAGS.SILENT ({name})",
                if value { "+" } else { "-" }
            )));
            assert_eq!(written.matches("UID FETCH 12 (UID FLAGS)").count(), 2);
            assert!(!written.contains("CLOSE"));
            assert!(!written.contains("EXPUNGE"));
            assert!(!written.contains("STATUS"));
        }
    }
    #[test]
    fn flags_already_matching_are_safe_after_an_uncertain_write() {
        let text = format!("{FLAG_SELECT}* 1 FETCH (UID 12 FLAGS (\\Seen))\r\na3 OK Fetch\r\n");
        let (result, written) = flag_round(text.as_bytes(), "7:12", "read", true);
        assert!(result.is_ok());
        assert!(!written.contains("STORE"));
    }
    #[test]
    fn namespace_rollover_absent_namespace_and_missing_uid_never_write() {
        for text in [
            FLAG_SELECT.replace("UIDVALIDITY 7", "UIDVALIDITY 8"),
            FLAG_SELECT.replace("* OK [UIDVALIDITY 7] valid\r\n", ""),
            format!("{FLAG_SELECT}a3 OK No mail\r\n"),
        ] {
            let (result, written) = flag_round(text.as_bytes(), "7:12", "read", true);
            assert!(matches!(
                result,
                Err(crate::operations::Failure::Blocked(_))
            ));
            assert!(!written.contains("STORE"));
        }
    }
    #[test]
    fn denied_flags_ignored_store_and_dropped_response_do_not_report_success() {
        let before = format!("{FLAG_SELECT}* 1 FETCH (UID 12 FLAGS ())\r\na3 OK Fetch\r\n");
        for (tail, retry) in [
            ("a4 NO readonly\r\n", false),
            (
                "a4 OK Stored\r\n* 1 FETCH (UID 12 FLAGS ())\r\na5 OK Ignored\r\n",
                false,
            ),
            ("", true),
        ] {
            let (result, _) =
                flag_round(format!("{before}{tail}").as_bytes(), "7:12", "read", true);
            assert!(matches!(result, Err(crate::operations::Failure::Retry(_))) == retry);
            assert!(result.is_err());
        }
        let denied =
            FLAG_SELECT.replace("a2 OK", "* OK [PERMANENTFLAGS (\\Flagged)] flags\r\na2 OK");
        let (result, written) = flag_round(denied.as_bytes(), "7:12", "read", true);
        assert!(result.is_err());
        assert!(!written.contains("STORE"));
    }
    #[test]
    fn content_namespaces_verify_original_mime_before_modifying_flags() {
        let mime = b"Subject: fixture\r\n\r\nOriginal body";
        let hash = archive::digest(mime);
        let mut responses = FLAG_SELECT.as_bytes().to_vec();
        responses.extend_from_slice(
            format!("* 1 FETCH (UID 12 BODY[] {{{}}}\r\n", mime.len()).as_bytes(),
        );
        responses.extend_from_slice(mime);
        responses.extend_from_slice(b")\r\na3 OK Original\r\n* 1 FETCH (UID 12 FLAGS ())\r\na4 OK Fetch\r\na5 OK Stored\r\n* 1 FETCH (UID 12 FLAGS (\\Seen))\r\na6 OK Confirmed\r\n");
        let (result, written) = flag_round(&responses, &format!("content:12:{hash}"), "read", true);
        assert!(result.is_ok());
        assert!(written.find("BODY.PEEK[]").unwrap() < written.find("STORE").unwrap());
        let wrong_hash = archive::digest(b"other mail");
        let end = responses
            .windows(b"* 1 FETCH (UID 12 FLAGS".len())
            .position(|w| w == b"* 1 FETCH (UID 12 FLAGS")
            .unwrap();
        responses.truncate(end);
        responses
            .extend_from_slice(b"* 1 FETCH (UID 12 BODY[HEADER] {0}\r\n)\r\na4 OK Headers\r\n");
        let (result, written) = flag_round(
            &responses,
            &format!("content:12:{wrong_hash}"),
            "read",
            true,
        );
        assert!(matches!(
            result,
            Err(crate::operations::Failure::Blocked(_))
        ));
        assert!(!written.contains("STORE"));
    }

    #[test]
    fn online_content_identity_can_match_headers_without_matching_the_full_body() {
        let header = b"Subject: fixture\r\n\r\n";
        let raw = b"Subject: fixture\r\n\r\nOriginal body";
        let mut responses = FLAG_SELECT.as_bytes().to_vec();
        responses.extend_from_slice(
            format!("* 1 FETCH (UID 12 BODY[] {{{}}}\r\n", raw.len()).as_bytes(),
        );
        responses.extend_from_slice(raw);
        responses.extend_from_slice(
            format!(
                ")\r\na3 OK Original\r\n* 1 FETCH (UID 12 BODY[HEADER] {{{}}}\r\n",
                header.len()
            )
            .as_bytes(),
        );
        responses.extend_from_slice(header);
        responses.extend_from_slice(b")\r\na4 OK Headers\r\n* 1 FETCH (UID 12 FLAGS ())\r\na5 OK Fetch\r\na6 OK Stored\r\n* 1 FETCH (UID 12 FLAGS (\\Flagged))\r\na7 OK Confirmed\r\n");
        let (result, written) = flag_round(
            &responses,
            &format!("content:12:{}", archive::digest(header)),
            "star",
            true,
        );
        assert!(result.is_ok());
        assert!(written.contains("BODY.PEEK[HEADER]"));
        assert!(written.contains("+FLAGS.SILENT (\\Flagged)"));
    }
    fn discovery_round(responses: &[u8]) -> (Result<Vec<RemoteFolder>>, String) {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(responses.to_vec()),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        let result = discover_remote_folders("test-account", &mut session);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        (result, written)
    }
    #[test]
    fn provider_grouping_roots_are_not_selected_and_old_sources_stay_isolated() {
        for host in ["imap.qq.com", "imap.exmail.qq.com", "imap.gmail.com"] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let mut account = crate::tests::account();
            account.incoming_host = host.into();
            store.save_account(&account).unwrap();
            let root = if host == "imap.gmail.com" {
                "[Gmail]"
            } else {
                "&UXZO1mWHTvZZOQ-"
            };
            let child = format!("{root}/Archive");
            store
                .ingest(&account, root, "7:12", &crate::tests::raw(), false)
                .unwrap();
            store
                .isolate_folder(&account, root, INCONSISTENT_SELECTION, &Default::default())
                .unwrap();
            let commands = Arc::new(Mutex::new(Vec::new()));
            // Even a faulty LIST that marks the grouping root selectable must
            // not lead to EXAMINE/SEARCH of that root or trust restoration.
            let responses = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\n* LIST () \"/\" \"{root}\"\r\n* LIST () \"/\" \"{child}\"\r\na3 OK Listed\r\n* 0 EXISTS\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH\r\na5 OK Searched\r\n* 0 EXISTS\r\na6 OK [READ-ONLY] Opened\r\n* SEARCH\r\na7 OK Searched\r\n");
            let stream = ImapTranscript {
                responses: Cursor::new(responses.into_bytes()),
                commands: commands.clone(),
            };
            let mut session = imap::Client::new(stream)
                .login("test", "fixture-only")
                .unwrap();
            assert_eq!(sync_imap(&store, &account, &mut session).unwrap(), 0);
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert!(!written.contains(&format!("EXAMINE \"{root}\"")));
            assert!(written.contains(&format!("EXAMINE \"{child}\"")));
            assert_eq!(written.matches("UID SEARCH ALL").count(), 2);
            assert!(store
                .folder_isolated_reason(&account.id, root)
                .unwrap()
                .is_some());
            assert!(store.has_source(&account.id, root, "7:12").unwrap());
            assert_eq!(
                store.snapshot(&crate::tests::query()).unwrap().stats.saved,
                1
            );
            assert!(
                !store
                    .remote_folders(Some(&account.id))
                    .unwrap()
                    .iter()
                    .find(|folder| folder.name == root)
                    .unwrap()
                    .selectable
            );
        }
    }
    #[test]
    fn missing_selection_metadata_cannot_publish_stale_folder_sources() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        store
            .ingest(&account, "Parent", "7:12", &crate::tests::raw(), false)
            .unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream=ImapTranscript {
            responses:Cursor::new(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\n* LIST () \"/\" \"Parent\"\r\n* LIST () \"/\" \"Z-Archive\"\r\na3 OK Listed\r\n* 0 EXISTS\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH\r\na5 OK Searched\r\na6 OK Opened\r\n* 0 EXISTS\r\na7 OK [READ-ONLY] Opened\r\n* SEARCH\r\na8 OK Searched\r\n".to_vec()), commands:commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        assert!(sync_imap(&store, &account, &mut session)
            .unwrap_err()
            .contains("无法确认目录已打开"));
        assert!(store.has_source(&account.id, "Parent", "7:12").unwrap());
        assert_eq!(
            store.snapshot(&crate::tests::query()).unwrap().stats.saved,
            1
        );
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert_eq!(written.matches("UID SEARCH ALL").count(), 2);
        assert!(written.contains("EXAMINE \"Z-Archive\""));
        assert!(
            !written.contains("FETCH") && !written.contains("STORE") && !written.contains("CLOSE")
        );
    }

    #[test]
    fn zero_exists_with_uids_is_rejected_but_a_new_unsolicited_exists_is_accepted() {
        for arrived in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let account = crate::tests::account();
            store.save_account(&account).unwrap();
            let commands = Arc::new(Mutex::new(Vec::new()));
            let mut responses=b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 0 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK [READ-ONLY] Opened\r\n".to_vec();
            if arrived {
                responses.extend_from_slice(b"* 1 EXISTS\r\n");
            }
            responses.extend_from_slice(b"* SEARCH 12\r\na5 OK Searched\r\n");
            let raw = crate::tests::raw();
            responses.extend(
                format!("* 1 FETCH (UID 12 FLAGS () BODY[] {{{}}}\r\n", raw.len()).as_bytes(),
            );
            responses.extend(&raw);
            responses.extend_from_slice(b")\r\na6 OK Fetched\r\n");
            let mut session = imap::Client::new(ImapTranscript {
                responses: Cursor::new(responses),
                commands: commands.clone(),
            })
            .login("test", "fixture-only")
            .unwrap();
            let result = sync_imap(&store, &account, &mut session);
            if arrived {
                assert_eq!(result.unwrap(), 1);
            } else {
                assert!(result.unwrap_err().contains("目录响应相互矛盾"));
            }
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert_eq!(written.contains("UID FETCH"), arrived);
            assert_eq!(
                store.has_source(&account.id, "INBOX", "7:12").unwrap(),
                arrived
            );
        }
    }

    #[test]
    fn independent_selection_probe_reads_only_and_rejects_empty_search_leakage() {
        for (events, expected_reason, expected_count) in [
            ("* SEARCH 12 13\r\na3 OK Searched\r\n", true, 2),
            (
                "* 2 EXISTS\r\n* SEARCH 12 13\r\na3 OK Searched\r\n",
                false,
                2,
            ),
            ("* SEARCH\r\na3 OK Searched\r\n", false, 0),
        ] {
            let commands = Arc::new(Mutex::new(Vec::new()));
            let response =
                format!("a1 OK Login\r\n* 0 EXISTS\r\na2 OK [READ-ONLY] Opened\r\n{events}");
            let stream = ImapTranscript {
                responses: Cursor::new(response.into_bytes()),
                commands: commands.clone(),
            };
            let mut session = imap::Client::new(stream)
                .login("test", "fixture-only")
                .unwrap();
            let (evidence, ids, reason) = inspect_selection(&mut session, "Container").unwrap();
            assert_eq!(reason.is_some(), expected_reason);
            assert_eq!(ids.len(), expected_count);
            assert_eq!(evidence.uid_count, Some(expected_count));
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert!(written.contains("EXAMINE \"Container\""));
            assert!(written.contains("UID SEARCH ALL"));
            for forbidden in [" FETCH ", " STORE ", "COPY", " MOVE ", "EXPUNGE", "CLOSE"] {
                assert!(!written.contains(forbidden));
            }
        }
    }

    #[test]
    fn fresh_selection_rejections_keep_quarantine_without_fetch_or_writes() {
        for response in [
            "a1 OK Login\r\n* 0 EXISTS\r\na2 OK [READ-ONLY] Opened\r\na3 NO Need to SELECT first!\r\n",
            "a1 OK Login\r\na2 NO Folder not exist!\r\n",
        ] {
            let commands=Arc::new(Mutex::new(Vec::new()));let stream=ImapTranscript{responses:Cursor::new(response.as_bytes().to_vec()),commands:commands.clone()};
            let mut session=imap::Client::new(stream).login("test","fixture-only").unwrap();let (evidence,ids,reason)=inspect_selection(&mut session,"Container").unwrap();
            assert!(ids.is_empty());assert!(evidence.uid_count.is_none());assert!(reason.unwrap().contains("本地存档保留"));
            let written=String::from_utf8(commands.lock().unwrap().clone()).unwrap();for forbidden in ["FETCH","STORE","COPY","MOVE","EXPUNGE"] {assert!(!written.contains(forbidden));}
        }
    }

    #[test]
    fn recovered_directory_refetches_identity_before_resuming_current_intents() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        let raw = crate::tests::raw();
        store.ingest(&a, "INBOX", "7:12", &raw, false).unwrap();
        let id = store.snapshot(&crate::tests::query()).unwrap().messages[0]
            .id
            .clone();
        store.change_mail(&id, "read", "true").unwrap();
        store.change_mail(&id, "star", "true").unwrap();
        store
            .isolate_folder(&a, "INBOX", "fixture quarantine", &Default::default())
            .unwrap();
        assert!(!store.source_available(&a, "INBOX", "7:12").unwrap());
        assert!(store.cached_flag_uids(&a, "INBOX", 7).unwrap().is_empty());
        let mut response=b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH 12\r\na5 OK Searched\r\n".to_vec();
        response.extend_from_slice(
            format!(
                "* 1 FETCH (UID 12 FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n",
                raw.len(),
                raw.len()
            )
            .as_bytes(),
        );
        response.extend_from_slice(&raw);
        response.extend_from_slice(b")\r\na6 OK Fetched\r\n");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(response),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        sync_imap(&store, &a, &mut session).unwrap();
        assert!(store.folder_health().unwrap().is_empty());
        let mail = store.mail(&id).unwrap();
        assert!(mail.is_read && mail.starred);
        assert_eq!(store.server_operations().unwrap().pending, 2);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(written.contains("BODY.PEEK[]"), "commands:\n{written}");
        assert!(!written.contains(" STORE "), "commands:\n{written}");
    }

    #[test]
    fn an_unproven_empty_selection_cannot_erase_old_quarantined_locations() {
        for validity in [None, Some(7)] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let a = crate::tests::account();
            store.save_account(&a).unwrap();
            store
                .ingest(&a, "Container", "7:12", &crate::tests::raw(), false)
                .unwrap();
            store
                .isolate_folder(&a, "Container", "fixture quarantine", &Default::default())
                .unwrap();
            let prefix="a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"Container\"\r\na3 OK Listed\r\n* 0 EXISTS\r\n";
            let namespace = validity
                .map(|v| format!("* OK [UIDVALIDITY {v}] Valid\r\n"))
                .unwrap_or_default();
            let stream=ImapTranscript{responses:Cursor::new(format!("{prefix}{namespace}a4 OK [READ-ONLY] Opened\r\n* SEARCH\r\na5 OK Searched\r\n").into_bytes()),commands:Arc::new(Mutex::new(Vec::new()))};
            let mut session = imap::Client::new(stream)
                .login("test", "fixture-only")
                .unwrap();
            let result = sync_imap(&store, &a, &mut session);
            assert_eq!(result.is_ok(), validity.is_some());
            assert_eq!(
                store.folder_health().unwrap().is_empty(),
                validity.is_some()
            );
            let active:bool=store.db().unwrap().query_row("SELECT active FROM sources WHERE account_id=?1 AND folder='Container' AND remote_id='7:12'",[&a.id],|r|r.get(0)).unwrap();
            assert_eq!(active, validity.is_none());
            assert_eq!(
                store.snapshot(&crate::tests::query()).unwrap().stats.saved,
                1
            );
        }
    }

    #[test]
    fn incoming_flags_require_uid_and_flags_and_reject_truncation() {
        let response = b"* 1 FETCH (UID 7 FLAGS (\\Seen \\Flagged custom))\r\n* 2 FETCH (UID 8 FLAGS ())\r\n* 3 FETCH (FLAGS (\\Seen))\r\n* 4 FETCH (UID 9 RFC822.SIZE 10)\r\n";
        assert_eq!(
            remote_flags(response).unwrap(),
            vec![(7, true, true), (8, false, false)]
        );
        assert!(remote_flags(b"* 1 FETCH (UID 7 FLAGS (\\Seen)\r\n").is_err());
    }

    #[test]
    fn cached_incoming_flags_change_without_body_download_or_write_back() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        store
            .ingest(&account, "INBOX", "7:12", &crate::tests::raw(), false)
            .unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH 12\r\na5 OK Searched\r\n* 1 FETCH (UID 12 FLAGS (\\Seen \\Flagged))\r\n* 2 FETCH (UID 99 FLAGS ())\r\na6 OK Fetched\r\n".to_vec()),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        let updated = std::cell::Cell::new(0);
        assert_eq!(
            sync_imap_with_updates(&store, &account, &mut session, &|| updated
                .set(updated.get() + 1))
            .unwrap(),
            0
        );
        assert_eq!(updated.get(), 1);
        let mail = &store.snapshot(&crate::tests::query()).unwrap().messages[0];
        assert!(mail.is_read && mail.starred);
        assert_eq!(store.server_operations().unwrap().pending, 0);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(written.contains("UID FETCH 12 (UID FLAGS)"));
        assert!(
            !written.contains("BODY") && !written.contains("STORE") && !written.contains("EXPUNGE")
        );
    }

    #[test]
    fn new_mail_is_published_before_cached_flag_round_trips() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        store
            .ingest(&account, "INBOX", "7:12", &crate::tests::raw(), false)
            .unwrap();
        let raw = b"From: new@example.com\r\nTo: test@example.com\r\nSubject: New notification\r\nMessage-ID: <new-priority@example.com>\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\n\r\nNew mail first.\r\n";
        let mut response = b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 2 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH 12 13\r\na5 OK Searched\r\n".to_vec();
        response.extend(
            format!(
                "* 2 FETCH (UID 13 FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n",
                raw.len(),
                raw.len()
            )
            .as_bytes(),
        );
        response.extend(raw);
        response.extend(b")\r\na6 OK New mail\r\n* 1 FETCH (UID 12 FLAGS (\\Seen \\Flagged))\r\na7 OK Old flags\r\n");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(response),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        let published = std::cell::Cell::new(false);
        assert_eq!(
            sync_imap_scope(
                &store,
                &account,
                &mut session,
                &|| {
                    let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
                    if !published.replace(true) {
                        assert!(written.contains("UID FETCH 13"));
                        assert!(!written.contains("UID FETCH 12 (UID FLAGS)"));
                        assert!(store.has_source(&account.id, "INBOX", "7:13").unwrap());
                    }
                },
                Some("INBOX")
            )
            .unwrap(),
            1
        );
        assert!(published.get());
        let old = store
            .snapshot(&crate::tests::query())
            .unwrap()
            .messages
            .into_iter()
            .find(|m| m.subject != "New notification")
            .unwrap();
        assert!(old.is_read && old.starred);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(
            written.find("UID FETCH 13").unwrap()
                < written.find("UID FETCH 12 (UID FLAGS)").unwrap()
        );
        assert!(!written.contains("STORE") && !written.contains("EXPUNGE"));
    }

    #[test]
    fn in_flight_readonly_download_yields_without_partial_publication_or_session_reuse() {
        struct ReportingStream {
            socket: TcpStream,
            bytes: usize,
            started: Option<std::sync::mpsc::Sender<()>>,
        }
        impl Read for ReportingStream {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let n = self.socket.read(buffer)?;
                self.bytes += n;
                // Initial metadata responses are short; reaching this count
                // proves the client has consumed part of the FETCH literal.
                if self.bytes > 1024 {
                    if let Some(tx) = self.started.take() {
                        let _ = tx.send(());
                    }
                }
                Ok(n)
            }
        }
        impl Write for ReportingStream {
            fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
                self.socket.write(buffer)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.socket.flush()
            }
        }
        for mode in ["body", "header", "tagged-ack", "network-failure"] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let mut account = crate::tests::account();
            account.save_locally = true;
            store.save_account(&account).unwrap();
            for uid in [9, 12] {
                store
                    .ingest(
                        &account,
                        "INBOX",
                        &format!("7:{uid}"),
                        &crate::tests::raw(),
                        true,
                    )
                    .unwrap();
            }
            if mode == "header" {
                account.save_locally = false;
                store.save_account(&account).unwrap();
            }
            let old = store.snapshot(&crate::tests::query()).unwrap().messages[0].clone();
            let old_hash: String = store
                .db()
                .unwrap()
                .query_row("SELECT hash FROM messages WHERE id=?1", [&old.id], |r| {
                    r.get(0)
                })
                .unwrap();
            let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
            let control = Arc::new(ConnectionControl::default());
            let commands = Arc::new(Mutex::new(Vec::new()));
            let log = commands.clone();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut peer = BufReader::new(socket);
                loop {
                    let mut line = String::new();
                    if peer.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    log.lock().unwrap().push(line.trim().to_owned());
                    let tag = line.split_whitespace().next().unwrap();
                    let response = if line.contains("LOGIN") {
                        format!("{tag} OK Login\r\n")
                    } else if line.contains("CAPABILITY") {
                        format!("* CAPABILITY IMAP4rev1\r\n{tag} OK Caps\r\n")
                    } else if line.contains("LIST") {
                        format!("* LIST () \"/\" \"INBOX\"\r\n* LIST () \"/\" \"Archive\"\r\n{tag} OK Listed\r\n")
                    } else if line.contains("EXAMINE") {
                        format!("* 2 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\n{tag} OK Opened\r\n")
                    } else if line.contains("UID SEARCH") {
                        format!("* SEARCH 12 13\r\n{tag} OK Searched\r\n")
                    } else if line.contains("UID FETCH") {
                        let mut raw = b"From: fixture@example.com\r\nSubject: Interrupted literal\r\nMessage-ID: <interrupted@example.com>\r\nX-Fixture: ".to_vec();
                        raw.extend(vec![b'x'; 4096]);
                        raw.extend(b"\r\n\r\nFixture body.\r\n");
                        let section = if mode == "header" { "HEADER" } else { "" };
                        let size = if mode == "tagged-ack" {
                            raw.len()
                        } else {
                            1_000_000
                        };
                        peer.get_mut().write_all(format!("* 2 FETCH (UID 13 FLAGS () RFC822.SIZE {size} BODY[{section}] {{{size}}}\r\n").as_bytes()).unwrap();
                        peer.get_mut().write_all(&raw).unwrap();
                        if mode == "tagged-ack" {
                            peer.get_mut().write_all(b")\r\n").unwrap();
                        }
                        peer.get_mut().flush().unwrap();
                        if mode == "network-failure" {
                            break;
                        }
                        // Wait for EOF after preemption; any next command is a
                        // regression (especially LOGOUT or selecting Archive).
                        continue;
                    } else {
                        panic!("unexpected command after incomplete FETCH: {line}");
                    };
                    peer.get_mut().write_all(response.as_bytes()).unwrap();
                }
            });
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let job_store = store.clone();
            let job_account = account.clone();
            let job_control = control.clone();
            let worker = std::thread::spawn(move || {
                let socket = TcpStream::connect(address).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                job_control.attach(&socket).unwrap();
                let mut session = imap::Client::new(ReportingStream {
                    socket,
                    bytes: 0,
                    started: Some(started_tx),
                })
                .login("fixture", "fixture-only")
                .map_err(|(e, _)| e)
                .unwrap();
                // Full account scan must also abandon the pending Archive.
                let result = sync_imap_scope_controlled(
                    &job_store,
                    &job_account,
                    &mut session,
                    &|| {},
                    None,
                    Some(&job_control),
                );
                let result = finish_readonly_sync(&mut session, &job_control, result);
                drop(session);
                done_tx.send(result).unwrap();
            });
            started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let started = std::time::Instant::now();
            if mode != "network-failure" {
                gate.notify();
            }
            // 拉取失败现在会先自动重试 10 次（每次 300ms 冷却），结果窗口要放长。
            let wait = if mode == "network-failure" {
                Duration::from_secs(10)
            } else {
                Duration::from_secs(2)
            };
            let result = done_rx.recv_timeout(wait).unwrap();
            if mode != "network-failure" {
                assert!(started.elapsed() < Duration::from_secs(2));
            }
            if mode == "network-failure" {
                assert!(result.is_err());
                assert!(!control.stopped());
            } else {
                assert_eq!(result.unwrap(), 0);
                assert!(control.stopped());
            }
            worker.join().unwrap();
            server.join().unwrap();
            let active = |remote: &str| -> bool {
                store.db().unwrap().query_row("SELECT active FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id=?2", rusqlite::params![account.id, remote], |r|r.get(0)).unwrap()
            };
            assert!(active("7:9") && active("7:12"));
            assert!(!store.has_source(&account.id, "INBOX", "7:13").unwrap());
            assert_eq!(
                store
                    .snapshot(&crate::tests::query())
                    .unwrap()
                    .messages
                    .len(),
                1
            );
            let unchanged = store.detail(&old.id).unwrap().mail;
            assert_eq!(
                (
                    unchanged.date,
                    unchanged.is_read,
                    unchanged.starred,
                    unchanged.saved_locally
                ),
                (old.date.clone(), old.is_read, old.starred, true)
            );
            assert_eq!(
                archive::read_raw(&store.root, &old_hash).unwrap(),
                crate::tests::raw()
            );
            assert!(store
                .remote_folders(Some(&account.id))
                .unwrap()
                .iter()
                .all(|f| f.sync_error.is_none()));
            let written = commands.lock().unwrap().join("\n");
            assert!(written.contains("UID FETCH 13"));
            assert!(
                !written.contains("LOGOUT")
                    && !written.contains("EXAMINE \"Archive\"")
                    && !written.contains("(UID FLAGS)")
                    && !written.contains("STORE")
                    && !written.contains("EXPUNGE")
            );

            // A fresh round sees a new UID first and refetches the interrupted
            // old original; only its complete snapshot can remove stale UID 9.
            account.save_locally = true;
            store.save_account(&account).unwrap();
            let mut response = b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 3 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK Opened\r\n* SEARCH 12 13 14\r\na5 OK Searched\r\n".to_vec();
            for (tag, uid) in [(6, 14), (7, 13)] {
                let raw = format!("From: fixture@example.com\r\nSubject: Complete {uid}\r\nMessage-ID: <complete-{uid}@example.com>\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\n\r\nComplete body\r\n");
                response.extend(format!("* 1 FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n{raw})\r\na{tag} OK Body\r\n",raw.len(),raw.len()).as_bytes());
            }
            response.extend(b"* 1 FETCH (UID 12 FLAGS (\\Seen))\r\na8 OK Flags\r\n");
            let commands = Arc::new(Mutex::new(Vec::new()));
            let mut session = imap::Client::new(ImapTranscript {
                responses: Cursor::new(response),
                commands: commands.clone(),
            })
            .login("fixture", "fixture-only")
            .map_err(|(e, _)| e)
            .unwrap();
            assert_eq!(
                sync_imap_scope(&store, &account, &mut session, &|| {}, Some("INBOX")).unwrap(),
                2
            );
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert!(written.find("UID FETCH 14").unwrap() < written.find("UID FETCH 13").unwrap());
            assert!(!active("7:9"));
            assert!(active("7:12") && active("7:13") && active("7:14"));
            assert_eq!(
                archive::read_raw(&store.root, &old_hash).unwrap(),
                crate::tests::raw()
            );
        }
    }

    #[test]
    fn pausing_account_during_inflight_fetch_stops_without_false_realtime_log_or_sync_failure() {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
        };
        struct PauseStream {
            socket: TcpStream,
            bytes: usize,
            started: Option<std::sync::mpsc::Sender<()>>,
        }
        impl std::io::Read for PauseStream {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.socket.read(buf)?;
                self.bytes += n;
                if self.bytes >= 4096 {
                    if let Some(tx) = self.started.take() {
                        let _ = tx.send(());
                    }
                }
                Ok(n)
            }
        }
        impl std::io::Write for PauseStream {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.socket.write(buf)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.socket.flush()
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().to_path_buf()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let commands = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = commands.clone();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
            let mut peer = BufReader::new(socket);
            peer.get_mut()
                .write_all(b"* OK [CAPABILITY IMAP4rev1] Fixture\r\n")
                .unwrap();
            let mut line = String::new();
            while peer.read_line(&mut line).unwrap_or(0) > 0 {
                let trimmed = line.trim().to_string();
                seen.lock().unwrap().push(trimmed.clone());
                let tag = trimmed.split_whitespace().next().unwrap_or("a1");
                line.clear();
                let response = if trimmed.contains("LOGIN ") {
                    format!("{tag} OK Logged in\r\n")
                } else if trimmed.ends_with("CAPABILITY") {
                    format!("* CAPABILITY IMAP4rev1\r\n{tag} OK Caps\r\n")
                } else if trimmed.contains("LIST ") {
                    format!(
                        "* LIST () \"/\" \"INBOX\"\r\n* LIST () \"/\" \"Archive\"\r\n{tag} OK Listed\r\n"
                    )
                } else if trimmed.contains("EXAMINE \"INBOX\"") {
                    format!("* 1 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\n{tag} OK Opened\r\n")
                } else if trimmed.contains("UID SEARCH ALL") {
                    format!("* SEARCH 13\r\n{tag} OK Searched\r\n")
                } else if trimmed.contains("UID FETCH 13") {
                    let partial = format!(
                        "* 1 FETCH (UID 13 FLAGS () RFC822.SIZE 65536 BODY[] {{65536}}\r\nFrom: fixture@example.com\r\nSubject: Slow\r\n\r\n{}",
                        "x".repeat(8192)
                    );
                    let _ = peer.get_mut().write_all(partial.as_bytes());
                    let _ = peer.get_mut().flush();
                    continue;
                } else {
                    panic!("unexpected command after pause interrupt: {trimmed}");
                };
                peer.get_mut().write_all(response.as_bytes()).unwrap();
            }
        });

        let control = Arc::new(ConnectionControl::default());
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let job_store = store.clone();
        let job_account = account.clone();
        let job_control = control.clone();
        let worker = std::thread::spawn(move || {
            let socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            job_control.attach(&socket).unwrap();
            let mut session = imap::Client::new(PauseStream {
                socket,
                bytes: 0,
                started: Some(started_tx),
            })
            .login("fixture", "fixture-only")
            .map_err(|(e, _)| e)
            .unwrap();
            let result = sync_imap_scope_controlled(
                &job_store,
                &job_account,
                &mut session,
                &|| {},
                None,
                Some(&job_control),
            );
            let result = finish_readonly_sync(&mut session, &job_control, result);
            drop(session);
            done_tx.send(result).unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let realtime = crate::realtime::RealtimeControl::default();
        let enabled = crate::set_account_enabled(&store, &realtime, &account.id).unwrap();
        assert!(!enabled);
        let result = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(result.unwrap_err(), SYNC_STOPPED_BY_ACCOUNT_CHANGE);
        assert!(control.stopped());
        worker.join().unwrap();
        server.join().unwrap();
        // Pausing must never record a persistent sync failure or log a fake realtime arrival.
        assert!(store.sync_failures().unwrap().is_empty());
        let logs = store.snapshot(&crate::tests::query()).unwrap().logs;
        assert!(logs.iter().all(|entry| !entry.contains("新实时通知已到达")));
        let written = commands.lock().unwrap().join("\n");
        assert!(!written.contains("LOGOUT") && !written.contains("EXAMINE \"Archive\""));
    }

    #[test]
    fn a_push_between_body_downloads_preserves_unscanned_sources_and_next_round_prioritizes_new_mail(
    ) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        for uid in [9, 12] {
            store
                .ingest(
                    &account,
                    "INBOX",
                    &format!("7:{uid}"),
                    &crate::tests::raw(),
                    true,
                )
                .unwrap();
        }
        let old = store.snapshot(&crate::tests::query()).unwrap().messages[0].clone();
        let hash = || -> String {
            store
                .db()
                .unwrap()
                .query_row("SELECT hash FROM messages WHERE id=?1", [&old.id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let old_hash = hash();
        let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
        fn transcript(uid: u32, ids: &str, flags: &str) -> Vec<u8> {
            let raw = format!("From: fixture@example.com\r\nSubject: New item {uid}\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\nMessage-ID: <fixture-{uid}@example.com>\r\n\r\nBody {uid}\r\n");
            let exists = ids.split_whitespace().count();
            let mut bytes = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* {exists} EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK Opened\r\n* SEARCH {ids}\r\na5 OK Searched\r\n* 1 FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n", raw.len(),raw.len()).into_bytes();
            bytes.extend(raw.as_bytes());
            bytes.extend(format!(")\r\na6 OK Body\r\n{flags}").as_bytes());
            bytes
        }
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut session = imap::Client::new(ImapTranscript {
            responses: Cursor::new(transcript(13, "12 13", "")),
            commands: commands.clone(),
        })
        .login("fixture", "fixture-only")
        .map_err(|(e, _)| e)
        .unwrap();
        assert_eq!(
            sync_imap_scope(
                &store,
                &account,
                &mut session,
                &|| gate.notify(),
                Some("INBOX")
            )
            .unwrap(),
            1
        );
        let active = |remote: &str| -> bool {
            store.db().unwrap().query_row("SELECT active FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id=?2",rusqlite::params![account.id,remote],|r|r.get(0)).unwrap()
        };
        assert!(active("7:9") && active("7:12") && active("7:13"));
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(written.contains("UID FETCH 13"));
        assert!(!written.contains("(UID FLAGS)") && !written.contains("UID FETCH 12"));
        let current = store.detail(&old.id).unwrap().mail;
        assert_eq!(current.date, old.date);
        assert_eq!(current.is_read, old.is_read);
        assert_eq!(hash(), old_hash);
        assert!(current.saved_locally);
        let commands = Arc::new(Mutex::new(Vec::new()));
        let flags =
            "* 1 FETCH (UID 13 FLAGS ())\r\n* 2 FETCH (UID 12 FLAGS (\\Seen))\r\na7 OK Flags\r\n";
        let mut session = imap::Client::new(ImapTranscript {
            responses: Cursor::new(transcript(14, "12 13 14", flags)),
            commands: commands.clone(),
        })
        .login("fixture", "fixture-only")
        .map_err(|(e, _)| e)
        .unwrap();
        assert_eq!(
            sync_imap_scope(&store, &account, &mut session, &|| {}, Some("INBOX")).unwrap(),
            1
        );
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(written.find("UID FETCH 14").unwrap() < written.find("(UID FLAGS)").unwrap());
        assert!(!active("7:9"));
        assert!(active("7:12") && active("7:13") && active("7:14"));
        assert_eq!(hash(), old_hash);
        assert_eq!(
            crate::archive::read_raw(&store.root, &old_hash).unwrap(),
            crate::tests::raw()
        );
    }

    #[test]
    fn a_push_during_old_flags_yields_remaining_batches_without_erasing_sources() {
        struct NotifyingTranscript {
            inner: ImapTranscript,
            gate: Arc<crate::sync_control::FolderGate>,
            notified: bool,
        }
        impl Read for NotifyingTranscript {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.inner.read(buffer)
            }
        }
        impl Write for NotifyingTranscript {
            fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
                let size = self.inner.write(buffer)?;
                let old_flags = self
                    .inner
                    .commands
                    .lock()
                    .unwrap()
                    .windows(b"(UID FLAGS)".len())
                    .any(|part| part == b"(UID FLAGS)");
                if old_flags && !self.notified {
                    self.notified = true;
                    self.gate.notify();
                }
                Ok(size)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.inner.flush()
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        for uid in 1..=101 {
            store
                .ingest(
                    &account,
                    "INBOX",
                    &format!("7:{uid}"),
                    &crate::tests::raw(),
                    false,
                )
                .unwrap();
        }
        let ids = (1..=102)
            .map(|uid| uid.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let raw = b"From: new@example.com\r\nSubject: Priority new mail\r\nMessage-ID: <busy-sync@example.com>\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\n\r\nNew mail before old flags.\r\n";
        let mut response = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Caps\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 102 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK Opened\r\n* SEARCH {ids}\r\na5 OK Searched\r\n* 102 FETCH (UID 102 FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n", raw.len(), raw.len()).into_bytes();
        response.extend(raw);
        response.extend(b")\r\na6 OK New mail\r\n* 101 FETCH (UID 101 FLAGS (\\Seen))\r\na7 OK First old flags\r\n");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
        let stream = NotifyingTranscript {
            inner: ImapTranscript {
                responses: Cursor::new(response),
                commands: commands.clone(),
            },
            gate,
            notified: false,
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .map_err(|(error, _)| error)
            .unwrap();
        assert_eq!(
            sync_imap_scope(&store, &account, &mut session, &|| {}, Some("INBOX")).unwrap(),
            1
        );
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert_eq!(written.matches("(UID FLAGS)").count(), 1);
        assert!(store.has_source(&account.id, "INBOX", "7:102").unwrap());
        let active: u32 = store
            .db()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sources WHERE account_id=?1 AND folder='INBOX' AND active=1",
                [&account.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(active, 102);
        assert!(store
            .snapshot(&crate::tests::query())
            .unwrap()
            .logs
            .iter()
            .any(|line| line.contains("旧邮件状态回读让出收件箱")));
        assert!(!written.contains("STORE") && !written.contains("EXPUNGE"));
    }

    #[test]
    fn special_use_discovery_requests_all_folders_and_maps_authoritative_attributes() {
        let (folders, commands) = discovery_round(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1 SPECIAL-USE\r\na2 OK Capabilities\r\n* LIST (\\Sent) \"/\" \"History\"\r\n* LIST (\\Noselect) \"/\" \"Projects\"\r\n* LIST () \"/\" \"Projects/Sent\"\r\n* LIST (\\All) \"/\" \"[Gmail]/All Mail\"\r\na3 OK Listed\r\n");
        let folders = folders.unwrap();
        assert_eq!(folders.len(), 4);
        assert_eq!(folders[0].roles, vec![FolderRole::Sent]);
        assert_eq!(folders[0].display_name, "已发送");
        assert_eq!(folders[0].name, "History");
        assert!(!folders[1].selectable);
        assert!(folders[2].roles.is_empty());
        assert_eq!(folders[3].roles, vec![FolderRole::All]);
        assert!(commands.contains("LIST \"\" \"*\" RETURN (SPECIAL-USE)"));
        assert!(!commands.contains("LIST (SPECIAL-USE)"));
    }
    #[test]
    fn complete_directory_list_closes_without_waiting_for_logout() {
        for close in ["a4 OK Logged out\r\n", "* BYE Closing connection\r\n"] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let a = crate::tests::account();
            store.save_account(&a).unwrap();
            let commands = Arc::new(Mutex::new(Vec::new()));
            let response = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\n* LIST (\\All) \"/\" \"[Gmail]/All Mail\"\r\na3 OK Listed\r\n{close}");
            let stream = ImapTranscript {
                responses: Cursor::new(response.into_bytes()),
                commands: commands.clone(),
            };
            let session = imap::Client::new(stream)
                .login("test", "fixture-only")
                .unwrap();
            let folders = discover_and_cache_folders(&store, &a, session).unwrap();
            assert_eq!(folders.len(), 2);
            assert_eq!(folders[1].roles, vec![FolderRole::Inbox]);
            assert!(folders
                .iter()
                .any(|folder| folder.roles == vec![FolderRole::All]));
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert!(!written.contains("LOGOUT"));
            assert!(
                !written.contains("EXAMINE")
                    && !written.contains("FETCH")
                    && !written.contains("STORE")
            );
        }
    }
    #[test]
    fn failed_directory_list_preserves_the_previous_complete_cache() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        let cached = RemoteFolder {
            account_id: a.id.clone(),
            name: "Cached".into(),
            display_name: "Cached".into(),
            delimiter: Some("/".into()),
            selectable: true,
            roles: vec![],
            detected_roles: None,
            sync_error: None,
        };
        store.save_remote_folders(&a.id, &[cached]).unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript { responses: Cursor::new(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\na3 NO Rate limited\r\n".to_vec()), commands: commands.clone() };
        let session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        assert!(discover_and_cache_folders(&store, &a, session)
            .unwrap_err()
            .starts_with("获取服务器文件夹失败："));
        assert_eq!(store.remote_folders(Some(&a.id)).unwrap()[0].name, "Cached");
        assert!(!String::from_utf8(commands.lock().unwrap().clone())
            .unwrap()
            .contains("LOGOUT"));
    }
    #[test]
    fn a_directory_response_for_old_connection_settings_cannot_replace_the_cache() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let a = crate::tests::account();
        store.save_account(&a).unwrap();
        let stream = ImapTranscript { responses: Cursor::new(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\na4 OK Logged out\r\n".to_vec()), commands: Arc::new(Mutex::new(Vec::new())) };
        let session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        let mut edited = a.clone();
        edited.incoming_host = "changed.example.com".into();
        store.save_account(&edited).unwrap();
        assert!(discover_and_cache_folders(&store, &a, session)
            .unwrap_err()
            .contains("连接配置已变化"));
        assert!(store.remote_folders(Some(&a.id)).unwrap().is_empty());
    }
    #[test]
    fn gmail_list_discovers_system_and_user_labels_without_fixed_names() {
        let (folders, commands) = discovery_round(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1 SPECIAL-USE\r\na2 OK Capabilities\r\n* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\Noselect \\HasChildren) \"/\" \"[Gmail]\"\r\n* LIST (\\Flagged) \"/\" \"[Gmail]/Starred\"\r\n* LIST (\\Important) \"/\" \"[Gmail]/Important\"\r\n* LIST (\\All) \"/\" \"[Gmail]/All Mail\"\r\n* LIST () \"/\" \"Orders\"\r\na3 OK Listed\r\n");
        let folders = folders.unwrap();
        assert_eq!(folders.len(), 6);
        assert_eq!(folders[1].name, "[Gmail]");
        assert!(!folders[1].selectable);
        assert_eq!(folders[2].roles, vec![FolderRole::Flagged]);
        assert_eq!(folders[2].display_name, "[Gmail]/星标邮件");
        assert_eq!(folders[3].roles, vec![FolderRole::Important]);
        assert_eq!(folders[3].display_name, "[Gmail]/重要邮件");
        assert_eq!(folders[4].roles, vec![FolderRole::All]);
        assert_eq!(folders[5].name, "Orders");
        assert!(folders[5].roles.is_empty());
        assert!(commands.contains("LIST \"\" \"*\" RETURN (SPECIAL-USE)"));
    }
    #[test]
    fn ordinary_list_keeps_special_flags_without_extension_capability() {
        let (folders, commands) = discovery_round(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST (\\Junk) \"/\" \"Custom spam folder\"\r\na3 OK Listed\r\n");
        assert_eq!(folders.unwrap()[0].roles, vec![FolderRole::Junk]);
        assert!(!commands.contains("RETURN"));
    }
    #[test]
    fn rejected_extended_list_falls_back_only_after_tagged_completion() {
        for status in ["NO", "BAD"] {
            let responses = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1 SPECIAL-USE\r\na2 OK Capabilities\r\na3 {status} Extension unavailable\r\n* LIST () \"/\" \"INBOX\"\r\na4 OK Listed\r\n");
            let (folders, commands) = discovery_round(responses.as_bytes());
            assert_eq!(folders.unwrap()[0].roles, vec![FolderRole::Inbox]);
            assert!(commands.contains("a4 LIST \"\" *\r\n"));
        }
    }
    #[test]
    fn malformed_extended_list_does_not_reuse_desynchronized_connection() {
        let (result, commands) = discovery_round(b"a1 OK Login\r\n* CAPABILITY IMAP4rev1 SPECIAL-USE\r\na2 OK Capabilities\r\n* LIST (\\Sent) \"/\" \"unfinished\r\n");
        assert!(result.is_err());
        assert!(!commands.contains("a4"));
    }

    // Exercise the real IMAP parser and command generation, without live
    // credentials. raw=None can represent an already archived UID.
    fn imap_round(
        store: &Store,
        validity: Option<u32>,
        status_response: &str,
        uid: Option<u32>,
        raw: Option<&[u8]>,
    ) -> (Result<u32>, String) {
        imap_round_with_size(store, validity, status_response, uid, raw, None)
    }

    fn imap_round_with_size(
        store: &Store,
        validity: Option<u32>,
        status_response: &str,
        uid: Option<u32>,
        raw: Option<&[u8]>,
        declared_size: Option<u32>,
    ) -> (Result<u32>, String) {
        if store.account("test-account").is_err() {
            store.save_account(&crate::tests::account()).unwrap();
        }
        let mut responses =
            b"a1 OK Logged in\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK LIST completed\r\n".to_vec();
        responses.extend_from_slice(b"* FLAGS (\\Seen)\r\n");
        responses
            .extend_from_slice(format!("* {} EXISTS\r\n", u32::from(uid.is_some())).as_bytes());
        if let Some(v) = validity {
            responses
                .extend_from_slice(format!("* OK [UIDVALIDITY {v}] UIDs valid\r\n").as_bytes());
        }
        responses.extend_from_slice(b"a4 OK [READ-ONLY] EXAMINE completed\r\n");
        let mut tag = 5;
        responses.extend_from_slice(
            format!(
                "* SEARCH{}\r\na{tag} OK SEARCH completed\r\n",
                uid.map(|u| format!(" {u}")).unwrap_or_default()
            )
            .as_bytes(),
        );
        if validity.unwrap_or(0) == 0 && uid.is_some() {
            responses.extend_from_slice(status_response.as_bytes());
            tag += 1;
            responses.extend_from_slice(
                format!(
                    "* FLAGS (\\Seen)\r\n* 1 EXISTS\r\na{} OK [READ-ONLY] EXAMINE completed\r\n",
                    tag + 1
                )
                .as_bytes(),
            );
            tag += 1;
        }
        let effective_validity = validity.filter(|v| *v != 0).or_else(|| {
            status_response
                .split("UIDVALIDITY ")
                .nth(1)?
                .split(')')
                .next()?
                .parse::<u32>()
                .ok()
                .filter(|v| *v != 0)
        });
        if let (Some(uid), Some(validity)) = (uid, effective_validity) {
            if store
                .cached_flag_uids(&crate::tests::account(), "INBOX", validity)
                .unwrap()
                .contains(&uid)
            {
                tag += 1;
                responses.extend_from_slice(
                    format!("* 1 FETCH (UID {uid} FLAGS ())\r\na{tag} OK FLAGS fetched\r\n")
                        .as_bytes(),
                );
            }
        }
        if let (Some(uid), Some(raw)) = (uid, raw) {
            tag += 1;
            responses.extend_from_slice(
                format!(
                    "* 1 FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n",
                    declared_size.unwrap_or(raw.len() as u32),
                    raw.len()
                )
                .as_bytes(),
            );
            responses.extend_from_slice(raw);
            responses.extend_from_slice(format!(")\r\na{tag} OK FETCH completed\r\n").as_bytes());
        }
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(responses),
            commands: commands.clone(),
        };
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        let result = sync_imap(store, &crate::tests::account(), &mut session);
        let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        (result, written)
    }

    #[test]
    fn explicit_full_scope_includes_junk_and_online_scope_uses_headers_only() {
        for junk in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path().into()).unwrap();
            let a = crate::tests::account();
            store.save_account(&a).unwrap();
            let folder = if junk { "Junk" } else { "INBOX" };
            store
                .db()
                .unwrap()
                .execute(
                    "INSERT INTO folder_retention VALUES(?1,?2,?3)",
                    rusqlite::params![a.id, folder, junk],
                )
                .unwrap();
            let mut response = format!("a1 OK Login\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST ({}) \"/\" \"{folder}\"\r\na3 OK Listed\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 7] Valid\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH 12\r\na5 OK Searched\r\n", if junk {"\\Junk"} else {""}).into_bytes();
            let original = crate::tests::raw();
            let end = original.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let payload = if junk {
                original.as_slice()
            } else {
                &original[..end]
            };
            let section = if junk { "" } else { "HEADER" };
            response.extend_from_slice(
                format!(
                    "* 1 FETCH (UID 12 FLAGS () RFC822.SIZE {} BODY[{section}] {{{}}}\r\n",
                    original.len(),
                    payload.len()
                )
                .as_bytes(),
            );
            response.extend_from_slice(payload);
            response.extend_from_slice(b")\r\na6 OK Fetched\r\n");
            let commands = Arc::new(Mutex::new(Vec::new()));
            let mut session = imap::Client::new(ImapTranscript {
                responses: Cursor::new(response),
                commands: commands.clone(),
            })
            .login("test", "fixture-only")
            .unwrap();
            assert_eq!(sync_imap(&store, &a, &mut session).unwrap(), 1);
            let written = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
            assert!(written.contains("EXAMINE"));
            assert!(store.has_source(&a.id, folder, "7:12").unwrap());
            assert_eq!(
                written.contains("BODY.PEEK[]"),
                junk,
                "commands:\n{written}"
            );
            assert_eq!(
                written.contains("BODY.PEEK[HEADER]")
                    || written.contains("BODY.PEEK[HEADER.FIELDS"),
                !junk,
                "commands:\n{written}"
            );
            let mut q = crate::tests::query();
            q.view = "inbox".into();
            let mail = store.snapshot(&q).unwrap().messages.remove(0);
            assert_eq!(mail.saved_locally, junk);
            if junk {
                assert_eq!(store.message_raw(&mail).unwrap(), original);
            } else {
                assert!(mail.body.is_empty());
                assert_eq!(mail.size, original.len() as u64);
            }
        }
    }
    #[test]
    fn folder_full_retention_fetches_complete_mime_under_online_account_default() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path().into()).unwrap();
        let mut a = crate::tests::account();
        a.save_locally = false;
        store.save_account(&a).unwrap();
        store
            .db()
            .unwrap()
            .execute("INSERT INTO folder_retention VALUES(?1,'INBOX',1)", [&a.id])
            .unwrap();
        let raw = crate::tests::raw();
        let (result, commands) = imap_round(&store, Some(7), "", Some(12), Some(&raw));
        assert_eq!(result.unwrap(), 1);
        assert!(commands.contains("BODY.PEEK[]"));
        assert!(!commands.contains("BODY.PEEK[HEADER]"));
        let mail = store
            .snapshot(&crate::tests::query())
            .unwrap()
            .messages
            .remove(0);
        assert!(mail.saved_locally);
        assert_eq!(store.message_raw(&mail).unwrap(), raw);
        assert!(!store.account(&a.id).unwrap().save_locally);
    }
    #[test]
    fn empty_status_attributes_keep_connection_and_archive_nonempty_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let raw = crate::tests::raw();
        let status = "* STATUS INBOX ()\r\na6 OK STATUS completed\r\n";
        let (result, commands) = imap_round(&store, None, status, Some(7), Some(&raw));
        assert_eq!(result.unwrap(), 1);
        assert!(commands.contains("UID FETCH"));
        assert_eq!(
            imap_round(&store, None, status, Some(7), Some(&raw))
                .0
                .unwrap(),
            0
        );
        assert_eq!(store.snapshot(&crate::tests::query()).unwrap().matched, 1);
    }

    #[test]
    fn empty_mailbox_does_not_query_unsupported_status() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let (result, commands) = imap_round(
            &store,
            None,
            "* STATUS INBOX ()\r\na6 OK STATUS completed\r\n",
            None,
            None,
        );
        assert_eq!(result.unwrap(), 0);
        assert!(commands.contains("UID SEARCH ALL"));
        assert!(!commands.contains("STATUS"));
    }

    #[test]
    fn status_clearing_selection_is_reopened_even_when_status_is_unsupported() {
        for unsupported in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::new(dir.path().into()).unwrap();
            let account = crate::tests::account();
            store.save_account(&account).unwrap();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(socket);
                let mut selected = false;
                let mut commands = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    commands.push(line.trim().to_owned());
                    let tag = line.split_whitespace().next().unwrap();
                    let response = if line.contains("LOGIN") {
                        format!("{tag} OK Login completed\r\n").into_bytes()
                    } else if line.contains("CAPABILITY") {
                        format!("* CAPABILITY IMAP4rev1\r\n{tag} OK Capabilities\r\n").into_bytes()
                    } else if line.contains("LIST") {
                        format!("* LIST () \"/\" \"INBOX\"\r\n{tag} OK List completed\r\n")
                            .into_bytes()
                    } else if line.contains("EXAMINE") {
                        selected = true;
                        format!("* 1 EXISTS\r\n{tag} OK [READ-ONLY] Opened\r\n").into_bytes()
                    } else if line.contains("STATUS") {
                        selected = false;
                        if unsupported {
                            format!("{tag} NO STATUS unsupported\r\n").into_bytes()
                        } else {
                            format!(
                                "* STATUS INBOX (UIDVALIDITY 7)\r\n{tag} OK STATUS completed\r\n"
                            )
                            .into_bytes()
                        }
                    } else if !selected {
                        format!("{tag} NO Need to SELECT first!\r\n").into_bytes()
                    } else if line.contains("UID SEARCH") {
                        format!("* SEARCH 8\r\n{tag} OK SEARCH completed\r\n").into_bytes()
                    } else if line.contains("UID FETCH") {
                        let raw = crate::tests::raw();
                        let mut response = format!(
                            "* 1 FETCH (UID 8 FLAGS () RFC822.SIZE {} BODY[] {{{}}}\r\n",
                            raw.len(),
                            raw.len()
                        )
                        .into_bytes();
                        response.extend(raw);
                        response.extend(format!(")\r\n{tag} OK FETCH completed\r\n").as_bytes());
                        response
                    } else {
                        panic!("unexpected test command");
                    };
                    reader.get_mut().write_all(&response).unwrap();
                }
                commands
            });
            let socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut session = imap::Client::new(socket)
                .login("test", "fixture-only")
                .unwrap();
            assert_eq!(sync_imap(&store, &account, &mut session).unwrap(), 1);
            drop(session);
            let commands = server.join().unwrap();
            let status = commands
                .iter()
                .position(|command| command.contains("STATUS"))
                .unwrap();
            assert!(commands[status + 1].contains("EXAMINE \"INBOX\""));
            assert!(!commands
                .iter()
                .any(|command| command.contains("CLOSE") || command.contains("STORE")));
            assert_eq!(store.snapshot(&crate::tests::query()).unwrap().matched, 1);
        }
    }

    #[test]
    fn inbox_notification_never_opens_or_downloads_historical_folders() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stream = ImapTranscript {
            responses: Cursor::new(b"a1 OK Logged in\r\n* CAPABILITY IMAP4rev1\r\na2 OK Capabilities\r\n* LIST () \"/\" \"Archive\"\r\n* LIST () \"/\" \"INBOX\"\r\na3 OK Listed\r\n* 0 EXISTS\r\na4 OK [READ-ONLY] Opened\r\n* SEARCH\r\na5 OK Searched\r\n".to_vec()),
            commands: commands.clone(),
        };
        let history_gate =
            crate::sync_control::folder_gate(&store.root, &account.id, "Archive").unwrap();
        let _history = history_gate.lock().unwrap();
        let mut session = imap::Client::new(stream)
            .login("test", "fixture-only")
            .unwrap();
        assert_eq!(
            sync_imap_scope(&store, &account, &mut session, &|| {}, Some("INBOX")).unwrap(),
            0
        );
        let commands = String::from_utf8(commands.lock().unwrap().clone()).unwrap();
        assert!(commands.contains("EXAMINE \"INBOX\""));
        assert!(!commands.contains("EXAMINE \"Archive\""));
        assert_eq!(store.remote_folders(Some(&account.id)).unwrap().len(), 2);
    }

    #[test]
    fn missing_examine_validity_uses_status_and_keeps_incremental_sync() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let raw = crate::tests::raw();
        let status = "* STATUS INBOX (UIDVALIDITY 4321)\r\na6 OK STATUS completed\r\n";
        let (result, commands) = imap_round(&store, None, status, Some(7), Some(&raw));
        assert_eq!(result.unwrap(), 1);
        assert!(store.has_source("test-account", "INBOX", "4321:7").unwrap());
        assert!(commands.contains("STATUS \"INBOX\" (UIDVALIDITY)"));
        let (result, commands) = imap_round(&store, None, status, Some(7), None);
        assert_eq!(result.unwrap(), 0);
        assert!(commands.contains("UID FETCH 7 (UID FLAGS)"));
        assert!(!commands.contains("BODY.PEEK"));
    }

    #[test]
    fn normal_validity_remains_incremental_and_rollover_preserves_one_archive() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let raw = crate::tests::raw();
        let (result, commands) = imap_round(&store, Some(100), "", Some(7), Some(&raw));
        assert_eq!(result.unwrap(), 1);
        assert!(!commands.contains(" STATUS "));
        assert_eq!(
            imap_round(&store, Some(100), "", Some(7), None).0.unwrap(),
            0
        );
        // Server recreates the mailbox: re-fetch even if the UID stays the same.
        let (result, commands) = imap_round(&store, Some(101), "", Some(7), Some(&raw));
        assert_eq!(result.unwrap(), 0);
        assert!(commands.contains("UID FETCH"));
        assert_eq!(store.snapshot(&crate::tests::query()).unwrap().matched, 1);
        assert!(store.has_source("test-account", "INBOX", "101:7").unwrap());
    }

    #[test]
    fn absent_or_zero_validity_refetches_deduplicates_and_handles_uid_reuse() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        let raw = crate::tests::raw();
        let no_status = "a6 NO STATUS unsupported\r\n";
        assert_eq!(
            imap_round(&store, None, no_status, Some(7), Some(&raw))
                .0
                .unwrap(),
            1
        );
        let zero_status = "* STATUS INBOX (UIDVALIDITY 0)\r\na6 OK STATUS completed\r\n";
        let (result, commands) = imap_round(&store, Some(0), zero_status, Some(7), Some(&raw));
        assert_eq!(result.unwrap(), 0);
        assert!(commands.contains("BODY.PEEK[]"));
        assert!(!commands.contains(" STORE "));
        assert!(!commands.contains("EXPUNGE"));
        // Same UID can identify different content when the namespace is unknown.
        let changed = String::from_utf8(raw.clone())
            .unwrap()
            .replace("Project invoice", "New invoice")
            .into_bytes();
        assert_eq!(
            imap_round(&store, None, no_status, Some(7), Some(&changed))
                .0
                .unwrap(),
            1
        );
        let local = store.snapshot(&crate::tests::query()).unwrap();
        assert_eq!(local.matched, 2);
        let mut inbox = crate::tests::query();
        inbox.view = "all".into();
        inbox.remote_folder = "INBOX".into();
        let current = store.snapshot(&inbox).unwrap();
        assert_eq!(current.matched, 1);
        assert_eq!(current.messages[0].subject, "New invoice");
        let old = local
            .messages
            .iter()
            .find(|m| m.subject == "Project invoice")
            .unwrap();
        assert_eq!(archive::read_raw(d.path(), &old.hash).unwrap(), raw);
        assert_eq!(
            imap_round(&store, None, no_status, None, None).0.unwrap(),
            0
        );
        assert_eq!(store.snapshot(&inbox).unwrap().matched, 0);
        assert_eq!(store.snapshot(&crate::tests::query()).unwrap().matched, 2);
    }

    #[test]
    fn status_from_another_mailbox_cannot_set_inbox_namespace() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let raw = crate::tests::raw();
        let status = "* STATUS Archive (UIDVALIDITY 9876)\r\na6 OK STATUS completed\r\n";
        assert_eq!(
            imap_round(&store, None, status, Some(7), Some(&raw))
                .0
                .unwrap(),
            1
        );
        assert!(!store.has_source("test-account", "INBOX", "9876:7").unwrap());
        assert!(store
            .has_source(
                "test-account",
                "INBOX",
                &format!("content:7:{}", archive::digest(&raw))
            )
            .unwrap());
    }

    #[test]
    fn status_transport_failure_preserves_existing_inbox_and_archive() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let account = crate::tests::account();
        store.save_account(&account).unwrap();
        store
            .ingest(&account, "INBOX", "100:7", &crate::tests::raw(), false)
            .unwrap();
        let (result, commands) = imap_round(&store, None, "* BYE disconnected\r\n", Some(7), None);
        assert!(result.unwrap_err().contains("INBOX"));
        assert!(!commands.contains("UID FETCH"));
        let mut inbox = crate::tests::query();
        inbox.view = "all".into();
        assert_eq!(store.snapshot(&inbox).unwrap().matched, 1);
        assert_eq!(store.snapshot(&crate::tests::query()).unwrap().matched, 1);
    }

    #[test]
    fn malformed_command_tag_cannot_kill_sync_worker_or_poison_its_gate() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let gate = Mutex::new(());
        {
            let _guard = gate.lock().unwrap();
            let (result, _) = imap_round(&store, None, "a99 OK wrong tag\r\n", Some(7), None);
            assert!(result.unwrap_err().contains("查询 UIDVALIDITY"));
        }
        assert!(gate.try_lock().is_ok());
        assert_eq!(
            imap_round(&store, Some(100), "", Some(7), Some(&crate::tests::raw()))
                .0
                .unwrap(),
            1
        );
    }

    #[test]
    fn complete_literal_with_inaccurate_metadata_archives_exact_body_and_attachment() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::new(d.path().into()).unwrap();
        let raw = crate::tests::raw();
        let (result, _) =
            imap_round_with_size(&store, Some(100), "", Some(7), Some(&raw), Some(9999));
        assert_eq!(result.unwrap(), 1);
        let saved = store
            .snapshot(&crate::tests::query())
            .unwrap()
            .messages
            .remove(0);
        assert_eq!(archive::read_raw(d.path(), &saved.hash).unwrap(), raw);
        let detail = store.detail(&saved.id).unwrap();
        assert_eq!(
            archive::attachment(&raw, detail.attachments[0].index).unwrap(),
            b"invoice content"
        );
        assert!(store
            .snapshot(&crate::tests::query())
            .unwrap()
            .logs
            .iter()
            .any(|l| l.contains("9999")));
    }

    #[test]
    fn incomplete_partial_or_missing_fetch_body_is_rejected() {
        assert!(parse_full_fetch(b"* 1 FETCH (UID 7 BODY[] {999}\r\nshort", 7).is_err());
        assert!(parse_full_fetch(b"* 1 FETCH (UID 7 BODY[]<0> {5}\r\nshort)\r\n", 7).is_err());
        assert!(parse_full_fetch(b"* 1 FETCH (UID 7 BODY[TEXT] {5}\r\nshort)\r\n", 7).is_err());
        assert!(parse_full_fetch(b"* 1 FETCH (UID 8 BODY[] {5}\r\nshort)\r\n", 7).is_err());
    }
    #[test]
    fn pop_dot_stuff_and_truncation() {
        let mut r = std::io::Cursor::new(b"hello\r\n..dot\r\n.\r\n");
        assert_eq!(pop_multiline(&mut r).unwrap(), b"hello\r\n.dot\r\n");
        assert!(pop_multiline(&mut std::io::Cursor::new(b"unfinished")).is_err());
    }
}

fn internal_dates(response: &[u8]) -> Result<Vec<(u32, String)>> {
    let mut remaining = response;
    let mut out = Vec::new();
    while !remaining.is_empty() {
        let (rest, response) =
            imap_proto::parse_response(remaining).map_err(|_| "服务器日期响应无效")?;
        remaining = rest;
        if let imap_proto::Response::Fetch(_, attributes) = response {
            let uid = attributes.iter().find_map(|a| {
                if let imap_proto::AttributeValue::Uid(v) = a {
                    Some(*v)
                } else {
                    None
                }
            });
            let date = attributes.iter().find_map(|a| {
                if let imap_proto::AttributeValue::InternalDate(v) = a {
                    Some(*v)
                } else {
                    None
                }
            });
            if let (Some(uid), Some(date)) = (uid, date) {
                if let Ok(date) = chrono::DateTime::parse_from_str(date, "%d-%b-%Y %H:%M:%S %z") {
                    out.push((uid, date.to_rfc3339()));
                }
            }
        }
    }
    Ok(out)
}
fn parse_header_fetch(response: &[u8], uid: u32) -> Result<(&[u8], Option<u32>, bool)> {
    let mut remaining = response;
    let mut body = None;
    let mut size = None;
    let mut read = false;
    while !remaining.is_empty() {
        let (rest, response) =
            imap_proto::parse_response(remaining).map_err(|_| "服务器邮件头响应无效")?;
        remaining = rest;
        if let imap_proto::Response::Fetch(_, attributes) = response {
            if !attributes
                .iter()
                .any(|a| matches!(a,imap_proto::AttributeValue::Uid(v) if *v==uid))
            {
                continue;
            }
            for a in attributes {
                match a {
                    imap_proto::AttributeValue::BodySection {
                        data: Some(raw),
                        index: None,
                        section,
                    } => {
                        // Never mistake a requested TEXT snippet for the header.
                        if matches!(
                            section,
                            None | Some(imap_proto::SectionPath::Full(
                                imap_proto::MessageSection::Header
                            ))
                        ) {
                            body = Some(raw);
                        }
                    }
                    imap_proto::AttributeValue::Rfc822Size(v) => size = Some(v),
                    imap_proto::AttributeValue::Flags(flags) => read = flags.contains(&"\\Seen"),
                    _ => {}
                }
            }
        }
    }
    Ok((body.ok_or("服务器未返回邮件头")?, size, read))
}
// Catch protocol-library panics below the caller's folder-lock scope.
fn guard_imap<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(operation))
        .unwrap_or_else(|_| Err("邮件协议库处理响应异常；请重新连接后重试".into()))
}

pub fn folder_list(store: &Store, a: &Account) -> Result<Vec<RemoteFolder>> {
    if a.protocol == "pop3" {
        return Ok(vec![RemoteFolder {
            account_id: a.id.clone(),
            detected_roles: None,
            name: "INBOX".into(),
            display_name: "收件箱".into(),
            delimiter: None,
            selectable: true,
            sync_error: None,
            roles: vec![FolderRole::Inbox],
        }]);
    }
    let secret = auth::credentials(a).map_err(|e| format!("读取或刷新邮箱授权失败：{e}"))?;
    guard_imap(|| {
        let session =
            imap_session(a, &secret).map_err(|e| format!("连接或登录邮件服务器失败：{e}"))?;
        discover_and_cache_folders(store, a, session)
    })
}

fn encode_remote_folder_name(value: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut encoded = String::new();
    let mut run = Vec::<u16>::new();
    let flush = |encoded: &mut String, run: &mut Vec<u16>| {
        if run.is_empty() {
            return;
        }
        let bytes = run.drain(..).flat_map(u16::to_be_bytes).collect::<Vec<_>>();
        let base64 = STANDARD
            .encode(bytes)
            .trim_end_matches('=')
            .replace('/', ",");
        encoded.push('&');
        encoded.push_str(&base64);
        encoded.push('-');
    };
    for character in value.chars() {
        if character.is_ascii() && character != '&' {
            flush(&mut encoded, &mut run);
            encoded.push(character);
        } else if character == '&' {
            flush(&mut encoded, &mut run);
            encoded.push_str("&-");
        } else {
            let mut units = [0_u16; 2];
            run.extend_from_slice(character.encode_utf16(&mut units));
        }
    }
    flush(&mut encoded, &mut run);
    encoded
}

fn validate_remote_folder_target(
    a: &Account,
    cached: &[RemoteFolder],
    value: &str,
    action: &str,
) -> Result<String> {
    if a.protocol != "imap" {
        return Err(format!("POP3 账号不能{action}服务器文件夹"));
    }
    if !a.enabled {
        return Err(format!("请先启用此账号，再{action}服务器文件夹"));
    }
    let display_name = value.trim();
    if display_name.is_empty()
        || display_name.chars().count() > 120
        || display_name.chars().any(char::is_control)
    {
        return Err("请输入 1–120 个字符的服务器文件夹名称".into());
    }
    if display_name.eq_ignore_ascii_case("INBOX") {
        return Err("收件箱由服务器定义，不能重复创建或重命名".into());
    }
    let name = encode_remote_folder_name(display_name);
    let delimiters = cached
        .iter()
        .filter_map(|folder| folder.delimiter.as_deref())
        .filter(|delimiter| !delimiter.is_empty())
        .collect::<std::collections::BTreeSet<_>>();
    for delimiter in &delimiters {
        if name.starts_with(delimiter)
            || name.ends_with(delimiter)
            || name.split(delimiter).any(|part| part.trim().is_empty())
        {
            return Err("服务器文件夹名称不能包含空层级".into());
        }
    }
    if cached
        .iter()
        .any(|folder| folder.name.eq_ignore_ascii_case(&name))
    {
        return Err("服务器已有同名文件夹".into());
    }
    Ok(name)
}

fn validate_remote_folder_name(
    a: &Account,
    cached: &[RemoteFolder],
    value: &str,
) -> Result<String> {
    validate_remote_folder_target(a, cached, value, "创建")
}

fn validate_existing_remote_folder<'a>(
    a: &Account,
    cached: &'a [RemoteFolder],
    value: &str,
    action: &str,
) -> Result<&'a RemoteFolder> {
    if a.protocol != "imap" {
        return Err(format!("POP3 账号不能{action}服务器文件夹"));
    }
    if !a.enabled {
        return Err(format!("请先启用此账号，再{action}服务器文件夹"));
    }
    let folder = cached
        .iter()
        .find(|folder| folder.name == value)
        .ok_or_else(|| "服务器目录中未找到该文件夹，请刷新后重试".to_string())?;
    if !folder.selectable {
        return Err(format!("该服务器文件夹不可选，不能{action}"));
    }
    if folder.name.eq_ignore_ascii_case("INBOX") || !folder.roles.is_empty() {
        return Err("收件箱和特殊文件夹由服务器管理，不能重命名或删除".into());
    }
    Ok(folder)
}

pub fn create_remote_folder(
    store: &Store,
    account: &Account,
    value: &str,
) -> Result<Vec<RemoteFolder>> {
    let cached = store.remote_folders(Some(&account.id))?;
    let name = validate_remote_folder_name(account, &cached, value)?;
    let secret =
        auth::credentials(account).map_err(|error| format!("读取或刷新邮箱授权失败：{error}"))?;
    guard_imap(|| {
        let mut session = imap_session(account, &secret)
            .map_err(|error| format!("连接或登录邮件服务器失败：{error}"))?;
        match session.create(&name) {
            Ok(()) => {
                // The cached directory can be stale while another client
                // creates folders. Replace it with a real LIST result instead
                // of inserting the new folder into an old snapshot.
                let folders = discover_remote_folders(&account.id, &mut session)
                    .map_err(|error| format!("文件夹已创建，但刷新服务器目录失败：{error}"))?;
                drop(session);
                if !store.account(&account.id)?.same_connection(account) {
                    return Err("文件夹已创建，但账号连接配置已变化；请重新加载目录".into());
                }
                store.save_remote_folders(&account.id, &folders)?;
                store.log(&format!("{} 已创建服务器文件夹“{}”", account.email, name))?;
                store.remote_folders(Some(&account.id))
            }
            Err(imap::error::Error::No(message) | imap::error::Error::Bad(message)) => {
                Err(format!("服务器拒绝创建文件夹：{message}"))
            }
            Err(error) => {
                // CREATE is not safe to replay after an uncertain transport
                // result. Reconnect once only to observe whether it exists.
                drop(session);
                let mut check = imap_session(account, &secret)
                    .map_err(|_| "创建结果未确认，未自动重试；请重新加载服务器目录".to_string())?;
                let folders = discover_remote_folders(&account.id, &mut check)
                    .map_err(|_| "创建结果未确认，未自动重试；请重新加载服务器目录".to_string())?;
                drop(check);
                if folders
                    .iter()
                    .any(|folder| folder.name.eq_ignore_ascii_case(&name))
                {
                    if store.account(&account.id)?.same_connection(account) {
                        store.save_remote_folders(&account.id, &folders)?;
                    }
                    store.remote_folders(Some(&account.id))
                } else {
                    Err(format!(
                        "创建文件夹结果未确认（{error}），未自动重试；请重新加载目录后核对"
                    ))
                }
            }
        }
    })
}

pub fn rename_remote_folder(
    store: &Store,
    account: &Account,
    folder_name: &str,
    value: &str,
) -> Result<Vec<RemoteFolder>> {
    let cached = store.remote_folders(Some(&account.id))?;
    let source = validate_existing_remote_folder(account, &cached, folder_name, "重命名")?;
    let siblings = cached
        .iter()
        .filter(|folder| folder.name != source.name)
        .cloned()
        .collect::<Vec<_>>();
    let name = validate_remote_folder_target(account, &siblings, value, "重命名")?;
    if name == source.name {
        return Err("新名称与当前名称相同".into());
    }
    let source_name = source.name.clone();
    let secret =
        auth::credentials(account).map_err(|error| format!("读取或刷新邮箱授权失败：{error}"))?;
    guard_imap(|| {
        let mut session = imap_session(account, &secret)
            .map_err(|error| format!("连接或登录邮件服务器失败：{error}"))?;
        match session.rename(&source_name, &name) {
            Ok(()) => {
                let folders = discover_remote_folders(&account.id, &mut session)
                    .map_err(|error| format!("文件夹已重命名，但刷新服务器目录失败：{error}"))?;
                drop(session);
                if !store.account(&account.id)?.same_connection(account) {
                    return Err("文件夹已重命名，但账号连接配置已变化；请重新加载目录".into());
                }
                store.save_remote_folders(&account.id, &folders)?;
                store.log(&format!(
                    "{} 已将服务器文件夹“{}”重命名为“{}”",
                    account.email,
                    crate::remote::display_name(&source_name),
                    crate::remote::display_name(&name)
                ))?;
                store.remote_folders(Some(&account.id))
            }
            Err(imap::error::Error::No(message) | imap::error::Error::Bad(message)) => {
                Err(format!("服务器拒绝重命名文件夹：{message}"))
            }
            Err(error) => {
                // RENAME is not safe to replay after an uncertain transport
                // result. Reconnect once only to observe the resulting names.
                drop(session);
                let mut check = imap_session(account, &secret).map_err(|_| {
                    "重命名结果未确认，未自动重试；请重新加载服务器目录".to_string()
                })?;
                let folders = discover_remote_folders(&account.id, &mut check).map_err(|_| {
                    "重命名结果未确认，未自动重试；请重新加载服务器目录".to_string()
                })?;
                drop(check);
                if !store.account(&account.id)?.same_connection(account) {
                    return Err("重命名结果未确认，且账号连接配置已变化；请重新加载目录".into());
                }
                let source_exists = folders.iter().any(|folder| folder.name == source_name);
                let target_exists = folders.iter().any(|folder| folder.name == name);
                store.save_remote_folders(&account.id, &folders)?;
                if target_exists && !source_exists {
                    store.log(&format!(
                        "{} 已将服务器文件夹“{}”重命名为“{}”（重连后确认）",
                        account.email,
                        crate::remote::display_name(&source_name),
                        crate::remote::display_name(&name)
                    ))?;
                    store.remote_folders(Some(&account.id))
                } else {
                    Err(format!(
                        "重命名文件夹结果未确认（{error}），未自动重试；请重新加载目录后核对"
                    ))
                }
            }
        }
    })
}

pub fn delete_remote_folder(
    store: &Store,
    account: &Account,
    folder_name: &str,
) -> Result<Vec<RemoteFolder>> {
    let cached = store.remote_folders(Some(&account.id))?;
    let source = validate_existing_remote_folder(account, &cached, folder_name, "删除")?;
    let source_name = source.name.clone();
    let secret =
        auth::credentials(account).map_err(|error| format!("读取或刷新邮箱授权失败：{error}"))?;
    guard_imap(|| {
        let mut session = imap_session(account, &secret)
            .map_err(|error| format!("连接或登录邮件服务器失败：{error}"))?;
        match session.delete(&source_name) {
            Ok(()) => {
                let folders = discover_remote_folders(&account.id, &mut session)
                    .map_err(|error| format!("文件夹已删除，但刷新服务器目录失败：{error}"))?;
                drop(session);
                if !store.account(&account.id)?.same_connection(account) {
                    return Err("文件夹已删除，但账号连接配置已变化；请重新加载目录".into());
                }
                store.save_remote_folders(&account.id, &folders)?;
                store.log(&format!(
                    "{} 已删除服务器文件夹“{}”",
                    account.email,
                    crate::remote::display_name(&source_name)
                ))?;
                store.remote_folders(Some(&account.id))
            }
            Err(imap::error::Error::No(message) | imap::error::Error::Bad(message)) => {
                Err(format!("服务器拒绝删除文件夹：{message}"))
            }
            Err(error) => {
                // DELETE is also unsafe to replay. Observe the directory
                // instead of issuing a second destructive command.
                drop(session);
                let mut check = imap_session(account, &secret)
                    .map_err(|_| "删除结果未确认，未自动重试；请重新加载服务器目录".to_string())?;
                let folders = discover_remote_folders(&account.id, &mut check)
                    .map_err(|_| "删除结果未确认，未自动重试；请重新加载服务器目录".to_string())?;
                drop(check);
                if !store.account(&account.id)?.same_connection(account) {
                    return Err("删除结果未确认，且账号连接配置已变化；请重新加载目录".into());
                }
                let source_exists = folders.iter().any(|folder| folder.name == source_name);
                store.save_remote_folders(&account.id, &folders)?;
                if !source_exists {
                    store.log(&format!(
                        "{} 已删除服务器文件夹“{}”（重连后确认）",
                        account.email,
                        crate::remote::display_name(&source_name)
                    ))?;
                    store.remote_folders(Some(&account.id))
                } else {
                    Err(format!(
                        "删除文件夹结果未确认（{error}），未自动重试；请重新加载目录后核对"
                    ))
                }
            }
        }
    })
}

fn discover_and_cache_folders<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    mut session: imap::Session<T>,
) -> Result<Vec<RemoteFolder>> {
    let folders = discover_remote_folders(&a.id, &mut session)
        .map_err(|e| format!("获取服务器文件夹失败：{e}"))?;
    // This is a dedicated read-only LIST connection. Once the tagged result
    // is complete, close it without another network round trip; a delayed or
    // absent LOGOUT receipt must not hold up or discard the valid directory.
    drop(session);
    if !store.account(&a.id)?.same_connection(a) {
        return Err("账号连接配置已变化，请重新加载文件夹".into());
    }
    store
        .save_remote_folders(&a.id, &folders)
        .map_err(|e| format!("保存文件夹目录失败：{e}"))?;
    store.remote_folders(Some(&a.id))
}
pub fn sync_folder(store: &Store, a: &Account, folder: &str) -> Result<u32> {
    sync_folder_with_updates(store, a, folder, || {})
}

/// One preview sweep's facts. Logged as one line; never per message.
#[derive(Debug, Default)]
pub(crate) struct PreviewOutcome {
    pub requested: usize,
    pub filled: u32,
    pub unreadable: u32,
    pub unanswered: u32,
    pub updated: Vec<(String, String)>,
}

/// 进程内只允许一个预览补全在跑：它会另开一条 IMAP 连接并写库，两个窗口或
/// 两次轮询同时进来只会互相抢连接和写锁。拿到 CAS 才执行，退出（含 panic
/// unwind）自动释放。
static PREVIEW_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct PreviewBusy;
impl PreviewBusy {
    fn acquire() -> Option<Self> {
        use std::sync::atomic::Ordering;
        PREVIEW_BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for PreviewBusy {
    fn drop(&mut self) {
        PREVIEW_BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// 2048 字节首轮可直接跨过 3 层嵌套 multipart 头与 base64 前导，不够再看 8192。
const PREVIEW_SLICE_PASSES: [usize; 2] = [2048, 8192];
/// 批答漏掉 UID 时才逐封重问，最多问这么多封；服务端明确应答过、只是没有
/// 可读正文的邮件绝不逐封重问——那正是旧实现「请求 20 封／应答 80 条／
/// 0 封补上」的来源。
const PREVIEW_SINGLE_RETRY_CAP: usize = 8;

fn preview_fetch_query(slice: usize) -> String {
    // 同时索取 CONTENT-TYPE 头：BODY[TEXT] 不带 charset，纯 8bit 中文/土耳其
    // 正文只能靠这个头解码。
    format!("(UID BODY.PEEK[HEADER.FIELDS (CONTENT-TYPE)] BODY.PEEK[TEXT]<0.{slice}>)")
}

/// 对已经 EXAMINE 过的会话补一批预览。公共入口负责开连接、拿文件夹闸门和
/// 退避过滤；夹具直接调用这里，不碰 Keychain、不发真实邮件。
pub(crate) fn backfill_pending_with_session<T: std::io::Read + Write>(
    store: &Store,
    a: &Account,
    session: &mut imap::Session<T>,
    folder: &str,
    pending: &[(String, String)],
) -> Result<PreviewOutcome> {
    let mut outcome = PreviewOutcome {
        requested: pending.len(),
        ..Default::default()
    };
    if pending.is_empty() {
        return Ok(outcome);
    }
    let mut by_uid: std::collections::HashMap<u32, Vec<&str>> = std::collections::HashMap::new();
    let mut remote_to_mail_id: std::collections::HashMap<&str, &str> =
        std::collections::HashMap::new();
    for (remote, mail_id) in pending {
        if !mail_id.is_empty() {
            remote_to_mail_id.insert(remote.as_str(), mail_id.as_str());
        }
        if let Some(uid) = remote
            .rsplit(':')
            .next()
            .and_then(|u| u.parse::<u32>().ok())
        {
            by_uid.entry(uid).or_default().push(remote.as_str());
        }
    }
    if by_uid.is_empty() {
        return Ok(outcome);
    }
    // remote_id -> preview，全部 FETCH 结束后一次性写库。不在 FETCH 循环里
    // 开连接/写库：那正是旧实现把 0.3 秒的列表查询拖到 3–12 秒的原因。
    let mut filled: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    // 服务端确实答回了正文（BODY[TEXT] 属性）的 UID。只答了 UID/FLAGS 而
    // 没有正文属性的，算未应答：可能是批答丢属性，需要逐封重问一次。
    let mut answered: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for slice in PREVIEW_SLICE_PASSES {
        let uids: Vec<u32> = by_uid
            .iter()
            .filter(|(uid, remotes)| {
                let _ = uid;
                remotes.iter().any(|remote| !filled.contains_key(*remote))
            })
            .map(|(uid, _)| *uid)
            .collect();
        if uids.is_empty() {
            break;
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let query = preview_fetch_query(slice);
        // 传输/协议错误不逐封硬闯：整轮交给退避，下一轮再试。
        let Ok(fetches) = session.uid_fetch(&set, query.as_str()) else {
            break;
        };
        for fetch in fetches.iter() {
            let Some(uid) = fetch.uid else { continue };
            let Some(remotes) = by_uid.get(&uid) else {
                continue;
            };
            if fetch.text().is_some() {
                answered.insert(uid);
            }
            let hint = fetch.header().and_then(charset_from_header);
            let Some(preview) = snippet_of_hinted(fetch, hint) else {
                continue;
            };
            let preview = Store::tidy_preview(&preview);
            if preview.is_empty() {
                continue;
            }
            for remote in remotes.iter().copied() {
                if !filled.contains_key(remote) {
                    filled.insert(remote.to_string(), preview.clone());
                }
            }
        }
    }
    // 批答偶尔不带 UID 属性，那种邮件逐封重问一次即可；单封请求不依赖 UID
    // 归属，服务端一定会答到这一封上。
    let unanswered: Vec<u32> = by_uid
        .keys()
        .copied()
        .filter(|uid| !answered.contains(uid))
        .take(PREVIEW_SINGLE_RETRY_CAP)
        .collect();
    for uid in unanswered {
        let remotes: Vec<&str> = by_uid
            .get(&uid)
            .map(|list| {
                list.iter()
                    .copied()
                    .filter(|remote| !filled.contains_key(*remote))
                    .collect()
            })
            .unwrap_or_default();
        if remotes.is_empty() {
            continue;
        }
        let Ok(fetches) = session.uid_fetch(uid.to_string(), preview_fetch_query(4096).as_str())
        else {
            continue;
        };
        for fetch in fetches.iter() {
            if fetch.text().is_some() {
                answered.insert(uid);
            }
            let hint = fetch.header().and_then(charset_from_header);
            let Some(preview) = snippet_of_hinted(fetch, hint) else {
                continue;
            };
            let preview = Store::tidy_preview(&preview);
            if preview.is_empty() {
                continue;
            }
            for remote in &remotes {
                if !filled.contains_key(*remote) {
                    filled.insert((*remote).to_string(), preview.clone());
                }
            }
        }
    }
    let now = chrono::Utc::now();
    let mut db = store.db()?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let mut written: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (remote, preview) in &filled {
        if Store::set_preview_in(&tx, &a.id, folder, remote, preview)? {
            written.insert(remote.clone());
            outcome.filled += 1;
            let resolved_id = remote_to_mail_id
                .get(remote.as_str())
                .map(|id| (*id).to_string())
                .or_else(|| {
                    tx.query_row(
                        "SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3 LIMIT 1",
                        rusqlite::params![a.id, folder, remote],
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
                });
            if let Some(mail_id) = resolved_id {
                outcome.updated.push((mail_id, preview.clone()));
            }
        }
    }
    // 没写进去的都是「服务端答了但给不出可读正文」（退避 5 分钟起）或
    // 「服务器根本没答」（退避 1 分钟起）。同一事务批量记，日志只汇总一行。
    for (uid, remotes) in &by_uid {
        for remote in remotes {
            if written.contains(*remote) {
                continue;
            }
            let kind = if answered.contains(uid) {
                "empty"
            } else {
                "error"
            };
            crate::preview_backoff::record_miss_in(&tx, &a.id, folder, remote, kind, now)?;
            if kind == "empty" {
                outcome.unreadable += 1;
            } else {
                outcome.unanswered += 1;
            }
        }
    }
    tx.commit().map_err(err)?;
    Ok(outcome)
}

/// 进程内去重汇总「无可读正文 / 0 补全」日志，避免同一文件夹反复刷屏；
/// 10 分钟窗口内相同空结果静默合并计数，窗口期满或补出新预览时一次汇总落盘。
fn should_emit_preview_outcome_log(
    root: &std::path::Path,
    folder: &str,
    outcome: &PreviewOutcome,
    now_secs: u64,
) -> Option<u32> {
    if outcome.requested == 0 {
        return None;
    }
    #[derive(Hash, PartialEq, Eq)]
    struct Key {
        root: std::path::PathBuf,
        folder: String,
    }
    struct State {
        last_logged_at: u64,
        last_sig: (usize, u32, u32),
        suppressed: u32,
    }
    static LOG_DEDUP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<Key, State>>> =
        std::sync::OnceLock::new();
    const SUPPRESS_WINDOW_SECS: u64 = 600;
    let map = LOG_DEDUP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let key = Key {
        root: root.to_path_buf(),
        folder: folder.to_string(),
    };
    let sig = (outcome.requested, outcome.unreadable, outcome.unanswered);
    if outcome.filled > 0 {
        let suppressed = guard.remove(&key).map(|s| s.suppressed).unwrap_or(0);
        return Some(suppressed);
    }
    match guard.get_mut(&key) {
        Some(state)
            if state.last_sig == sig
                && now_secs.saturating_sub(state.last_logged_at) < SUPPRESS_WINDOW_SECS =>
        {
            state.suppressed = state.suppressed.saturating_add(1);
            None
        }
        Some(state) => {
            let suppressed = std::mem::take(&mut state.suppressed);
            state.last_logged_at = now_secs;
            state.last_sig = sig;
            Some(suppressed)
        }
        None => {
            if guard.len() >= 128 {
                guard.clear();
            }
            guard.insert(
                key,
                State {
                    last_logged_at: now_secs,
                    last_sig: sig,
                    suppressed: 0,
                },
            );
            Some(0)
        }
    }
}

fn log_preview_outcome(store: &Store, folder: &str, outcome: &PreviewOutcome) {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Some(suppressed) = should_emit_preview_outcome_log(&store.root, folder, outcome, now_secs)
    else {
        return;
    };
    let suffix = if suppressed > 0 {
        format!("，已合并同类重复 {suppressed} 次")
    } else {
        String::new()
    };
    let _ = store.log(&format!(
        "文件夹「{folder}」预览补全：待补 {} 封，补上 {} 封，无正文 {} 封，未应答 {} 封（已按退避重试{suffix}）",
        outcome.requested, outcome.filled, outcome.unreadable, outcome.unanswered
    ));
}

/// Fill the list previews for the newest messages of one folder *right now*.
///
/// The background sweep walks UIDs from the start and is capped per round, so a
/// 70k-message archive shows blank rows for days. The UI calls this when a
/// folder is opened (and while scrolling) so the rows on screen get their text
/// in one round trip. Only empty previews are touched, failures are recorded in
/// the persistent retry ledger instead of being refetched every round, and the
/// folder gate is taken with `try_lock`: while sync owns this folder the call
/// returns 0 immediately without opening a second IMAP connection.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBackfillResult {
    pub filled: u32,
    /// "filled" | "no_pending" | "no_readable" | "unanswered" | "busy_skipped" | "disabled"
    pub status: String,
}

pub fn backfill_previews_detailed(
    store: &Store,
    a: &Account,
    folder: &str,
    limit: usize,
) -> Result<PreviewBackfillResult> {
    backfill_previews_with_updates(store, a, folder, limit).map(|(res, _)| res)
}

pub fn backfill_previews_with_updates(
    store: &Store,
    a: &Account,
    folder: &str,
    limit: usize,
) -> Result<(PreviewBackfillResult, Vec<(String, String)>)> {
    if !a.enabled || a.protocol != "imap" || limit == 0 {
        return Ok((
            PreviewBackfillResult {
                filled: 0,
                status: "disabled".into(),
            },
            Vec::new(),
        ));
    }
    // 同步在跑的时候不补预览：它会另开一条 IMAP 连接、抢同一条网络和
    // 同一把写锁，把本来 0.5 秒的列表查询拖到 3 秒。明确返回 busy_skipped，
    // 让前端知道本次因忙跳过、下次进入或同步结束后仍可补齐。
    if sync_progress().active || sweep_active() || sync_cancelled() {
        return Ok((
            PreviewBackfillResult {
                filled: 0,
                status: "busy_skipped".into(),
            },
            Vec::new(),
        ));
    }
    let Some(_busy) = PreviewBusy::acquire() else {
        return Ok((
            PreviewBackfillResult {
                filled: 0,
                status: "busy_skipped".into(),
            },
            Vec::new(),
        ));
    };
    let gate = crate::sync_control::folder_gate(&store.root, &a.id, folder)?;
    let Ok(_folder_guard) = gate.try_lock() else {
        // 同步或另一个补全正在读这个文件夹：跳过，等下一轮。
        return Ok((
            PreviewBackfillResult {
                filled: 0,
                status: "busy_skipped".into(),
            },
            Vec::new(),
        ));
    };
    let pending = store.pending_previews(&a.id, folder, limit)?;
    if pending.is_empty() {
        return Ok((
            PreviewBackfillResult {
                filled: 0,
                status: "no_pending".into(),
            },
            Vec::new(),
        ));
    }
    let secret = crate::auth::credentials(a)?;
    let mut session = imap_session(a, &secret)?;
    examine_verified(&mut session, folder)?;
    let outcome = backfill_pending_with_session(store, a, &mut session, folder, &pending)?;
    best_effort_imap_logout(session);
    log_preview_outcome(store, folder, &outcome);
    let status = if outcome.filled > 0 {
        "filled"
    } else if outcome.unanswered > 0 {
        "unanswered"
    } else {
        "no_readable"
    };
    Ok((
        PreviewBackfillResult {
            filled: outcome.filled,
            status: status.into(),
        },
        outcome.updated,
    ))
}

#[allow(dead_code)]
pub fn backfill_previews(store: &Store, a: &Account, folder: &str, limit: usize) -> Result<u32> {
    backfill_previews_detailed(store, a, folder, limit).map(|r| r.filled)
}

/// 逐文件夹对账：服务器 EXISTS 对比本机存量。
///
/// 只读（EXAMINE），不改任何状态。`limit` 控制最多查多少个文件夹，避免在
/// 有上百个嵌套目录的账号上一次跑十几分钟。
pub fn folder_reconciliation(
    store: &Store,
    a: &Account,
    limit: usize,
) -> Result<Vec<crate::models::FolderRecon>> {
    use crate::models::FolderRecon;
    if a.protocol != "imap" {
        return Ok(Vec::new());
    }
    let local = store.folder_mail_counts(&a.id)?;
    if local.is_empty() {
        return Ok(Vec::new());
    }
    let secret = crate::auth::credentials(a)?;
    let mut session = imap_session(a, &secret)?;
    // 只对账服务器 LIST 里真实存在的文件夹。本地还有「已发送副本」这类虚拟
    // 目录（Sent），拿它去 EXAMINE 会被服务端按别名解析到真正的发件箱
    // （&XfJT0ZAB-），凭空算出 +1501 的差额，看着像丢了一千五百封信。
    let server_names: std::collections::HashSet<String> = match session.list(None, Some("*")) {
        Ok(items) => items.iter().map(|item| item.name().to_string()).collect(),
        Err(_) => std::collections::HashSet::new(),
    };
    let mut out = Vec::new();
    for (folder, count) in local.into_iter().take(limit.max(1)) {
        if !server_names.is_empty() && !server_names.contains(&folder) {
            continue;
        }
        let entry = match examine_verified(&mut session, &folder) {
            Ok(mailbox) => {
                let server = match mailbox.exists {
                    n if n > 0 => n as u64,
                    _ => 0,
                };
                // 对账顺手刷新该夹的精确服务器计数并清理遗留旧键，让侧栏进度条即刻脱离「统计待更新」。
                let _ = store.set_setting(
                    &format!("server-total:{}:{}", a.id, folder),
                    &(mailbox.exists).to_string(),
                );
                let _ = store.clear_setting(&format!("server-total:{folder}"));
                FolderRecon {
                    folder: crate::remote::display_name(&folder),
                    server,
                    local: count as u64,
                    error: None,
                }
            }
            Err(error) => FolderRecon {
                folder: crate::remote::display_name(&folder),
                server: 0,
                local: count as u64,
                error: Some(error.to_string()),
            },
        };
        out.push(entry);
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = session.logout();
    }));
    out.sort_by(|left, right| {
        let dl = left.server.saturating_sub(left.local);
        let dr = right.server.saturating_sub(right.local);
        dr.cmp(&dl).then_with(|| left.folder.cmp(&right.folder))
    });
    Ok(out)
}

#[allow(dead_code)]
pub fn backfill_recent_previews(store: &Store, a: &Account, limit: usize) -> Result<u32> {
    backfill_recent_previews_with_updates(store, a, limit).map(|(filled, _)| filled)
}

pub fn backfill_recent_previews_with_updates(
    store: &Store,
    a: &Account,
    limit: usize,
) -> Result<(u32, Vec<(String, String)>)> {
    if a.protocol != "imap" || limit == 0 {
        return Ok((0, Vec::new()));
    }
    if sync_progress().active || sweep_active() || sync_cancelled() {
        return Ok((0, Vec::new()));
    }
    let Some(_busy) = PreviewBusy::acquire() else {
        return Ok((0, Vec::new()));
    };
    let rows = store.pending_recent_previews(&a.id, limit)?;
    if rows.is_empty() {
        return Ok((0, Vec::new()));
    }
    let mut per_folder: std::collections::HashMap<String, Vec<(String, String)>> =
        std::collections::HashMap::new();
    for (folder, remote) in rows {
        per_folder
            .entry(folder)
            .or_default()
            .push((remote, String::new()));
    }
    // 连接按需打开：所有文件夹都被同步占着时，连一条多余的 IMAP 连接都不开。
    let mut session: Option<imap::Session<crate::imap_trace::TracedStream<TlsStream<TcpStream>>>> =
        None;
    let mut total = PreviewOutcome::default();
    let mut skipped_folders = 0usize;
    let mut failed_folders = 0usize;
    for (folder, batch) in per_folder {
        let gate = crate::sync_control::folder_gate(&store.root, &a.id, &folder)?;
        let Ok(_folder_guard) = gate.try_lock() else {
            skipped_folders += 1;
            continue;
        };
        if session.is_none() {
            let secret = crate::auth::credentials(a)?;
            session = Some(imap_session(a, &secret)?);
        }
        let session = session.as_mut().expect("session opened above");
        if let Err(error) = examine_verified(session, &folder) {
            failed_folders += 1;
            let _ = store.log(&format!("文件夹「{folder}」预览补全失败：{error}"));
            continue;
        }
        match backfill_pending_with_session(store, a, session, &folder, &batch) {
            Ok(outcome) => {
                total.requested += outcome.requested;
                total.filled += outcome.filled;
                total.unreadable += outcome.unreadable;
                total.unanswered += outcome.unanswered;
                total.updated.extend(outcome.updated);
            }
            Err(error) => {
                failed_folders += 1;
                let _ = store.log(&format!("文件夹「{folder}」预览补全失败：{error}"));
            }
        }
    }
    if let Some(session) = session {
        best_effort_imap_logout(session);
    }
    if total.requested > 0 || skipped_folders > 0 || failed_folders > 0 {
        let _ = store.log(&format!(
            "新邮件预览补全：待补 {} 封，补上 {} 封，无正文 {} 封，未应答 {} 封，跳过 {} 个文件夹，失败 {} 个文件夹（已按退避重试）",
            total.requested,
            total.filled,
            total.unreadable,
            total.unanswered,
            skipped_folders,
            failed_folders
        ));
    }
    Ok((total.filled, total.updated))
}

pub fn sync_folder_with_updates(
    store: &Store,
    a: &Account,
    folder: &str,
    updated: impl Fn(),
) -> Result<u32> {
    if a.protocol != "imap" {
        return sync_with_updates(store, a, updated);
    }
    let started = std::time::Instant::now();
    let secret = auth::credentials(a)?;
    let control = Arc::new(ConnectionControl::default());
    let mut session = imap_session_using(a, &secret, Some(&control), |stream| stream)?;
    if folder.eq_ignore_ascii_case("INBOX") {
        let _ = store.log(&format!(
            "{} 收件诊断：连接与认证 {} 毫秒",
            a.email,
            started.elapsed().as_millis()
        ));
    }
    let worker_factory =
        |w_ctrl: &Arc<ConnectionControl>| -> Result<imap::Session<TlsStream<TcpStream>>> {
            imap_session_using(a, &secret, Some(w_ctrl), |stream| stream)
        };
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut count = 0u32;
        sync_imap_scope_controlled_accumulated_parallel(
            store,
            a,
            &mut session,
            &updated,
            Some(folder),
            Some(&control),
            &mut count,
            Some(&worker_factory),
        )?;
        Ok(count)
    }))
    .unwrap_or_else(|_| Err("邮件协议库处理响应异常；已下载的本地存档已保留".into()));
    clear_folder_progress();
    finish_readonly_sync(&mut session, &control, result)
}
fn finish_readonly_sync<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    control: &ConnectionControl,
    result: Result<u32>,
) -> Result<u32> {
    // Both genuine failures and deliberate preemption may leave unread bytes.
    // A successful yield is not permission to send LOGOUT on a stopped socket.
    if result.is_ok() && !control.stopped() {
        let _ = catch_unwind(AssertUnwindSafe(|| session.logout()));
    }
    result
}
/// Inspect a cached directory in a fresh read-only connection. Comparing UID
/// sets with a second fresh INBOX connection diagnoses selection leakage, but
/// overlapping UIDs alone never prove identical messages or authorize removal.
fn inspect_selection<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
) -> Result<(
    crate::folder_health::SelectionEvidence,
    std::collections::HashSet<u32>,
    Option<String>,
)> {
    let mailbox = match examine_verified(session, folder) {
        Ok(m) => m,
        Err(e) if e == MISSING_SELECTION => {
            return Ok((Default::default(), Default::default(), Some(e)))
        }
        Err(e)
            if e.starts_with("No Response:")
                && (e.to_ascii_lowercase().contains("select")
                    || e.to_ascii_lowercase().contains("folder not exist")) =>
        {
            return Ok((
                Default::default(),
                Default::default(),
                Some("服务器拒绝打开此目录；旧来源暂停使用，本地存档保留".into()),
            ));
        }
        Err(e) => return Err(e),
    };
    let ids = match session.uid_search("ALL") {
        Ok(ids) => ids,
        Err(imap::error::Error::No(message))
            if message.to_ascii_lowercase().contains("select")
                || message.to_ascii_lowercase().contains("folder not exist") =>
        {
            return Ok((
                crate::folder_health::SelectionEvidence {
                    exists: Some(mailbox.exists),
                    uid_count: None,
                    inbox_uid_overlap: None,
                },
                Default::default(),
                Some(
                    "服务器未真正打开该目录，拒绝读取邮件编号；旧来源暂停使用，本地存档保留".into(),
                ),
            ));
        }
        Err(e) => return Err(err(e)),
    };
    let mut exists = mailbox.exists;
    for event in session.unsolicited_responses.try_iter() {
        if let imap::types::UnsolicitedResponse::Exists(n) = event {
            exists = n;
        }
    }
    let evidence = crate::folder_health::SelectionEvidence {
        exists: Some(exists),
        uid_count: Some(ids.len()),
        inbox_uid_overlap: None,
    };
    let reason = (exists == 0 && !ids.is_empty()).then(|| INCONSISTENT_SELECTION.to_string());
    Ok((evidence, ids, reason))
}
pub fn probe_folder(
    store: &Store,
    a: &Account,
    folder: &str,
) -> Result<crate::folder_health::SelectionEvidence> {
    if !a.enabled || a.protocol != "imap" {
        return Err("请启用 IMAP 账号后重新核查".into());
    }
    let known = store
        .remote_folders(Some(&a.id))?
        .into_iter()
        .any(|f| f.name == folder && f.selectable);
    if !known {
        return Err("文件夹已不存在或不能存放邮件，请刷新目录".into());
    }
    let gate = crate::sync_control::folder_gate(&store.root, &a.id, folder)?;
    let _guard = gate
        .try_lock()
        .map_err(|_| "此目录正在收取，请稍后重新核查")?;
    let secret = auth::credentials(a)?;
    let (mut evidence, ids, reason) = guard_imap(|| {
        let mut session = imap_session(a, &secret)?;
        let selection = inspect_selection(&mut session, folder)?;
        let _ = session.logout();
        Ok(selection)
    })?;
    if !folder.eq_ignore_ascii_case("INBOX") && evidence.uid_count.is_some() {
        let inbox_gate = crate::sync_control::folder_gate(&store.root, &a.id, "INBOX")?;
        // Never block realtime delivery to run a diagnostic.
        if let Ok(_inbox_guard) = inbox_gate.try_lock() {
            // INBOX overlap is an optional diagnostic.
            if let Ok(overlap) = guard_imap(|| {
                let mut inbox = imap_session(a, &secret)?;
                let (_, inbox_ids, reason) = inspect_selection(&mut inbox, "INBOX")?;
                let _ = inbox.logout();
                Ok(reason
                    .is_none()
                    .then(|| ids.intersection(&inbox_ids).count()))
            }) {
                evidence.inbox_uid_overlap = overlap;
            }
        };
    }
    let current = store.account(&a.id)?;
    if !current.enabled || !current.same_connection(a) {
        return Err("账号已暂停或连接配置已修改，核查结果已忽略".into());
    }
    if let Some(reason) = reason {
        store.isolate_folder(a, folder, &reason, &evidence)?;
    } else if store.folder_isolated_reason(&a.id, folder)?.is_some() {
        store.isolate_folder(
            a,
            folder,
            "只读核查已通过，等待完整收取核对旧来源；本地存档保留",
            &evidence,
        )?;
    }
    let summary = match (evidence.exists, evidence.uid_count) {
        (Some(count), Some(uids)) => format!(
            "服务器报告 {count} 封邮件，返回 {uids} 个邮件编号；{}",
            if count == 0 && uids > 0 {
                "目录响应矛盾，继续隔离"
            } else {
                "旧来源须经完整收取核对"
            }
        ),
        (Some(count), None) => format!("服务器报告 {count} 封邮件，但拒绝查询邮件编号；继续隔离"),
        _ => "服务器未提供可靠的目录信息；继续隔离".into(),
    };
    store.log(&format!("文件夹「{folder}」独立只读核查：{summary}"))?;
    Ok(evidence)
}
struct ReaderPoolEntry {
    account_id: String,
    key: String,
    session: imap::Session<crate::imap_trace::TracedStream<TlsStream<TcpStream>>>,
    folder: Option<String>,
    validity: Option<u32>,
    last_used: std::time::Instant,
}

const READER_POOL_MAX_PER_ACCOUNT: usize = 2;
const READER_POOL_TTL: Duration = Duration::from_secs(90);

fn reader_session_pool() -> &'static Mutex<Vec<ReaderPoolEntry>> {
    static POOL: std::sync::OnceLock<Mutex<Vec<ReaderPoolEntry>>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| Mutex::new(Vec::new()))
}

fn reader_account_key(a: &Account) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        a.id,
        a.incoming_host,
        a.incoming_port,
        a.incoming_tls,
        a.username,
        a.auth,
        a.oauth_client_id
    )
}

fn take_reader_session(a: &Account, preferred_folder: &str) -> Option<ReaderPoolEntry> {
    let key = reader_account_key(a);
    let now = std::time::Instant::now();
    let mut pool = reader_session_pool().lock().ok()?;
    let mut expired = Vec::new();
    let mut i = 0;
    while i < pool.len() {
        if now.duration_since(pool[i].last_used) > READER_POOL_TTL {
            expired.push(pool.swap_remove(i));
        } else {
            i += 1;
        }
    }
    let chosen = pool
        .iter()
        .position(|e| e.key == key && e.folder.as_deref() == Some(preferred_folder))
        .or_else(|| pool.iter().position(|e| e.key == key))
        .map(|pos| pool.remove(pos));
    drop(pool);
    if !expired.is_empty() {
        std::thread::spawn(move || {
            for entry in expired {
                best_effort_imap_logout(entry.session);
            }
        });
    }
    chosen
}

fn return_reader_session(mut entry: ReaderPoolEntry) {
    entry.last_used = std::time::Instant::now();
    let mut dropped: Option<ReaderPoolEntry> = None;
    if let Ok(mut pool) = reader_session_pool().lock() {
        let count = pool.iter().filter(|e| e.key == entry.key).count();
        if count >= READER_POOL_MAX_PER_ACCOUNT {
            if let Some(pos) = pool.iter().position(|e| e.key == entry.key) {
                dropped = Some(pool.remove(pos));
            }
        }
        pool.push(entry);
    } else {
        dropped = Some(entry);
    }
    if let Some(old) = dropped {
        std::thread::spawn(move || best_effort_imap_logout(old.session));
    }
}

/// 清理在线阅读常驻 IMAP 连接池（账号修改/停用/删除或应用退出时调用）。
pub fn clear_reader_sessions(account_id: Option<&str>) {
    let removed: Vec<ReaderPoolEntry> = match reader_session_pool().lock() {
        Ok(mut pool) => {
            if let Some(id) = account_id {
                let mut out = Vec::new();
                let mut i = 0;
                while i < pool.len() {
                    if pool[i].account_id == id {
                        out.push(pool.swap_remove(i));
                    } else {
                        i += 1;
                    }
                }
                out
            } else {
                std::mem::take(&mut *pool)
            }
        }
        Err(_) => Vec::new(),
    };
    if !removed.is_empty() {
        std::thread::spawn(move || {
            for entry in removed {
                best_effort_imap_logout(entry.session);
            }
        });
    }
}

/// 在已建立的只读 IMAP 会话上读取单封在线邮件原文：
/// 若会话已 EXAMINE 在同一文件夹且 UIDVALIDITY 匹配，直接省略 EXAMINE 仅发 1 次 UID FETCH。
pub(crate) fn fetch_remote_uid_with_session<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    examined_folder: &mut Option<String>,
    examined_validity: &mut Option<u32>,
    folder: &str,
    remote: &str,
) -> Result<Vec<u8>> {
    let mut pieces = remote.split(':');
    let first = pieces.next().ok_or("服务器邮件标识无效")?;
    let uid = pieces
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or("服务器邮件标识无效")?;
    let expected_validity: Option<u32> = if first == "content" {
        None
    } else {
        Some(first.parse::<u32>().map_err(|_| "服务器邮件标识无效")?)
    };
    let same_folder = examined_folder.as_deref() == Some(folder);
    let validity_ok = expected_validity.is_none() || *examined_validity == expected_validity;
    if !same_folder || !validity_ok {
        let mailbox = examine_verified(session, folder)?;
        let actual_validity = mailbox_uid_validity(session, folder, &mailbox)?;
        if let Some(exp) = expected_validity {
            if actual_validity != Some(exp) {
                return Err("服务器文件夹已重建，请刷新后再打开邮件".into());
            }
        }
        *examined_folder = Some(folder.to_string());
        *examined_validity = actual_validity;
    }
    let fetch_cmd = format!("UID FETCH {uid} (UID FLAGS RFC822.SIZE BODY.PEEK[])");
    crate::imap_trace::record_command(session.trace_id(), &fetch_cmd);
    let response = session
        .run_command_and_read_response(fetch_cmd)
        .map_err(err)?;
    crate::imap_trace::record_unknown(session.trace_id());
    Ok(parse_full_fetch(&response, uid)?.0.to_vec())
}

/// 仅解析顶层邮件头提取 Message-ID，避免在线拉取邮件后对整封正文/大附件做双重完整 MIME 解析。
fn header_message_id(raw: &[u8], a: &Account, folder: &str) -> Result<String> {
    let projection = crate::mail_formats::mime(raw)?;
    if let Ok((headers, _)) = mailparse::parse_headers(&projection) {
        for h in headers {
            if h.get_key_ref().eq_ignore_ascii_case("Message-ID") {
                return Ok(archive::message_ids(&h.get_value())
                    .into_iter()
                    .next()
                    .unwrap_or_default());
            }
        }
        return Ok(String::new());
    }
    Ok(archive::parse(raw, a, folder)?.0.message_id)
}

fn is_definitive_remote_error(error: &str) -> bool {
    error.contains("服务器邮件标识无效")
        || error.contains("服务器文件夹已重建")
        || error.contains("服务器邮件标识已变化")
        || error.contains("服务器邮件内容已变化")
}

fn is_source_fallback_error(error: &str) -> bool {
    error.contains("EXAMINE")
        || error.contains("No Response")
        || error.contains("服务器未返回该文件夹")
        || error.contains("邮件已不在服务器上")
        || error.contains("无法在服务器")
        || error.contains("服务器文件夹已重建")
}

pub fn read_remote(store: &Store, a: &Account, mail: &Mail) -> Result<Vec<u8>> {
    let sources = store.sources_for_mail(&mail.id)?;
    let mut tried: Vec<(String, String)> = Vec::with_capacity(sources.len() + 5);
    let mut last_err = String::new();
    for (folder, remote) in sources {
        match read_remote_source(store, a, mail, &folder, &remote) {
            Ok(raw) => return Ok(raw),
            Err(error) => {
                tried.push((folder, remote));
                last_err = error;
            }
        }
    }
    if a.protocol == "imap" && is_source_fallback_error(&last_err) {
        if let Ok(fallbacks) = store.fallback_remote_sources(mail, &tried) {
            for (folder, remote) in fallbacks {
                match read_remote_source(store, a, mail, &folder, &remote) {
                    Ok(raw) => return Ok(raw),
                    Err(error) => {
                        tried.push((folder, remote));
                        last_err = error;
                    }
                }
            }
        }
    }
    if last_err.contains("EXAMINE") {
        return Err(format!(
            "服务器文件夹已不存在或已重命名（原始错误：{last_err}），请同步文件夹列表后重试"
        ));
    }
    Err(last_err)
}
pub(crate) fn read_remote_source(
    _store: &Store,
    a: &Account,
    mail: &Mail,
    folder: &str,
    remote: &str,
) -> Result<Vec<u8>> {
    let raw = if a.protocol == "imap" {
        let pooled_attempt = if let Some(mut entry) = take_reader_session(a, folder) {
            let fetched = guard_imap(|| {
                fetch_remote_uid_with_session(
                    &mut entry.session,
                    &mut entry.folder,
                    &mut entry.validity,
                    folder,
                    remote,
                )
            });
            match fetched {
                Ok(raw) => {
                    return_reader_session(entry);
                    Some(Ok(raw))
                }
                Err(error) if is_definitive_remote_error(&error) => {
                    return_reader_session(entry);
                    Some(Err(error))
                }
                Err(_) => {
                    // 连接可能被服务端空闲回收：静默丢弃并回退新建连接重试一次。
                    std::thread::spawn(move || best_effort_imap_logout(entry.session));
                    None
                }
            }
        } else {
            None
        };
        match pooled_attempt {
            Some(result) => result?,
            None => {
                let secret = auth::credentials(a)?;
                let mut session = imap_session(a, &secret)?;
                let mut examined_folder = None;
                let mut examined_validity = None;
                let fetched = guard_imap(|| {
                    fetch_remote_uid_with_session(
                        &mut session,
                        &mut examined_folder,
                        &mut examined_validity,
                        folder,
                        remote,
                    )
                });
                match fetched {
                    Ok(raw) => {
                        return_reader_session(ReaderPoolEntry {
                            account_id: a.id.clone(),
                            key: reader_account_key(a),
                            session,
                            folder: examined_folder,
                            validity: examined_validity,
                            last_used: std::time::Instant::now(),
                        });
                        raw
                    }
                    Err(error) => {
                        std::thread::spawn(move || best_effort_imap_logout(session));
                        return Err(error);
                    }
                }
            }
        }
    } else {
        let secret = auth::credentials(a)?;
        let mut pop = pop_session(a, &secret)?;
        pop_command(&mut pop, "UIDL")?;
        let uidl = String::from_utf8(pop_multiline(&mut pop)?).map_err(err)?;
        let number = uidl
            .lines()
            .find_map(|line| {
                let mut words = line.split_whitespace();
                let n = words.next()?;
                (words.next()? == remote)
                    .then(|| n.parse::<u32>().ok())
                    .flatten()
            })
            .ok_or("邮件已不在服务器上")?;
        pop_command(&mut pop, &format!("RETR {number}"))?;
        let raw = pop_multiline(&mut pop)?;
        let _ = pop_command(&mut pop, "QUIT");
        raw
    };
    // UID reuse must not display an unrelated message in an old open tab.
    if !mail.message_id.is_empty() && header_message_id(&raw, a, folder)? != mail.message_id {
        return Err("服务器邮件标识已变化，请刷新后重试".into());
    }
    if mail.message_id.is_empty() {
        let end = raw
            .windows(4)
            .position(|p| p == b"\r\n\r\n")
            .map(|i| i + 4)
            .unwrap_or(raw.len());
        if archive::digest(&raw[..end]) != mail.hash && archive::digest(&raw) != mail.hash {
            return Err("服务器邮件内容已变化，请刷新后重试".into());
        }
    }
    Ok(raw)
}

fn parse_envelope_fetch(
    response: &[u8],
    uid: u32,
) -> Option<crate::sync_failures::SyncFailureEnvelope> {
    use imap_proto::{AttributeValue, Response};
    use mailparse::MailHeaderMap;
    let mut remaining = response;
    let mut header_bytes: Option<&[u8]> = None;
    let mut size: Option<u64> = None;
    let mut internal_date = String::new();
    while !remaining.is_empty() {
        let Ok((rest, parsed)) = imap_proto::parse_response(remaining) else {
            break;
        };
        remaining = rest;
        if let Response::Fetch(_, attributes) = parsed {
            if !attributes
                .iter()
                .any(|a| matches!(a, AttributeValue::Uid(v) if *v == uid))
            {
                continue;
            }
            for attr in attributes {
                match attr {
                    AttributeValue::Rfc822Size(v) => size = Some(u64::from(v)),
                    AttributeValue::InternalDate(raw) => {
                        if let Ok(dt) =
                            chrono::DateTime::parse_from_str(raw, "%d-%b-%Y %H:%M:%S %z")
                        {
                            internal_date = dt.to_rfc3339();
                        }
                    }
                    AttributeValue::BodySection {
                        data: Some(raw),
                        index: None,
                        ..
                    } => header_bytes = Some(raw),
                    _ => {}
                }
            }
        }
    }
    let mut envelope = crate::sync_failures::SyncFailureEnvelope {
        size,
        date: internal_date,
        ..Default::default()
    };
    if let Some(raw) = header_bytes {
        if let Ok((headers, _)) = mailparse::parse_headers(raw) {
            if let Some(subject) = headers.get_first_value("Subject") {
                envelope.subject = subject.trim().to_string();
            }
            if let Some(from) = headers.get_first_value("From") {
                envelope.sender = from.trim().to_string();
            }
            if let Some(date) = headers.get_first_value("Date") {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(date.trim()) {
                    envelope.date = dt.to_rfc3339();
                } else if envelope.date.is_empty() {
                    envelope.date = date.trim().to_string();
                }
            }
        }
    }
    if envelope.subject.is_empty()
        && envelope.sender.is_empty()
        && envelope.date.is_empty()
        && envelope.size.is_none()
    {
        None
    } else {
        Some(envelope)
    }
}

fn fetch_uid_envelope(
    a: &Account,
    folder: &str,
    uid: u32,
) -> Option<crate::sync_failures::SyncFailureEnvelope> {
    if cfg!(test) || a.protocol != "imap" {
        return None;
    }
    let secret = auth::credentials(a).ok()?;
    guard_imap(|| {
        let mut session = imap_session(a, &secret)?;
        let _ = examine_verified(&mut session, folder)?;
        let response = session
            .run_command_and_read_response(format!(
                "UID FETCH {uid} (UID RFC822.SIZE INTERNALDATE BODY.PEEK[HEADER.FIELDS (Subject From Date)])"
            ))
            .map_err(err)?;
        drop(session);
        Ok(parse_envelope_fetch(&response, uid))
    })
    .ok()
    .flatten()
}

pub fn resolve_sync_failure_header_only(
    store: &Store,
    a: &Account,
    folder: &str,
    remote_id: &str,
    uid: u32,
) -> Result<()> {
    if a.protocol != "imap" {
        return Err("仅 IMAP 账号支持改为仅在线加载".into());
    }
    let gate = crate::sync_control::folder_gate(&store.root, &a.id, folder)?;
    let _guard = gate
        .try_lock()
        .map_err(|_| "该文件夹正在收取邮件，请稍后重试")?;
    let secret = auth::credentials(a)?;
    let fetched = guard_imap(|| {
        let mut session = imap_session(a, &secret)?;
        let mailbox = examine_verified(&mut session, folder)?;
        if let Some((expected_validity, _)) = remote_id.split_once(':') {
            if expected_validity != "uid" && expected_validity != "content" {
                let current_validity =
                    mailbox_uid_validity(&mut session, folder, &mailbox)?.map(|v| v.to_string());
                if current_validity.as_deref() != Some(expected_validity) {
                    return Err("服务器文件夹已重建，请刷新文件夹后再试".into());
                }
            }
        }
        let response = session
            .run_command_and_read_response(format!(
                "UID FETCH {uid} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[1]<0.800> BODY.PEEK[1.1]<0.800> BODY.PEEK[TEXT]<0.2048>)"
            ))
            .map_err(err)?;
        let _ = session.logout();
        Ok(response)
    })?;
    let (raw, size, read) = parse_header_fetch(&fetched, uid)?;
    let flags = remote_flags(&fetched)?
        .into_iter()
        .find(|(v, _, _)| *v == uid);
    let star = flags.is_some_and(|(_, _, star)| star);
    let read = flags.map_or(read, |(_, read, _)| read);
    let mut online = store.account(&a.id)?;
    if !online.enabled || !online.same_connection(a) {
        return Err("账号已暂停或连接配置已修改，操作已取消".into());
    }
    online.save_locally = false;
    let source_remote = if remote_id.starts_with("uid:") {
        format!("content:{uid}:{}", archive::digest(raw))
    } else {
        remote_id.to_string()
    };
    store.ingest_with_flags(&online, folder, &source_remote, raw, read, star)?;
    if let Some(preview) = snippet_from_response(&fetched, uid) {
        store.set_preview(&a.id, folder, &source_remote, &preview)?;
    }
    let (cc, priority, sender_on_behalf_of) = archive::header_metadata(raw).map_err(err)?;
    store.set_remote_metadata(
        &a.id,
        folder,
        &source_remote,
        size,
        None,
        &cc,
        &priority,
        &sender_on_behalf_of,
    )?;
    for (_, date) in internal_dates(&fetched)? {
        store.set_server_date(&a.id, folder, &source_remote, &date)?;
    }
    store.set_sync_failure_status(&a.id, folder, remote_id, "header_only")?;
    store.log(&format!(
        "文件夹「{}」UID {uid} 已改为仅在线加载邮件头，跳过重复完整下载",
        crate::remote::display_name(folder)
    ))?;
    Ok(())
}

/// 拉取单封邮件并写入本地库；不抢文件夹闸门，供同步循环内部自动重试使用。
fn fetch_and_ingest_uid(
    store: &Store,
    a: &Account,
    folder: &str,
    remote_id: &str,
    uid: u32,
) -> Result<()> {
    let secret = auth::credentials(a)?;
    let full = store.should_save_folder(a, folder)?;
    let fetched = guard_imap(|| {
        let mut session = imap_session(a, &secret)?;
        let mailbox = examine_verified(&mut session, folder)?;
        if let Some((expected_validity, _)) = remote_id.split_once(':') {
            if expected_validity != "uid" && expected_validity != "content" {
                let current_validity =
                    mailbox_uid_validity(&mut session, folder, &mailbox)?.map(|v| v.to_string());
                if current_validity.as_deref() != Some(expected_validity) {
                    return Err("服务器文件夹已重建，请刷新文件夹后再试".into());
                }
            }
        }
        let command = if full {
            format!("UID FETCH {uid} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")
        } else {
            format!("UID FETCH {uid} (UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE BODY.PEEK[HEADER] BODY.PEEK[1]<0.800> BODY.PEEK[1.1]<0.800> BODY.PEEK[TEXT]<0.2048>)")
        };
        crate::imap_trace::record_command(session.trace_id(), &command);
        let response = session
            .run_command_and_read_response(command.clone())
            .map_err(err)?;
        crate::imap_trace::record_unknown(session.trace_id());
        let _ = session.logout();
        Ok(response)
    });
    let fetched = match fetched {
        Ok(data) => data,
        Err(reason) => return Err(reason),
    };
    let parsed = if full {
        parse_full_fetch(&fetched, uid)
    } else {
        parse_header_fetch(&fetched, uid)
    };
    let (raw, size, read) = match parsed {
        Ok(parts) => parts,
        Err(reason) => return Err(reason),
    };
    let flags = remote_flags(&fetched)?
        .into_iter()
        .find(|(v, _, _)| *v == uid);
    let star = flags.is_some_and(|(_, _, star)| star);
    let read = flags.map_or(read, |(_, read, _)| read);
    let mut latest = store.account(&a.id)?;
    if !latest.enabled || !latest.same_connection(a) {
        return Err("账号已暂停或连接配置已修改，操作已取消".into());
    }
    latest.save_locally = full;
    let source_remote = if remote_id.starts_with("uid:") {
        format!("content:{uid}:{}", archive::digest(raw))
    } else {
        remote_id.to_string()
    };
    store.ingest_with_flags(&latest, folder, &source_remote, raw, read, star)?;
    if let Some(preview) = snippet_from_response(&fetched, uid) {
        store.set_preview(&a.id, folder, &source_remote, &preview)?;
    }
    if !full {
        let attachments = header_attachments(&fetched, uid)?;
        let (cc, priority, sender_on_behalf_of) = archive::header_metadata(raw).map_err(err)?;
        store.set_remote_metadata(
            &a.id,
            folder,
            &source_remote,
            size,
            attachments,
            &cc,
            &priority,
            &sender_on_behalf_of,
        )?;
    }
    for (_, date) in internal_dates(&fetched)? {
        store.set_server_date(&a.id, folder, &source_remote, &date)?;
    }
    store.clear_sync_failure(&a.id, folder, remote_id)?;
    Ok(())
}

/// 单封邮件拉取失败后的自动重试：每次 300ms 冷却，最多 10 次。
/// 成功即返回 Ok，调用方不再记录失败、也不弹通知。
const AUTO_RETRY_ATTEMPTS: usize = 10;
const AUTO_RETRY_DELAY_MS: u64 = 300;
/// 失败邮件在这段冷却期内不再阻塞同文件夹的后续邮件与下一批文件夹。
const FAILED_RETRY_COOLDOWN_MINUTES: i64 = 5;
/// 整轮收取时单个文件夹的时间预算：到点转向下一个文件夹，避免大文件夹把整轮吃光。
/// 用户在界面上点「停止」时置位：整轮收取在下一个文件夹/批次边界退出。
/// 这不是账号暂停，用户不需要事后手动恢复。
static SYNC_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn request_sync_cancel() {
    SYNC_CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn clear_sync_cancel() {
    SYNC_CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
}

pub fn sync_cancelled() -> bool {
    SYNC_CANCEL.load(std::sync::atomic::Ordering::Relaxed)
}

const FOLDER_SYNC_BUDGET: std::time::Duration = std::time::Duration::from_secs(300);

pub(crate) fn auto_retry_uid(
    store: &Store,
    a: &Account,
    folder: &str,
    remote_id: &str,
    uid: u32,
) -> Result<()> {
    let mut last = String::from("未知错误");
    for attempt in 1..=AUTO_RETRY_ATTEMPTS {
        std::thread::sleep(std::time::Duration::from_millis(AUTO_RETRY_DELAY_MS));
        if account_stopped(store, a) {
            return Err("账号已暂停或配置已修改，自动重试已停止".into());
        }
        match fetch_and_ingest_uid(store, a, folder, remote_id, uid) {
            Ok(()) => {
                let _ = store.log(&format!(
                    "文件夹「{}」UID {uid} 首次拉取失败，第 {attempt} 次自动重试成功",
                    crate::remote::display_name(folder)
                ));
                return Ok(());
            }
            Err(reason) => last = reason,
        }
    }
    Err(last)
}

pub fn retry_sync_failure(
    store: &Store,
    a: &Account,
    folder: &str,
    remote_id: &str,
    uid: u32,
) -> Result<()> {
    if a.protocol != "imap" {
        return Err("仅 IMAP 账号支持单封重试".into());
    }
    let gate = crate::sync_control::folder_gate(&store.root, &a.id, folder)?;
    let _guard = gate
        .try_lock()
        .map_err(|_| "该文件夹正在收取邮件，请稍后重试")?;
    match fetch_and_ingest_uid(store, a, folder, remote_id, uid) {
        Ok(()) => {
            store.clear_account_error_if_no_failures(&a.id)?;
            store.log(&format!(
                "文件夹「{}」UID {uid} 重试收取成功",
                crate::remote::display_name(folder)
            ))?;
            Ok(())
        }
        Err(reason) => {
            let stage = if store.should_save_folder(a, folder)? {
                format!("下载 UID {uid} 的完整邮件")
            } else {
                format!("下载 UID {uid} 的邮件头与结构")
            };
            let envelope = fetch_uid_envelope(a, folder, uid);
            let _ = store.record_sync_failure(
                &a.id,
                folder,
                remote_id,
                uid,
                &stage,
                &reason,
                envelope.as_ref(),
            );
            Err(crate::sync_failures::format_uid_failure_message(
                folder,
                uid,
                &stage,
                &reason,
                envelope.as_ref(),
            ))
        }
    }
}

fn structure_has_attachment(body: &imap_proto::BodyStructure<'_>) -> bool {
    use imap_proto::BodyStructure;
    let common = match body {
        BodyStructure::Basic { common, .. }
        | BodyStructure::Text { common, .. }
        | BodyStructure::Message { common, .. }
        | BodyStructure::Multipart { common, .. } => common,
    };
    if matches!(body, BodyStructure::Multipart { .. })
        && common.ty.ty.eq_ignore_ascii_case("multipart")
        && common.ty.subtype.eq_ignore_ascii_case("encrypted")
    {
        // RFC 3156 PGP/MIME wraps ciphertext in encrypted.asc; do not report
        // the cryptographic wrapper itself as a user attachment.
        return false;
    }
    if common.ty.ty.eq_ignore_ascii_case("application")
        && (common.ty.subtype.eq_ignore_ascii_case("pgp-signature")
            || common.ty.subtype.eq_ignore_ascii_case("pgp-encrypted"))
    {
        return false;
    }
    if common
        .disposition
        .as_ref()
        .is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment"))
        || common.ty.params.iter().flatten().any(|(key, _)| {
            key.eq_ignore_ascii_case("name") || key.eq_ignore_ascii_case("filename")
        })
    {
        return true;
    }
    match body {
        BodyStructure::Multipart { bodies, .. } => bodies.iter().any(structure_has_attachment),
        BodyStructure::Message { .. } => true,
        _ => false,
    }
}

fn header_attachments(response: &[u8], uid: u32) -> Result<Option<bool>> {
    use imap_proto::{AttributeValue, Response};
    let mut remaining = response;
    while !remaining.is_empty() {
        let (rest, response) =
            imap_proto::parse_response(remaining).map_err(|_| "服务器 MIME 结构响应无效")?;
        remaining = rest;
        if let Response::Fetch(_, attributes) = response {
            if attributes
                .iter()
                .any(|a| matches!(a,AttributeValue::Uid(v) if *v==uid))
            {
                if let Some(body) = attributes.iter().find_map(|a| {
                    if let AttributeValue::BodyStructure(body) = a {
                        Some(body)
                    } else {
                        None
                    }
                }) {
                    return Ok(Some(structure_has_attachment(body)));
                }
            }
        }
    }
    Ok(None)
}

/// Transport failures kill the whole IMAP session: every later folder on that
/// socket fails too, so the sweep stops and the next round reconnects.
pub(crate) fn is_transport_failure(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    [
        "connection lost",
        "connection reset",
        "broken pipe",
        "not connected",
        "连接已断开",
        "连接中断",
        "连接被重置",
        "网络",
        "timed out",
        "超时",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// One line of readable preview text out of the raw `BODY[TEXT]<0.512>` slice.
/// Encoded bodies (base64 / quoted-printable) are dropped rather than shown as
/// garbage: a wrong preview is worse than an empty one.
/// Minimal quoted-printable decoder for the 512-byte preview slice: `=XX`
/// escapes and soft line breaks only, which is all a body prefix can contain.
fn decode_quoted_printable(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'=' {
            if i + 2 < raw.len() && raw[i + 1] == b'\r' && raw[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < raw.len() && raw[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < raw.len() {
                let hi = (raw[i + 1] as char).to_digit(16);
                let lo = (raw[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// A body part transferred as base64 arrives as a prefix of that payload. The
/// 512-byte slice is usually a truncated base64 block, so pad and decode what we
/// can — the first ~370 bytes are always enough for a one-line preview.
/// 正文声明的字符集：土耳其/欧洲客户的信是 windows-1254 / iso-8859-9，
/// 一律按 UTF-8 解会把 Çağla 变成 �a�la。
fn declared_charset(text: &str) -> Option<&'static encoding_rs::Encoding> {
    let head: String = text.chars().take(4096).collect();
    for line in head.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(at) = lower.find("charset=") else {
            continue;
        };
        let label: String = line[at + 8..]
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        if label.is_empty() {
            continue;
        }
        if let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes()) {
            return Some(encoding);
        }
    }
    None
}

/// 按编码解出字符串。UTF-8 被切片切在字符中间时丢掉尾部半个字符，
/// 不要塞一个 U+FFFD 进列表——满屏 � 比空着更难看，空着还能等重取。
fn decode_bytes(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
    if encoding == encoding_rs::UTF_8 {
        return match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(error) => String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned(),
        };
    }
    let decoded = encoding.decode(bytes).0.into_owned();
    // 仅裁掉切片尾部因截断产生的替换字符，保留正文内部的乱码供上层识别。
    if decoded.ends_with('\u{FFFD}') {
        decoded.trim_end_matches('\u{FFFD}').to_string()
    } else {
        decoded
    }
}

/// 解码预览里偶发的 RFC 2047 编码词（例如转发正文中夹带的 `Subject: =?UTF-8?B?...?=`）。
pub(crate) fn decode_rfc2047_words(text: &str) -> String {
    if !text.contains("=?") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 2..];
        let Some(q1) = after_start.find('?') else {
            out.push_str(&rest[start..start + 2]);
            rest = after_start;
            continue;
        };
        let charset_label = &after_start[..q1];
        let after_q1 = &after_start[q1 + 1..];
        let Some(q2) = after_q1.find('?') else {
            out.push_str(&rest[start..start + 2]);
            rest = after_start;
            continue;
        };
        let enc_kind = &after_q1[..q2];
        let after_q2 = &after_q1[q2 + 1..];
        let Some(end) = after_q2.find("?=") else {
            out.push_str(&rest[start..start + 2]);
            rest = after_start;
            continue;
        };
        let payload = &after_q2[..end];
        let decoded = if charset_label.is_empty()
            || enc_kind.len() != 1
            || payload.contains(' ')
        {
            None
        } else {
            let bytes = match enc_kind.as_bytes()[0].to_ascii_uppercase() {
                b'B' => base64::engine::general_purpose::STANDARD
                    .decode(payload.as_bytes())
                    .ok(),
                b'Q' => {
                    let mut buf = Vec::with_capacity(payload.len());
                    let pb = payload.as_bytes();
                    let mut i = 0;
                    while i < pb.len() {
                        if pb[i] == b'_' {
                            buf.push(b' ');
                            i += 1;
                        } else if pb[i] == b'=' && i + 2 < pb.len() {
                            if let (Some(hi), Some(lo)) = (
                                (pb[i + 1] as char).to_digit(16),
                                (pb[i + 2] as char).to_digit(16),
                            ) {
                                buf.push((hi * 16 + lo) as u8);
                                i += 3;
                                continue;
                            }
                            buf.push(pb[i]);
                            i += 1;
                        } else {
                            buf.push(pb[i]);
                            i += 1;
                        }
                    }
                    Some(buf)
                }
                _ => None,
            };
            bytes.and_then(|raw| {
                let enc = encoding_rs::Encoding::for_label(charset_label.as_bytes())
                    .unwrap_or(encoding_rs::UTF_8);
                let text = decode_bytes(&raw, enc);
                (!text.contains('\u{FFFD}')).then_some(text)
            })
        };
        if let Some(word) = decoded {
            out.push_str(&word);
            rest = &after_q2[end + 2..];
        } else {
            out.push_str(&rest[start..start + 2]);
            rest = after_start;
        }
    }
    out.push_str(rest);
    out
}

fn decode_text_with_charset(
    bytes: &[u8],
    charset: Option<&'static encoding_rs::Encoding>,
) -> String {
    match charset {
        Some(encoding) if encoding != encoding_rs::UTF_8 => decode_bytes(bytes, encoding),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            Err(_) => {
                let gbk = decode_bytes(bytes, encoding_rs::GBK);
                if !gbk.contains('\u{FFFD}') {
                    gbk
                } else {
                    String::from_utf8_lossy(bytes).into_owned()
                }
            }
        },
    }
}

enum MimeExtractOutcome {
    Found(String),
    /// Slice contained an explicit encoded MIME part (e.g. truncated base64) that
    /// could not yield readable text — never fall through to raw text fallback!
    EncodedUnreadable,
    NotMultipart,
}

/// 针对 Foxmail 等嵌套 multipart（例如 `multipart/related` -> `multipart/alternative` ->
/// `text/plain` base64 GB2312 + `text/html` quoted-printable）的预览提取：
/// 按 boundary 切分后只解码首个叶子正文分部，避免整块做 QP 解码或把 base64 与 HTML 混判。
fn extract_first_mime_part(
    raw: &[u8],
    hint: Option<&'static encoding_rs::Encoding>,
) -> MimeExtractOutcome {
    let lossy;
    let text = match std::str::from_utf8(raw) {
        Ok(s) => s,
        Err(_) => {
            lossy = String::from_utf8_lossy(raw);
            &lossy
        }
    };
    if !text.to_ascii_lowercase().contains("content-type:") {
        return MimeExtractOutcome::NotMultipart;
    }
    let mut boundary_offsets: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0;
    for chunk in raw.split_inclusive(|&b| b == b'\n') {
        let no_lf = chunk.strip_suffix(b"\n").unwrap_or(chunk);
        let trimmed = no_lf.strip_suffix(b"\r").unwrap_or(no_lf);
        let line_trimmed = trimmed.trim_ascii_start();
        if line_trimmed.starts_with(b"--") && line_trimmed.len() > 2 {
            boundary_offsets.push((pos, pos + chunk.len()));
        }
        pos += chunk.len();
    }
    if boundary_offsets.is_empty() {
        return MimeExtractOutcome::NotMultipart;
    }
    let mut html_fallback: Option<String> = None;
    let mut saw_explicit_base64 = false;
    for idx in 0..boundary_offsets.len() {
        let start = boundary_offsets[idx].1;
        let end = boundary_offsets
            .get(idx + 1)
            .map(|(s, _)| *s)
            .unwrap_or(raw.len());
        if start >= end {
            continue;
        }
        let part = &raw[start..end];
        let (header_end, sep_len) = if let Some(at) = part.windows(4).position(|w| w == b"\r\n\r\n")
        {
            (at, 4)
        } else if let Some(at) = part.windows(2).position(|w| w == b"\n\n") {
            (at, 2)
        } else {
            continue;
        };
        let header_text = String::from_utf8_lossy(&part[..header_end]);
        // 展开 RFC 2822 折行头，避免 `Content-Type: text/plain;\r\n\tcharset="GB2312"` 丢失参数。
        let mut unfolded = Vec::<String>::new();
        for line in header_text.lines() {
            if (line.starts_with(' ') || line.starts_with('\t')) && !unfolded.is_empty() {
                if let Some(last) = unfolded.last_mut() {
                    last.push(' ');
                    last.push_str(line.trim());
                }
            } else {
                unfolded.push(line.trim().to_string());
            }
        }
        let mut is_plain = false;
        let mut is_html = false;
        let mut is_multipart = false;
        let mut is_base64 = false;
        let mut is_qp = false;
        let mut charset: Option<&'static encoding_rs::Encoding> = None;
        for line in &unfolded {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("content-type:") {
                if lower.contains("multipart/") {
                    is_multipart = true;
                } else if lower.contains("text/plain") {
                    is_plain = true;
                } else if lower.contains("text/html") {
                    is_html = true;
                }
                if charset.is_none() {
                    charset = declared_charset(line);
                }
            } else if lower.starts_with("content-transfer-encoding:") {
                if lower.contains("base64") {
                    is_base64 = true;
                } else if lower.contains("quoted-printable") {
                    is_qp = true;
                }
            }
        }
        if is_multipart || (!is_plain && !is_html) {
            continue;
        }
        let body_bytes = &part[header_end + sep_len..];
        let eff_charset = charset.or(hint);
        let decoded = if is_base64 {
            saw_explicit_base64 = true;
            let body_str = String::from_utf8_lossy(body_bytes);
            let Some(text) = decode_base64_slice_min(&body_str, eff_charset, 12) else {
                continue;
            };
            text
        } else if is_qp {
            let qp = decode_quoted_printable(body_bytes);
            decode_text_with_charset(&qp, eff_charset)
        } else {
            decode_text_with_charset(body_bytes, eff_charset)
        };
        let Some(preview) = render_preview(&decoded) else {
            continue;
        };
        if !readable(&preview) || preview.contains('\u{FFFD}') {
            continue;
        }
        if is_plain {
            return MimeExtractOutcome::Found(preview);
        }
        if html_fallback.is_none() {
            html_fallback = Some(preview);
        }
    }
    if let Some(html) = html_fallback {
        MimeExtractOutcome::Found(html)
    } else if saw_explicit_base64 {
        MimeExtractOutcome::EncodedUnreadable
    } else {
        MimeExtractOutcome::NotMultipart
    }
}

fn decode_base64_slice(
    text: &str,
    charset: Option<&'static encoding_rs::Encoding>,
) -> Option<String> {
    decode_base64_slice_min(text, charset, 32)
}

fn decode_base64_slice_min(
    text: &str,
    charset: Option<&'static encoding_rs::Encoding>,
    min_len: usize,
) -> Option<String> {
    let squashed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if squashed.len() < min_len
        || !squashed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
    {
        return None;
    }
    let mut body = squashed.trim_end_matches('=').to_string();
    if body.len() % 4 == 1 {
        body.pop();
    }
    // A slice cut out of the middle of a message usually ends mid-triplet, and
    // the strict decoder rejects the whole payload over that last character.
    // Trim a few bytes at a time until the rest decodes.
    let mut bytes = None;
    for trim in 0..4usize {
        if body.len() < min_len.min(8) {
            break;
        }
        let mut candidate = body.clone();
        if trim > 0 {
            let kept = candidate.len().saturating_sub(trim);
            candidate.truncate(kept);
        }
        while candidate.len() % 4 != 0 {
            candidate.push('=');
        }
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(candidate) {
            bytes = Some(decoded);
            break;
        }
    }
    let bytes = bytes?;
    let decoded = decode_bytes(&bytes, charset.unwrap_or(encoding_rs::UTF_8));
    // Judge garbage by replacement characters, not by "how much of this is
    // letters": an HTML body is mostly markup punctuation and used to fail the
    // letter ratio even though it decodes perfectly.
    let visible = decoded.chars().count().max(1);
    let broken = decoded.matches('\u{FFFD}').count();
    if broken * 100 / visible > 20 {
        return None;
    }
    Some(decoded)
}

#[allow(dead_code)]
pub(crate) fn snippet_text(raw: &[u8]) -> Option<String> {
    snippet_text_with(raw, None)
}

/// 与 `snippet_text` 相同，但允许调用方传入正文声明的字符集：`BODY[TEXT]`
/// 只给正文、不给 MIME 头，纯 8bit 的中文/土耳其正文必须靠同一批 FETCH 里
/// 的 CONTENT-TYPE 头才知道该按什么解。
pub(crate) fn snippet_text_with(
    raw: &[u8],
    hint: Option<&'static encoding_rs::Encoding>,
) -> Option<String> {
    match extract_first_mime_part(raw, hint) {
        MimeExtractOutcome::Found(preview) => return Some(preview),
        MimeExtractOutcome::EncodedUnreadable => return None,
        MimeExtractOutcome::NotMultipart => {}
    }
    // The server hands back the raw body prefix, so an encoded part arrives as
    // `=20`/soft line breaks instead of spaces. Decode first, then judge.
    let escapes = raw
        .windows(3)
        .filter(|w| {
            w[0] == b'=' && (w[1] as char).is_ascii_hexdigit() && (w[2] as char).is_ascii_hexdigit()
        })
        .count();
    let decoded;
    let raw: &[u8] = if escapes >= 1 {
        decoded = decode_quoted_printable(raw);
        &decoded
    } else {
        raw
    };
    // 正文声明的字符集优先：阿里云上土耳其/欧洲客户的信是 windows-1254，
    // 一律按 UTF-8 解会把人名解成一片 �。切片里没有 charset 时用 FETCH
    // 同时取回的 CONTENT-TYPE 头。
    let charset = declared_charset(&String::from_utf8_lossy(raw)).or(hint);
    let owned_text = match charset {
        Some(encoding) if encoding != encoding_rs::UTF_8 => decode_bytes(raw, encoding),
        _ => match std::str::from_utf8(raw) {
            Ok(_) => String::from_utf8_lossy(raw).into_owned(),
            // 中文邮件服务商常直接发 GBK/GB18030 的 8bit 正文，头和正文又都
            // 不在切片里。UTF-8 解不开时按 GB18030 试一次（它是 GBK/GB2312
            // 的超集）；解出替换字符就退回 UTF-8 截断。
            Err(_) => {
                let (text, _, had_errors) = encoding_rs::GBK.decode(raw);
                if !had_errors && !text.contains('\u{FFFD}') {
                    text.into_owned()
                } else {
                    String::from_utf8_lossy(raw).into_owned()
                }
            }
        },
    };
    let text = owned_text.as_str();
    // The server hands back the whole MIME part for some messages, headers
    // included. Judging the payload ratio over the headers made a base64 body
    // look like prose (76% "letters"), so step past them first.
    let multipart = text.lines().any(|line| line.trim_start().starts_with("--"));
    let stripped = text
        .find("\r\n\r\n")
        .map(|at| &text[at + 4..])
        .or_else(|| text.find("\n\n").map(|at| &text[at + 2..]))
        .unwrap_or(&text);
    let body = if multipart || stripped.trim().is_empty() {
        text
    } else {
        stripped
    };
    let text = body;
    // Base64 has to be judged on the whole body, not on the finished one-line
    // preview: cutting to 140 characters first decoded nothing but the
    // stylesheet preamble at the head of the part.
    let collected = collect_body(text, 4000);
    let total = collected.chars().count().max(1);
    if total > 24 {
        let payload = collected
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_'))
            .count();
        // base64 正文里没有空格；纯英文句子（"Dear all, the shipment is ready…"）
        // 的字母比例同样超过 92%，只看比例会把它当 base64 解、解不出来就整条丢。
        let spaced = collected.chars().filter(|c| c.is_whitespace()).count();
        if payload * 100 / total > 92 && spaced * 100 / total < 5 {
            return match decode_base64_slice(&collected, charset) {
                Some(decoded) => render_preview(&decoded)
                    .filter(|preview| readable(preview))
                    .filter(|preview| !preview.contains('\u{FFFD}')),
                None => None,
            };
        }
    }
    let cleaned = render_preview(&collect_body(text, 1200))?;
    if readable(&cleaned) && !cleaned.contains('\u{FFFD}') {
        Some(cleaned)
    } else {
        None
    }
}

/// Cheap "is this prose" gate: decoded binaries and stray control bytes fall
/// out here instead of reaching the list.
fn readable(text: &str) -> bool {
    let len = text.chars().count().max(1);
    let good = text
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .count();
    good * 100 / len >= 70
}

fn charset_from_header(header: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    declared_charset(&String::from_utf8_lossy(header))
}

/// MIME wrappers hide the readable text behind nested parts, so a bare
/// `BODY[TEXT]` slice often contains only boundaries. Walk the fetched parts and
/// fall back to the whole text section.
fn snippet_of_hinted(
    fetch: &imap::types::Fetch,
    hint: Option<&'static encoding_rs::Encoding>,
) -> Option<String> {
    // The plain `BODY[TEXT]` slice is the one the provider formats most
    // consistently, so try it first; `BODY[1]`/`BODY[1.1]` are mostly wrappers
    // whose only text is the boundary line and MIME headers.
    if let Some(text) = fetch.text().and_then(|raw| snippet_text_with(raw, hint)) {
        return Some(text);
    }
    let mut best: Option<String> = None;
    for part in fetch.parts() {
        if let Some(text) = snippet_text_with(part, hint) {
            if best
                .as_ref()
                .map_or(true, |current| text.len() > current.len())
            {
                best = Some(text);
            }
        }
    }
    best
}

/// Walk the MIME structure and return the body text, headers and boundaries
/// removed. `cap` is how much to collect: prose needs a sentence or two, but a
/// base64 part needs a long run before it decodes into anything readable.
fn collect_body(text: &str, cap: usize) -> String {
    let mut body = String::new();
    let mut in_headers = true;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            in_headers = false;
            continue;
        }
        if line.starts_with("--")
            || line.contains("multi-part message in MIME format")
            || line.contains("multipart message in MIME format")
            || line.contains("MIME encoded message")
        {
            in_headers = line.starts_with("--");
            continue;
        }
        // Structural MIME lines show up outside the header block too, e.g. a
        // wrapped `boundary="..." charset="GB2312"` continuation. They are never
        // message text, so drop them wherever they appear.
        let structural = line.starts_with("boundary=")
            || line.starts_with("charset=")
            || line.contains("Content-")
            || line.contains("multipart/")
            || line.contains("NextPart");
        if structural {
            continue;
        }
        if in_headers {
            if let Some((key, _)) = line.split_once(':') {
                if !key.contains(' ') && key.len() < 40 {
                    continue;
                }
            }
        }
        // Long unbroken runs are base64 payload, not prose.
        if line.len() > 80 && !line.contains(' ') {
            continue;
        }
        body.push_str(line);
        body.push(' ');
        if body.chars().count() > cap {
            break;
        }
    }
    if body.trim().is_empty() {
        if text.contains("multi-part message in MIME format")
            || text.contains("multipart message in MIME format")
        {
            return String::new();
        }
        return text.to_string();
    }
    body
}

fn render_preview(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut text = strip_style_blocks(text);
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            _ if in_tag => {}
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    text = std::borrow::Cow::Owned(out);
    let out = decode_rfc2047_words(&decode_entities(text.trim()));
    // A prefix that lands inside a stylesheet decodes to CSS rules and no
    // message text; showing `table.x {margin-bottom: 10px}` is worse than a
    // blank row, so refuse it and let the caller try a bigger slice.
    if out.contains('{') && out.matches('}').count() < out.matches('{').count() {
        return None;
    }
    if out.is_empty() {
        None
    } else {
        Some(out.chars().take(140).collect())
    }
}

/// `<style>`/`<script>` bodies are text as far as the tag stripper is
/// concerned; a stylesheet reads like gibberish in the list row.
fn strip_style_blocks(text: &str) -> std::borrow::Cow<'_, str> {
    let lower = text.to_lowercase();
    if !lower.contains("<style") && !lower.contains("<script") {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let lower_rest = rest.to_lowercase();
        let start = lower_rest
            .find("<style")
            .or_else(|| lower_rest.find("<script"));
        let Some(start) = start else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let close = tail
            .to_lowercase()
            .find("</style>")
            .map(|at| at + "</style>".len())
            .or_else(|| {
                tail.to_lowercase()
                    .find("</script>")
                    .map(|at| at + "</script>".len())
            });
        match close {
            Some(end) => rest = &tail[end..],
            None => {
                // A body prefix cut mid-`<style>` has no closing tag. Skip to
                // the last CSS rule brace so the message text after the
                // stylesheet survives, instead of showing the stylesheet.
                if let Some(gt) = tail.find('>') {
                    let after_tag = &tail[gt + 1..];
                    match after_tag.rfind('}') {
                        Some(brace) => out.push_str(&after_tag[brace + 1..]),
                        None => out.push_str(after_tag),
                    }
                }
                break;
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rsquo;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
}

#[derive(Clone)]
struct HeaderBatchItem {
    uid: u32,
    stable_remote: Option<String>,
    failure_key: String,
    needs_header: bool,
    with_preview: bool,
}

#[derive(Clone)]
struct FullBatchItem {
    uid: u32,
    stable_remote: String,
    failure_key: String,
}

enum FullBatchOutcome {
    Done(Vec<FullBatchItem>),
    Interrupted,
}

/// 头部批次 100 封：兼顾吞吐与实时出信/涨进度；每夹最新 250 封附带正文预览，
/// 更早的历史归档走纯 HEADER.FIELDS 省去服务器冷存储正文切片开销。
const HEADER_BATCH_SIZE: usize = 100;
const HEADER_PREVIEW_NEWEST_LIMIT: usize = 250;
const HEADER_PARALLEL_MIN_UIDS: usize = 120;
const HEADER_PARALLEL_MAX_CONNS: usize = 6;
/// 完整保存文件夹待收 ≥4 封走批量 `UID FETCH ... BODY.PEEK[]`（每批 8 封，避免 1.6MB 均大邮件
/// 单批 25MB 阻塞出信），≥20 封自动启动多连接并行拉取（最多 8 条连接，事务外解析与落盘，单线程提交）。
const FULL_BATCH_MIN_TRIGGER: usize = 4;
const FULL_BATCH_MAX_COUNT: usize = 8;
const FULL_PARALLEL_MIN_UIDS: usize = 20;
const FULL_PARALLEL_MAX_CONNS: usize = 8;

/// Live sweep progress for the sidebar bar. Written by the sync loop, read by
/// the UI through the `sync_progress` command.
#[derive(Clone, serde::Serialize)]
pub struct SyncProgress {
    #[serde(default)]
    pub account_id: String,
    pub active: bool,
    pub folder: String,
    /// 1-based position of the folder being swept, and how many folders the
    /// round covers — the same "1 of 2" shape Mail shows.
    pub index: u32,
    pub folders: u32,
    /// Monotonic sweep counter. The UI restarts its bar only when this grows,
    /// so the next round never looks like the old one jumping backwards.
    pub round: u64,
    /// Messages the server reports for the folders swept so far, and how many
    /// of them are stored locally — the pair that answers "did it all arrive".
    pub server_total: u32,
    /// 整个邮箱口径：本地已有多少封、服务器上一共多少封。侧栏那行数字
    /// 要的是这两个（爹地要看总进度），单文件夹的数只在下面那行当前文件夹。
    pub all_server_total: u32,
    pub all_local_total: u32,
    pub local_total: u32,
    /// 知澜 912：有账号还没有任何服务器总量记录（未刷新/失败待恢复）时，
    /// 部分合计不能当全量——前端显示「统计待更新」而不是两个数。
    pub totals_pending: bool,
}

static SYNC_PROGRESS: std::sync::Mutex<Option<SyncProgress>> = std::sync::Mutex::new(None);
static SYNC_ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn sync_progress() -> SyncProgress {
    let progress = SYNC_PROGRESS
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .unwrap_or(SyncProgress {
            account_id: String::new(),
            active: false,
            folder: String::new(),
            index: 0,
            folders: 0,
            round: 0,
            server_total: 0,
            local_total: 0,
            all_server_total: 0,
            all_local_total: 0,
            totals_pending: false,
        });
    progress
}

pub fn begin_sync_connecting() {
    use std::sync::atomic::Ordering;
    let round = SYNC_ROUND.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        let previous = slot.clone();
        *slot = Some(SyncProgress {
            account_id: previous.as_ref().map_or_else(String::new, |p| p.account_id.clone()),
            active: true,
            folder: String::new(),
            index: 0,
            folders: 0,
            round,
            server_total: 0,
            local_total: 0,
            all_server_total: previous.as_ref().map_or(0, |p| p.all_server_total),
            all_local_total: previous.as_ref().map_or(0, |p| p.all_local_total),
            totals_pending: previous.as_ref().map_or(false, |p| p.totals_pending),
        });
    }
}

pub fn clear_sync_progress() {
    clear_folder_progress();
}

pub fn set_sync_account(account_id: &str) {
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        if let Some(state) = slot.as_mut() {
            if state.account_id != account_id {
                state.account_id = account_id.to_string();
                state.all_server_total = 0;
                state.all_local_total = 0;
            }
        } else {
            *slot = Some(SyncProgress {
                account_id: account_id.to_string(),
                active: true,
                folder: String::new(),
                index: 0,
                folders: 0,
                round: SYNC_ROUND.load(std::sync::atomic::Ordering::Relaxed),
                server_total: 0,
                local_total: 0,
                all_server_total: 0,
                all_local_total: 0,
                totals_pending: false,
            });
        }
    }
}

fn begin_folder_progress(folder: &str, index: u32, folders: u32) {
    use std::sync::atomic::Ordering;
    let round = if index <= 1 {
        SYNC_ROUND.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        SYNC_ROUND.load(Ordering::Relaxed).max(1)
    };
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        let previous = slot.clone();
        *slot = Some(SyncProgress {
            account_id: previous.as_ref().map_or_else(String::new, |p| p.account_id.clone()),
            active: true,
            folder: folder.to_string(),
            index,
            folders,
            round,
            server_total: previous.as_ref().map_or(0, |p| p.server_total),
            local_total: previous.as_ref().map_or(0, |p| p.local_total),
            all_server_total: previous.as_ref().map_or(0, |p| p.all_server_total),
            all_local_total: previous.as_ref().map_or(0, |p| p.all_local_total),
            totals_pending: previous.as_ref().map_or(false, |p| p.totals_pending),
        });
    }
}

/// 进度条上的两个数必须是同一个文件夹的同一口径：服务器这个文件夹一共
/// 多少封、本地已经有这个文件夹的多少封。以前「已收」是全库 sources 行数
/// （连停用的都算），「服务器」是某个文件夹的值，30 万对 12 万，纯粹骗人。
pub fn set_folder_totals(server_total: u32, local_total: u32) {
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        if let Some(state) = slot.as_mut() {
            state.server_total = server_total;
            state.local_total = local_total;
        }
    }
}

fn increment_folder_local(delta: u32) {
    if delta == 0 {
        return;
    }
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        if let Some(state) = slot.as_mut() {
            state.local_total = state.local_total.saturating_add(delta).min(state.server_total);
            state.all_local_total = state.all_local_total.saturating_add(delta);
        }
    }
}

fn clear_folder_progress() {
    // Keep the last numbers: the sidebar keeps showing how much of a folder is
    // still missing after this round ends.
    if let Ok(mut slot) = SYNC_PROGRESS.lock() {
        if let Some(state) = slot.as_mut() {
            state.active = false;
        }
    }
}
/// Preview backfill is a cosmetic pass; it must never crowd out downloading
/// mail the user has never seen. Cap it per folder per round.
const PREVIEW_BACKFILL_PER_FOLDER: usize = 400;

/// Pull the `BODY[TEXT]<0.512>` snippet out of a raw FETCH response. Kept apart
/// from `parse_header_fetch` on purpose: a missing snippet must never fail the
/// ingest — an empty preview beats a lost message.
fn snippet_from_response(response: &[u8], uid: u32) -> Option<String> {
    use imap_proto::{AttributeValue, MessageSection, Response, SectionPath};
    let mut remaining = response;
    while !remaining.is_empty() {
        let (rest, parsed) = imap_proto::parse_response(remaining).ok()?;
        remaining = rest;
        if let Response::Fetch(_, attributes) = parsed {
            if !attributes
                .iter()
                .any(|a| matches!(a, AttributeValue::Uid(v) if *v == uid))
            {
                continue;
            }
            let mut hint = None;
            let mut text = None;
            for attribute in attributes {
                match attribute {
                    AttributeValue::BodySection {
                        section: Some(SectionPath::Full(MessageSection::Header)),
                        data: Some(raw),
                        ..
                    } => hint = charset_from_header(raw),
                    AttributeValue::BodySection {
                        section: Some(SectionPath::Full(MessageSection::Text)),
                        data: Some(raw),
                        ..
                    } => text = Some(raw),
                    _ => {}
                }
            }
            if let Some(raw) = text {
                return snippet_text_with(raw, hint);
            }
        }
    }
    None
}

/// Header-only folders are fetched in batches: one UID FETCH round trip for 20
/// messages, and one IMMEDIATE transaction per batch. The previous per-message
/// path opened 6-8 connections and 2-3 write transactions per mail, which made
/// every other writer fail with "database is locked" while a sweep ran.
/// 多连接并行拉取 + 事务外多核解析/落盘 + 单写者流水线提交引擎。
/// 1. 完整正文夹最多 8 条并发 IMAP 连接（每批 16 封），头部夹最多 6 条并发连接（每批 100 封）。
/// 2. 自适应服务端连接上限：若部分工作连接建连/登录被拒，自动退让由存活连接吃完全部队列；
///    若全部工作连接均建连失败，自动回退主连接单线完成，零掉信。
/// 3. 单封/单批非传输异常自动收集为 fallback，由主连接走既有的单封 10 次重试与故障隔离。
fn run_parallel_folder_pool<T: std::io::Read + Write + Send + 'static>(
    req: ParallelDispatch<'_>,
    open_worker: ParallelWorkerFactory<'_, T>,
) -> Result<ParallelOutcome> {
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Mutex,
    };
    use std::time::Duration;

    enum WorkChunk {
        Headers {
            items: Vec<HeaderBatchItem>,
            with_preview: bool,
            attempts: u8,
        },
        Full {
            items: Vec<FullBatchItem>,
            attempts: u8,
        },
    }

    struct PreparedHeaderRow {
        uid: u32,
        failure_key: String,
        remote: String,
        needs_header: bool,
        with_preview: bool,
        preview: Option<String>,
        had_text: bool,
        prepared: Option<crate::store::PreparedIngest>,
        read: bool,
        star: bool,
        size: Option<u32>,
        attachments: Option<bool>,
        cc: String,
        priority: String,
        sender_on_behalf_of: String,
        server_date: Option<String>,
        parse_error: Option<String>,
    }

    struct PreparedFullRow {
        item: FullBatchItem,
        prepared: crate::store::PreparedIngest,
        read: bool,
        star: bool,
        has_flags: bool,
        server_date: Option<String>,
        size_mismatch: Option<(u32, usize)>,
    }

    enum WorkerMsg {
        HeaderBatch {
            rows: Vec<PreparedHeaderRow>,
            fetch_ms: u64,
        },
        FullBatch {
            rows: Vec<PreparedFullRow>,
            fallback: Vec<FullBatchItem>,
            fetch_ms: u64,
        },
        FallbackHeaders(Vec<HeaderBatchItem>),
        FallbackFull(Vec<FullBatchItem>),
    }

    let store = req.store;
    let account = req.account;
    let folder = req.folder;
    let validity = req.validity;
    let has_sync_failures = req.has_sync_failures;
    let track_progress = req.track_progress;
    let parent_control = req.control;
    let should_yield = req.should_yield;
    let folder_started = req.folder_started;

    let mut chunks = VecDeque::new();
    let max_conns = match req.work {
        ParallelWorkKind::Full(items) => {
            // 前 2 批用 4 封小批：让最新邮件 1 秒内率先落库上屏，后续按 FULL_BATCH_MAX_COUNT 满速拉取。
            let mut rest = items.as_slice();
            for _ in 0..2 {
                if rest.is_empty() {
                    break;
                }
                let take = rest.len().min(4);
                chunks.push_back(WorkChunk::Full {
                    items: rest[..take].to_vec(),
                    attempts: 0,
                });
                rest = &rest[take..];
            }
            for slice in rest.chunks(FULL_BATCH_MAX_COUNT) {
                chunks.push_back(WorkChunk::Full {
                    items: slice.to_vec(),
                    attempts: 0,
                });
            }
            FULL_PARALLEL_MAX_CONNS
        }
        ParallelWorkKind::Headers(items) => {
            // 前 2 批用 20 封小批让最新邮件 ~1 秒上屏，其余按 HEADER_BATCH_SIZE 满速推进。
            let mut cur: Vec<HeaderBatchItem> = Vec::with_capacity(HEADER_BATCH_SIZE);
            let mut cur_preview = true;
            let mut emitted_chunks = 0usize;
            for item in items {
                let want_prev = item.with_preview || !item.needs_header;
                let limit = if emitted_chunks < 2 {
                    20
                } else {
                    HEADER_BATCH_SIZE
                };
                if !cur.is_empty() && (cur_preview != want_prev || cur.len() >= limit) {
                    chunks.push_back(WorkChunk::Headers {
                        items: std::mem::take(&mut cur),
                        with_preview: cur_preview,
                        attempts: 0,
                    });
                    emitted_chunks += 1;
                }
                cur_preview = want_prev;
                cur.push(item);
            }
            if !cur.is_empty() {
                chunks.push_back(WorkChunk::Headers {
                    items: cur,
                    with_preview: cur_preview,
                    attempts: 0,
                });
            }
            HEADER_PARALLEL_MAX_CONNS
        }
    };
    if chunks.is_empty() {
        return Ok(ParallelOutcome {
            partial: false,
            interrupted: false,
            fallback_headers: Vec::new(),
            fallback_full: Vec::new(),
        });
    }

    let worker_count = max_conns.min(chunks.len()).max(1);
    let total_chunks = chunks.len();
    let queue = Mutex::new(chunks);
    let stop_flag = AtomicBool::new(false);
    let connected_workers = AtomicUsize::new(0);
    let worker_controls: Mutex<Vec<Arc<ConnectionControl>>> = Mutex::new(Vec::new());
    let last_transport_err: Mutex<Option<String>> = Mutex::new(None);
    let account_template = store.account(&account.id)?;
    if !account_template.enabled || !account_template.same_connection(account) {
        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
    }
    let mut header_account = account_template.clone();
    header_account.save_locally = false;
    let mut full_account = account_template.clone();
    full_account.save_locally = true;

    let shutdown_workers = || {
        stop_flag.store(true, Ordering::Release);
        if let Ok(list) = worker_controls.lock() {
            for ctrl in list.iter() {
                ctrl.stop();
            }
        }
    };

    let (tx, rx) = mpsc::sync_channel::<WorkerMsg>(worker_count * 2);
    let mut fallback_headers: Vec<HeaderBatchItem> = Vec::new();
    let mut fallback_full: Vec<FullBatchItem> = Vec::new();
    let mut deferred_rule_targets: Vec<(String, bool)> = Vec::new();
    let mut deferred_rule_seen = HashSet::<String>::new();
    let mut stopped_by_account = false;
    let mut stopped_by_interrupt = false;
    let mut stopped_by_partial = false;
    let mut db_error: Option<String> = None;

    let _ = store.log(&format!(
        "{} 文件夹「{folder}」启动多连接并行同步：{worker_count} 路并发，共 {total_chunks} 批",
        account.email
    ));

    let count = req.count;
    let updated = req.updated;
    let remote_ids = req.remote_ids;
    let cached_flags = req.cached_flags;

    std::thread::scope(|scope| {
        for idx in 0..worker_count {
            let tx = tx.clone();
            let queue = &queue;
            let stop_flag = &stop_flag;
            let connected_workers = &connected_workers;
            let worker_controls = &worker_controls;
            let last_transport_err = &last_transport_err;
            let header_account = &header_account;
            let full_account = &full_account;
            scope.spawn(move || {
                // 轻微错峰建连（每路 40ms），避免瞬间并发登录触发服务端突发限流。
                if idx > 0 {
                    let delay_ms = (idx as u64) * 40;
                    let mut slept = 0u64;
                    while slept < delay_ms {
                        if stop_flag.load(Ordering::Acquire) || sync_cancelled() {
                            return;
                        }
                        let step = 20u64.min(delay_ms - slept);
                        std::thread::sleep(Duration::from_millis(step));
                        slept += step;
                    }
                }
                let open_and_examine = |w_ctrl: &Arc<ConnectionControl>| -> Result<imap::Session<T>> {
                    let mut sess = open_worker(w_ctrl)?;
                    let mb = examine_verified(&mut sess, folder)?;
                    if mailbox_uid_validity(&mut sess, folder, &mb)? != Some(validity) {
                        return Err("文件夹 UIDVALIDITY 已变更".into());
                    }
                    Ok(sess)
                };
                let mut w_ctrl = Arc::new(ConnectionControl::default());
                if let Ok(mut list) = worker_controls.lock() {
                    if stop_flag.load(Ordering::Acquire) {
                        return;
                    }
                    list.push(w_ctrl.clone());
                }
                let mut sess = match open_and_examine(&w_ctrl) {
                    Ok(s) => {
                        connected_workers.fetch_add(1, Ordering::Relaxed);
                        s
                    }
                    Err(e) => {
                        if let Ok(mut slot) = last_transport_err.lock() {
                            if slot.is_none() {
                                *slot = Some(e.clone());
                            }
                        }
                        let _ = store.log(&format!(
                            "{} 文件夹「{folder}」并发连接 #{} 退让（{e}），由其余连接继续",
                            account.email,
                            idx + 1
                        ));
                        return;
                    }
                };
                let mut reconnects_used = 0u8;
                loop {
                    if stop_flag.load(Ordering::Acquire) || sync_cancelled() || w_ctrl.stopped() {
                        break;
                    }
                    let chunk = match queue.lock() {
                        Ok(mut q) => q.pop_front(),
                        Err(_) => break,
                    };
                    let Some(chunk) = chunk else {
                        break;
                    };
                    match chunk {
                        WorkChunk::Headers {
                            items,
                            with_preview,
                            attempts,
                        } => {
                            let uids: Vec<u32> = items.iter().map(|i| i.uid).collect();
                            let set = format_uid_ranges(&uids);
                            let query = if with_preview {
                                "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)] BODY.PEEK[TEXT]<0.2048>)"
                            } else {
                                "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)])"
                            };
                            let t0 = std::time::Instant::now();
                            crate::imap_trace::record_command(
                                sess.trace_id(),
                                &format!("UID FETCH {set} (headers)"),
                            );
                            let fetches = match sess.uid_fetch(set, query) {
                                Ok(f) => {
                                    crate::imap_trace::record_status(sess.trace_id(), "OK");
                                    f
                                }
                                Err(e) => {
                                    let msg = err(e);
                                    if stop_flag.load(Ordering::Acquire) || w_ctrl.stopped() {
                                        if let Ok(mut q) = queue.lock() {
                                            q.push_front(WorkChunk::Headers {
                                                items,
                                                with_preview,
                                                attempts,
                                            });
                                        }
                                        break;
                                    }
                                    if is_transport_failure(&msg) {
                                        if let Ok(mut slot) = last_transport_err.lock() {
                                            *slot = Some(msg.clone());
                                        }
                                        if attempts < 2 {
                                            if let Ok(mut q) = queue.lock() {
                                                q.push_back(WorkChunk::Headers {
                                                    items,
                                                    with_preview,
                                                    attempts: attempts + 1,
                                                });
                                            }
                                        } else {
                                            let _ = tx.send(WorkerMsg::FallbackHeaders(items));
                                        }
                                        if reconnects_used < 1
                                            && !stop_flag.load(Ordering::Acquire)
                                        {
                                            reconnects_used += 1;
                                            w_ctrl = Arc::new(ConnectionControl::default());
                                            if let Ok(mut list) = worker_controls.lock() {
                                                list.push(w_ctrl.clone());
                                            }
                                            match open_and_examine(&w_ctrl) {
                                                Ok(fresh) => {
                                                    sess = fresh;
                                                    continue;
                                                }
                                                Err(_) => break,
                                            }
                                        }
                                        break;
                                    }
                                    let _ = tx.send(WorkerMsg::FallbackHeaders(items));
                                    continue;
                                }
                            };
                            let fetch_ms = t0.elapsed().as_millis() as u64;
                            let by_uid: HashMap<u32, &HeaderBatchItem> =
                                items.iter().map(|i| (i.uid, i)).collect();
                            let mut rows = Vec::with_capacity(fetches.len());
                            for fetch in fetches.iter() {
                                let Some(uid) = fetch.uid else { continue };
                                let Some(&item) = by_uid.get(&uid) else {
                                    continue;
                                };
                                let hint = fetch.header().and_then(charset_from_header);
                                let preview = if with_preview {
                                    snippet_of_hinted(&fetch, hint)
                                        .map(|text| crate::store::Store::tidy_preview(&text))
                                        .filter(|text| !text.is_empty())
                                } else {
                                    None
                                };
                                let had_text = fetch.text().is_some();
                                let remote = item
                                    .stable_remote
                                    .clone()
                                    .unwrap_or_else(|| format!("{validity}:{uid}"));
                                if !item.needs_header {
                                    rows.push(PreparedHeaderRow {
                                        uid,
                                        failure_key: item.failure_key.clone(),
                                        remote,
                                        needs_header: false,
                                        with_preview,
                                        preview,
                                        had_text,
                                        prepared: None,
                                        read: false,
                                        star: false,
                                        size: fetch.size,
                                        attachments: None,
                                        cc: String::new(),
                                        priority: String::new(),
                                        sender_on_behalf_of: String::new(),
                                        server_date: None,
                                        parse_error: None,
                                    });
                                    continue;
                                }
                                let read = fetch
                                    .flags()
                                    .iter()
                                    .any(|flag| matches!(flag, imap::types::Flag::Seen));
                                let star = fetch
                                    .flags()
                                    .iter()
                                    .any(|flag| matches!(flag, imap::types::Flag::Flagged));
                                let attachments =
                                    fetch.bodystructure().map(structure_has_attachment);
                                let server_date =
                                    fetch.internal_date().map(|date| date.to_rfc3339());
                                match fetch.header() {
                                    Some(header) => {
                                        match (
                                            store.prepare_ingest(header_account, folder, header),
                                            archive::header_metadata(header).map_err(err),
                                        ) {
                                            (
                                                Ok(prepared),
                                                Ok((cc, priority, sender_on_behalf_of)),
                                            ) => {
                                                rows.push(PreparedHeaderRow {
                                                    uid,
                                                    failure_key: item.failure_key.clone(),
                                                    remote,
                                                    needs_header: true,
                                                    with_preview,
                                                    preview,
                                                    had_text,
                                                    prepared: Some(prepared),
                                                    read,
                                                    star,
                                                    size: fetch.size,
                                                    attachments,
                                                    cc,
                                                    priority,
                                                    sender_on_behalf_of,
                                                    server_date,
                                                    parse_error: None,
                                                });
                                            }
                                            (Err(e), _) | (_, Err(e)) => {
                                                rows.push(PreparedHeaderRow {
                                                    uid,
                                                    failure_key: item.failure_key.clone(),
                                                    remote,
                                                    needs_header: true,
                                                    with_preview,
                                                    preview: None,
                                                    had_text,
                                                    prepared: None,
                                                    read,
                                                    star,
                                                    size: fetch.size,
                                                    attachments,
                                                    cc: String::new(),
                                                    priority: String::new(),
                                                    sender_on_behalf_of: String::new(),
                                                    server_date,
                                                    parse_error: Some(e),
                                                });
                                            }
                                        }
                                    }
                                    None => {
                                        rows.push(PreparedHeaderRow {
                                            uid,
                                            failure_key: item.failure_key.clone(),
                                            remote,
                                            needs_header: true,
                                            with_preview,
                                            preview: None,
                                            had_text,
                                            prepared: None,
                                            read,
                                            star,
                                            size: fetch.size,
                                            attachments,
                                            cc: String::new(),
                                            priority: String::new(),
                                            sender_on_behalf_of: String::new(),
                                            server_date,
                                            parse_error: Some("服务器未返回邮件头".into()),
                                        });
                                    }
                                }
                            }
                            if tx
                                .send(WorkerMsg::HeaderBatch { rows, fetch_ms })
                                .is_err()
                            {
                                break;
                            }
                        }
                        WorkChunk::Full { items, attempts } => {
                            let uids: Vec<u32> = items.iter().map(|i| i.uid).collect();
                            let set = format_uid_ranges(&uids);
                            let fetch_cmd = format!(
                                "UID FETCH {set} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])"
                            );
                            crate::imap_trace::record_command(sess.trace_id(), &fetch_cmd);
                            let t0 = std::time::Instant::now();
                            let fetched = match sess.run_command_and_read_response(fetch_cmd) {
                                Ok(data) => {
                                    crate::imap_trace::record_unknown(sess.trace_id());
                                    data
                                }
                                Err(e) => {
                                    let msg = err(e);
                                    if stop_flag.load(Ordering::Acquire) || w_ctrl.stopped() {
                                        if let Ok(mut q) = queue.lock() {
                                            q.push_front(WorkChunk::Full { items, attempts });
                                        }
                                        break;
                                    }
                                    if is_transport_failure(&msg) {
                                        if let Ok(mut slot) = last_transport_err.lock() {
                                            *slot = Some(msg.clone());
                                        }
                                        if attempts < 2 {
                                            if let Ok(mut q) = queue.lock() {
                                                q.push_back(WorkChunk::Full {
                                                    items,
                                                    attempts: attempts + 1,
                                                });
                                            }
                                        } else {
                                            let _ = tx.send(WorkerMsg::FallbackFull(items));
                                        }
                                        if reconnects_used < 1
                                            && !stop_flag.load(Ordering::Acquire)
                                        {
                                            reconnects_used += 1;
                                            w_ctrl = Arc::new(ConnectionControl::default());
                                            if let Ok(mut list) = worker_controls.lock() {
                                                list.push(w_ctrl.clone());
                                            }
                                            match open_and_examine(&w_ctrl) {
                                                Ok(fresh) => {
                                                    sess = fresh;
                                                    continue;
                                                }
                                                Err(_) => break,
                                            }
                                        }
                                        break;
                                    }
                                    let _ = tx.send(WorkerMsg::FallbackFull(items));
                                    continue;
                                }
                            };
                            let fetch_ms = t0.elapsed().as_millis() as u64;
                            let parsed = match parse_full_fetch_multi(&fetched) {
                                Ok(map) => map,
                                Err(_) => {
                                    let _ = tx.send(WorkerMsg::FallbackFull(items));
                                    continue;
                                }
                            };
                            // 事务外并发解析 MIME 并原子写入 .eml 原件，彻底解放 SQLite 写锁。
                            let archive_guard = match store.archive_gate.read() {
                                Ok(g) => g,
                                Err(_) => {
                                    let _ = tx.send(WorkerMsg::FallbackFull(items));
                                    continue;
                                }
                            };
                            let mut rows = Vec::with_capacity(items.len());
                            let mut fb = Vec::new();
                            for item in items {
                                let Some(fetched_item) = parsed.get(&item.uid) else {
                                    fb.push(item);
                                    continue;
                                };
                                match store.prepare_ingest(full_account, folder, fetched_item.raw) {
                                    Ok(prepared) => {
                                        let size_mismatch = fetched_item
                                            .size
                                            .filter(|&sz| fetched_item.raw.len() != sz as usize)
                                            .map(|sz| (sz, fetched_item.raw.len()));
                                        rows.push(PreparedFullRow {
                                            item,
                                            prepared,
                                            read: fetched_item.read,
                                            star: fetched_item.star,
                                            has_flags: fetched_item.has_flags,
                                            server_date: fetched_item.server_date.clone(),
                                            size_mismatch,
                                        });
                                    }
                                    Err(_) => fb.push(item),
                                }
                            }
                            drop(archive_guard);
                            if tx
                                .send(WorkerMsg::FullBatch {
                                    rows,
                                    fallback: fb,
                                    fetch_ms,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
                if !w_ctrl.stopped() {
                    let _ = catch_unwind(AssertUnwindSafe(|| sess.logout()));
                }
            });
        }
        // 释放主线程发送端，所有 worker 退出后 rx 自动关闭。
        drop(tx);

        loop {
            if parent_control.is_some_and(|c| c.stopped()) {
                stopped_by_interrupt = true;
                shutdown_workers();
                break;
            }
            if account_stopped(store, account) {
                stopped_by_account = true;
                shutdown_workers();
                break;
            }
            if sync_cancelled() || should_yield() {
                stopped_by_partial = true;
                shutdown_workers();
                break;
            }
            if track_progress && folder_started.elapsed() > FOLDER_SYNC_BUDGET {
                let _ = store.log(&format!(
                    "{} 文件夹「{folder}」本轮已收满 {} 秒，先去下一个文件夹，剩余下轮接着收",
                    account.email,
                    FOLDER_SYNC_BUDGET.as_secs()
                ));
                stopped_by_partial = true;
                shutdown_workers();
                break;
            }
            let msg = match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match msg {
                WorkerMsg::FallbackHeaders(items) => fallback_headers.extend(items),
                WorkerMsg::FallbackFull(items) => fallback_full.extend(items),
                WorkerMsg::HeaderBatch { rows, fetch_ms } => {
                    if rows.is_empty() {
                        continue;
                    }
                    let commit_started = std::time::Instant::now();
                    let row_count = rows.len();
                    let res: Result<()> = (|| {
                        let mut db = store.db()?;
                        let tx_db = db
                            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                            .map_err(err)?;
                        let mut batch_added = 0u32;
                        let mut cleared = Vec::new();
                        let mut failed: Vec<(String, u32, String)> = Vec::new();
                        let mut warnings = Vec::new();
                        let mut rule_targets: Vec<(String, bool)> = Vec::new();
                        let mut rule_seen = HashSet::<String>::new();

                        for row in rows {
                            if !row.needs_header {
                                match row.preview {
                                    Some(preview) => {
                                        tx_db
                                            .execute(
                                                "UPDATE messages SET data=json_set(data,'$.preview',?4) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
                                                rusqlite::params![account.id, folder, row.remote, preview],
                                            )
                                            .map_err(err)?;
                                        crate::preview_backoff::clear_in(
                                            &tx_db,
                                            &account.id,
                                            folder,
                                            &row.remote,
                                        )?;
                                    }
                                    None if row.with_preview => {
                                        let kind = if row.had_text { "empty" } else { "error" };
                                        crate::preview_backoff::record_miss_in(
                                            &tx_db,
                                            &account.id,
                                            folder,
                                            &row.remote,
                                            kind,
                                            chrono::Utc::now(),
                                        )?;
                                    }
                                    None => {}
                                }
                                continue;
                            }
                            if let Some(error) = row.parse_error {
                                failed.push((row.failure_key, row.uid, error.clone()));
                                warnings.push(format!("UID {}：{error}", row.uid));
                                continue;
                            }
                            let Some(prepared) = row.prepared else {
                                continue;
                            };
                            tx_db.execute_batch("SAVEPOINT per_mail").map_err(err)?;
                            let extra = crate::store::HeaderExtra {
                                size: row.size,
                                attachments: row.attachments,
                                cc: Some(&row.cc),
                                priority: Some(&row.priority),
                                sender_on_behalf_of: Some(&row.sender_on_behalf_of),
                                server_date: row.server_date.as_deref(),
                                preview: row.preview.as_deref(),
                            };
                            let outcome = store.ingest_prepared_into(
                                &tx_db,
                                &header_account,
                                folder,
                                &row.remote,
                                prepared,
                                row.read,
                                row.star,
                                Some(&extra),
                            );
                            match outcome {
                                Ok(done) => {
                                    if row.preview.is_some() {
                                        crate::preview_backoff::clear_in(
                                            &tx_db,
                                            &account.id,
                                            folder,
                                            &row.remote,
                                        )?;
                                    } else if row.with_preview && (done.is_new || done.upgraded) {
                                        let kind = if row.had_text { "empty" } else { "error" };
                                        crate::preview_backoff::record_miss_in(
                                            &tx_db,
                                            &account.id,
                                            folder,
                                            &row.remote,
                                            kind,
                                            chrono::Utc::now(),
                                        )?;
                                    }
                                    tx_db.execute_batch("RELEASE per_mail").map_err(err)?;
                                    for w in done.warnings {
                                        warnings.push(format!("UID {}：{w}", row.uid));
                                    }
                                    if done.is_new {
                                        batch_added += 1;
                                    }
                                    cached_flags.push((row.remote.clone(), row.read, row.star));
                                    remote_ids.push(row.remote);
                                    cleared.push(row.failure_key);
                                    if rule_seen.insert(done.id.clone()) {
                                        rule_targets.push((done.id, false));
                                    }
                                }
                                Err(error) => {
                                    tx_db
                                        .execute_batch("ROLLBACK TO per_mail; RELEASE per_mail")
                                        .map_err(err)?;
                                    failed.push((row.failure_key, row.uid, error.clone()));
                                    warnings.push(format!("UID {}：{error}", row.uid));
                                }
                            }
                        }
                        if has_sync_failures && !cleared.is_empty() {
                            crate::store::Store::clear_sync_failures_in(
                                &tx_db,
                                &account.id,
                                folder,
                                &cleared,
                            )?;
                        }
                        tx_db.commit().map_err(err)?;
                        drop(db);
                        *count += batch_added;
                        if batch_added > 0 {
                            if track_progress {
                                increment_folder_local(batch_added);
                            }
                            updated();
                        }
                        store.maybe_checkpoint_wal(512);
                        let commit_ms = commit_started.elapsed().as_millis() as u64;
                        let _ = store.log(&format!(
                            "邮件头并行批次入库：{row_count} 封（新增 {batch_added}），网络 {fetch_ms}ms，入库 {commit_ms}ms"
                        ));
                        for (key, uid, error) in failed {
                            if !is_transport_failure(&error) {
                                let _ = store.record_sync_failure(
                                    &account.id,
                                    folder,
                                    &key,
                                    uid,
                                    "下载邮件头",
                                    &error,
                                    None,
                                );
                            }
                        }
                        for w in warnings {
                            let _ = store.log(&format!("文件夹「{folder}」{w}"));
                        }
                        for (id, remote_only) in rule_targets {
                            if deferred_rule_seen.insert(id.clone()) {
                                deferred_rule_targets.push((id, remote_only));
                            }
                        }
                        Ok(())
                    })();
                    if let Err(e) = res {
                        db_error = Some(e);
                        shutdown_workers();
                        break;
                    }
                }
                WorkerMsg::FullBatch {
                    rows,
                    fallback,
                    fetch_ms,
                } => {
                    fallback_full.extend(fallback);
                    if rows.is_empty() {
                        continue;
                    }
                    let commit_started = std::time::Instant::now();
                    let row_count = rows.len();
                    let res: Result<()> = (|| {
                        let mut latest = store.account(&account.id)?;
                        if !latest.enabled || !latest.same_connection(account) {
                            return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
                        }
                        if !store.should_save_folder(&latest, folder)? {
                            for entry in rows {
                                fallback_full.push(entry.item);
                            }
                            return Ok(());
                        }
                        latest.save_locally = true;
                        let mut db = store.db()?;
                        let tx_db = db
                            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                            .map_err(err)?;
                        let mut batch_added = 0u32;
                        let mut cleared = Vec::new();
                        let mut warnings = Vec::new();
                        let mut read_cache_cleanups = Vec::new();
                        let mut rule_targets: Vec<(String, bool)> = Vec::new();
                        let mut rule_seen = HashSet::<String>::new();
                        let mut pending_flag_merges = Vec::new();

                        for entry in rows {
                            if let Some((sz, actual)) = entry.size_mismatch {
                                warnings.push(format!(
                                    "文件夹「{folder}」UID {}：RFC822.SIZE 为 {sz}，完整响应为 {actual} 字节；按完整响应保存",
                                    entry.item.uid
                                ));
                            }
                            tx_db.execute_batch("SAVEPOINT per_full").map_err(err)?;
                            let step = (|| -> Result<crate::store::Ingested> {
                                let done = store.ingest_prepared_into(
                                    &tx_db,
                                    &latest,
                                    folder,
                                    &entry.item.stable_remote,
                                    entry.prepared,
                                    entry.read,
                                    entry.star,
                                    None,
                                )?;
                                if let Some(ref date) = entry.server_date {
                                    tx_db
                                        .execute(
                                            "UPDATE messages SET data=json_set(data,'$.serverDate',?4,'$.date',CASE WHEN json_extract(data,'$.date')='' THEN ?4 ELSE json_extract(data,'$.date') END) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
                                            rusqlite::params![account.id, folder, entry.item.stable_remote, date],
                                        )
                                        .map_err(err)?;
                                }
                                Ok(done)
                            })();
                            match step {
                                Ok(done) => {
                                    tx_db.execute_batch("RELEASE per_full").map_err(err)?;
                                    for w in done.warnings {
                                        warnings.push(format!(
                                            "文件夹「{folder}」邮件 {} 部分内容编码异常；完整原件将保留：{w}",
                                            entry.item.stable_remote
                                        ));
                                    }
                                    if done.is_new {
                                        batch_added += 1;
                                    } else if entry.has_flags {
                                        pending_flag_merges.push((
                                            entry.item.stable_remote.clone(),
                                            entry.read,
                                            entry.star,
                                        ));
                                    }
                                    if entry.has_flags {
                                        cached_flags.push((
                                            entry.item.stable_remote.clone(),
                                            entry.read,
                                            entry.star,
                                        ));
                                    }
                                    remote_ids.push(entry.item.stable_remote.clone());
                                    cleared.push(entry.item.failure_key.clone());
                                    read_cache_cleanups.push(done.id.clone());
                                    if rule_seen.insert(done.id.clone()) {
                                        rule_targets
                                            .push((done.id, !(done.is_new || done.upgraded)));
                                    }
                                }
                                Err(_) => {
                                    tx_db
                                        .execute_batch("ROLLBACK TO per_full; RELEASE per_full")
                                        .map_err(err)?;
                                    fallback_full.push(entry.item);
                                }
                            }
                        }
                        if has_sync_failures && !cleared.is_empty() {
                            crate::store::Store::clear_sync_failures_in(
                                &tx_db,
                                &account.id,
                                folder,
                                &cleared,
                            )?;
                        }
                        tx_db.commit().map_err(err)?;
                        drop(db);
                        let mut need_notify = batch_added > 0;
                        *count += batch_added;
                        if track_progress && batch_added > 0 {
                            increment_folder_local(batch_added);
                        }
                        if !pending_flag_merges.is_empty()
                            && store.merge_remote_flags(&latest, folder, &pending_flag_merges)? > 0
                        {
                            need_notify = true;
                        }
                        for mail_id in read_cache_cleanups {
                            let _ = crate::read_cache::remove_for_mail(store, &mail_id);
                        }
                        if need_notify {
                            updated();
                        }
                        store.maybe_checkpoint_wal(512);
                        let commit_ms = commit_started.elapsed().as_millis() as u64;
                        let _ = store.log(&format!(
                            "完整邮件并行批次入库：{row_count} 封（新增 {batch_added}），网络 {fetch_ms}ms，入库 {commit_ms}ms"
                        ));
                        for w in warnings {
                            let _ = store.log(&w);
                        }
                        for (id, remote_only) in rule_targets {
                            if deferred_rule_seen.insert(id.clone()) {
                                deferred_rule_targets.push((id, remote_only));
                            }
                        }
                        Ok(())
                    })();
                    if let Err(e) = res {
                        db_error = Some(e);
                        shutdown_workers();
                        break;
                    }
                }
            }
        }
    });

    // 全部网络并发拉取落盘后再统一跑一次规则，不阻塞 6-8 路 IMAP 并发收信。
    if !deferred_rule_targets.is_empty() && !stopped_by_account {
        if let Ok(rule_errors) = store.apply_rules_batch(&deferred_rule_targets) {
            for (_, error) in rule_errors {
                let _ = store.log(&format!("文件夹「{folder}」规则执行失败：{error}"));
            }
        }
    }

    if let Some(err_msg) = db_error {
        return Err(err_msg);
    }
    if stopped_by_account {
        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
    }
    if stopped_by_interrupt {
        return Ok(ParallelOutcome {
            partial: true,
            interrupted: true,
            fallback_headers: Vec::new(),
            fallback_full: Vec::new(),
        });
    }
    if stopped_by_partial {
        return Ok(ParallelOutcome {
            partial: true,
            interrupted: false,
            fallback_headers: Vec::new(),
            fallback_full: Vec::new(),
        });
    }

    let remaining = queue.into_inner().unwrap_or_default();
    if !remaining.is_empty() {
        if connected_workers.load(Ordering::Relaxed) == 0 {
            // 全部额外并发连接都被服务端拒掉：无缝回退到主连接完成，不报错不丢信。
            for chunk in remaining {
                match chunk {
                    WorkChunk::Headers { items, .. } => fallback_headers.extend(items),
                    WorkChunk::Full { items, .. } => fallback_full.extend(items),
                }
            }
        } else if let Some(transport_err) = last_transport_err.into_inner().ok().flatten() {
            return Err(transport_err);
        } else {
            return Ok(ParallelOutcome {
                partial: true,
                interrupted: false,
                fallback_headers,
                fallback_full,
            });
        }
    }

    Ok(ParallelOutcome {
        partial: false,
        interrupted: false,
        fallback_headers,
        fallback_full,
    })
}

/// 完整保存夹批量收取：单次 `UID FETCH <compressed_uids> (... BODY.PEEK[])`，
/// 事务外并发/顺序完成 MIME 解析与磁盘原件落盘，事务内一次性提交整批记录、
/// 服务器日期与失败记录清理；遇到非传输级错误自动回退到逐封重试路径，不丢容错边界。
#[allow(clippy::too_many_arguments)]
fn sync_full_batch<T: std::io::Read + Write>(
    store: &Store,
    account: &Account,
    session: &mut imap::Session<T>,
    folder: &str,
    batch: &[FullBatchItem],
    has_sync_failures: bool,
    track_progress: bool,
    control: Option<&Arc<ConnectionControl>>,
    count: &mut u32,
    updated: &impl Fn(),
    remote_ids: &mut Vec<String>,
    cached_flags: &mut Vec<(String, bool, bool)>,
) -> Result<FullBatchOutcome> {
    if batch.is_empty() {
        return Ok(FullBatchOutcome::Done(Vec::new()));
    }
    let interrupted = || control.is_some_and(|c| c.stopped());
    let mut latest = store.account(&account.id)?;
    if !latest.enabled || !latest.same_connection(account) {
        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
    }
    if !store.should_save_folder(&latest, folder)? {
        return Ok(FullBatchOutcome::Done(batch.to_vec()));
    }
    latest.save_locally = true;

    let uids: Vec<u32> = batch.iter().map(|item| item.uid).collect();
    let set = format_uid_ranges(&uids);
    let fetch_cmd = format!("UID FETCH {set} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])");
    crate::imap_trace::record_command(session.trace_id(), &fetch_cmd);
    let batch_started = std::time::Instant::now();
    let fetched = if interrupted() {
        return Ok(FullBatchOutcome::Interrupted);
    } else {
        session.run_command_and_read_response(fetch_cmd)
    };
    if interrupted() {
        return Ok(FullBatchOutcome::Interrupted);
    }
    let fetched = match fetched {
        Ok(data) => {
            crate::imap_trace::record_unknown(session.trace_id());
            data
        }
        Err(e) => {
            let msg = err(e);
            if is_transport_failure(&msg) {
                return Err(msg);
            }
            // 单封拒收或协议不兼容：回退逐封路径，保留单封 10 次重试与精确故障隔离。
            return Ok(FullBatchOutcome::Done(batch.to_vec()));
        }
    };
    let parsed = match parse_full_fetch_multi(&fetched) {
        Ok(map) => map,
        Err(_) => return Ok(FullBatchOutcome::Done(batch.to_vec())),
    };
    let fetch_ms = batch_started.elapsed().as_millis() as u64;

    // 事务外解析 MIME 并写原始 .eml 文件，彻底缩短 SQLite 写锁持有时间。
    let _archive = store.archive_gate.read().map_err(err)?;
    let mut latest = store.account(&account.id)?;
    if !latest.enabled || !latest.same_connection(account) {
        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
    }
    if !store.should_save_folder(&latest, folder)? {
        return Ok(FullBatchOutcome::Done(batch.to_vec()));
    }
    latest.save_locally = true;

    struct ReadyFull<'a> {
        item: &'a FullBatchItem,
        prepared: crate::store::PreparedIngest,
        read: bool,
        star: bool,
        has_flags: bool,
        server_date: Option<String>,
        size_mismatch: Option<(u32, usize)>,
    }
    let mut ready = Vec::with_capacity(batch.len());
    let mut fallback = Vec::new();
    for item in batch {
        let Some(fetched_item) = parsed.get(&item.uid) else {
            fallback.push(item.clone());
            continue;
        };
        match store.prepare_ingest(&latest, folder, fetched_item.raw) {
            Ok(prepared) => {
                let size_mismatch = fetched_item
                    .size
                    .filter(|&sz| fetched_item.raw.len() != sz as usize)
                    .map(|sz| (sz, fetched_item.raw.len()));
                ready.push(ReadyFull {
                    item,
                    prepared,
                    read: fetched_item.read,
                    star: fetched_item.star,
                    has_flags: fetched_item.has_flags,
                    server_date: fetched_item.server_date.clone(),
                    size_mismatch,
                });
            }
            Err(_) => {
                fallback.push(item.clone());
            }
        }
    }
    if ready.is_empty() {
        return Ok(FullBatchOutcome::Done(fallback));
    }

    let mut db = store.db()?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let mut batch_added = 0u32;
    let mut cleared = Vec::new();
    let mut warnings = Vec::new();
    let mut read_cache_cleanups = Vec::new();
    let mut rule_targets: Vec<(String, bool)> = Vec::new();
    let mut rule_seen = std::collections::HashSet::<String>::new();
    let mut pending_flag_merges = Vec::new();

    for entry in ready {
        if let Some((sz, actual)) = entry.size_mismatch {
            warnings.push(format!(
                "文件夹「{folder}」UID {}：RFC822.SIZE 为 {sz}，完整响应为 {actual} 字节；按完整响应保存",
                entry.item.uid
            ));
        }
        tx.execute_batch("SAVEPOINT per_full").map_err(err)?;
        let res = (|| -> Result<crate::store::Ingested> {
            let done = store.ingest_prepared_into(
                &tx,
                &latest,
                folder,
                &entry.item.stable_remote,
                entry.prepared,
                entry.read,
                entry.star,
                None,
            )?;
            if let Some(ref date) = entry.server_date {
                tx.execute(
                    "UPDATE messages SET data=json_set(data,'$.serverDate',?4,'$.date',CASE WHEN json_extract(data,'$.date')='' THEN ?4 ELSE json_extract(data,'$.date') END) \
                     WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
                    rusqlite::params![account.id, folder, entry.item.stable_remote, date],
                )
                .map_err(err)?;
            }
            Ok(done)
        })();
        match res {
            Ok(done) => {
                tx.execute_batch("RELEASE per_full").map_err(err)?;
                for w in done.warnings {
                    warnings.push(format!(
                        "文件夹「{folder}」邮件 {} 部分内容编码异常；完整原件将保留：{w}",
                        entry.item.stable_remote
                    ));
                }
                if done.is_new {
                    batch_added += 1;
                } else if entry.has_flags {
                    pending_flag_merges.push((
                        entry.item.stable_remote.clone(),
                        entry.read,
                        entry.star,
                    ));
                }
                if entry.has_flags {
                    cached_flags.push((
                        entry.item.stable_remote.clone(),
                        entry.read,
                        entry.star,
                    ));
                }
                remote_ids.push(entry.item.stable_remote.clone());
                cleared.push(entry.item.failure_key.clone());
                read_cache_cleanups.push(done.id.clone());
                if rule_seen.insert(done.id.clone()) {
                    rule_targets.push((done.id, !(done.is_new || done.upgraded)));
                }
            }
            Err(_) => {
                tx.execute_batch("ROLLBACK TO per_full; RELEASE per_full")
                    .map_err(err)?;
                fallback.push(entry.item.clone());
            }
        }
    }
    if has_sync_failures && !cleared.is_empty() {
        crate::store::Store::clear_sync_failures_in(&tx, &account.id, folder, &cleared)?;
    }
    tx.commit().map_err(err)?;
    drop(db);
    drop(_archive);

    let mut need_notify = batch_added > 0;
    *count += batch_added;
    if track_progress && batch_added > 0 {
        increment_folder_local(batch_added);
    }
    if !pending_flag_merges.is_empty()
        && store.merge_remote_flags(&latest, folder, &pending_flag_merges)? > 0
    {
        need_notify = true;
    }
    for mail_id in read_cache_cleanups {
        let _ = crate::read_cache::remove_for_mail(store, &mail_id);
    }
    if need_notify {
        updated();
    }
    for w in warnings {
        let _ = store.log(&w);
    }
    for (_, error) in store.apply_rules_batch(&rule_targets)? {
        let _ = store.log(&format!("文件夹「{folder}」规则执行失败：{error}"));
    }
    let total_ms = batch_started.elapsed().as_millis() as u64;
    let _ = store.log(&format!(
        "完整邮件批量收取完成：{} 封（新增 {}），网络 {}ms，总计 {}ms",
        batch.len().saturating_sub(fallback.len()),
        batch_added,
        fetch_ms,
        total_ms
    ));
    Ok(FullBatchOutcome::Done(fallback))
}

#[allow(clippy::too_many_arguments)]
fn sync_header_batch<T: std::io::Read + Write>(
    store: &Store,
    account: &Account,
    session: &mut imap::Session<T>,
    folder: &str,
    validity: Option<u32>,
    batch: &[HeaderBatchItem],
    has_sync_failures: bool,
    with_preview: bool,
    count: &mut u32,
    updated: &impl Fn(),
    remote_ids: &mut Vec<String>,
    cached_flags: &mut Vec<(String, bool, bool)>,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let current = store.account(&account.id)?;
    if !current.enabled || !current.same_connection(account) {
        return Err(SYNC_STOPPED_BY_ACCOUNT_CHANGE.into());
    }
    let mut current = current;
    current.save_locally = false;
    let uids: Vec<u32> = batch.iter().map(|item| item.uid).collect();
    let set = format_uid_ranges(&uids);
    let item_by_uid: std::collections::HashMap<u32, &HeaderBatchItem> =
        batch.iter().map(|item| (item.uid, item)).collect();
    let query = if with_preview {
        "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)] BODY.PEEK[TEXT]<0.2048>)"
    } else {
        "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)])"
    };
    let batch_started = std::time::Instant::now();
    let fetches = {
        crate::imap_trace::record_command(session.trace_id(), &format!("UID FETCH {set} (headers)"));
        match session.uid_fetch(set, query) {
            Ok(f) => {
                crate::imap_trace::record_status(session.trace_id(), "OK");
                f
            }
            Err(e) => return Err(err(e)),
        }
    };
    let fetch_ms = batch_started.elapsed().as_millis() as u64;
    let mut ingest_ms = 0u64;
    let mut batch_added = 0u32;
    let mut db = store.db()?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let mut warnings = Vec::new();
    let mut rule_targets: Vec<(String, bool)> = Vec::new();
    let mut rule_seen = std::collections::HashSet::<String>::new();
    let mut cleared: Vec<String> = Vec::new();
    let mut failed: Vec<(String, u32, String)> = Vec::new();
    for fetch in fetches.iter() {
        let Some(uid) = fetch.uid else { continue };
        let Some(&item) = item_by_uid.get(&uid) else {
            continue;
        };
        if !item.needs_header {
            let hint = fetch.header().and_then(charset_from_header);
            let preview = snippet_of_hinted(&fetch, hint)
                .map(|text| crate::store::Store::tidy_preview(&text))
                .filter(|text| !text.is_empty());
            match preview {
                Some(preview) => {
                    if let Some(remote) = item.stable_remote.as_deref() {
                        tx.execute(
                            "UPDATE messages SET data=json_set(data,'$.preview',?4) WHERE id IN (SELECT mail_id FROM sources WHERE account_id=?1 AND folder=?2 AND remote_id=?3)",
                            rusqlite::params![account.id, folder, remote, preview],
                        )
                        .map_err(err)?;
                        crate::preview_backoff::clear_in(&tx, &account.id, folder, remote)?;
                    }
                }
                None => {
                    if let Some(remote) = item.stable_remote.as_deref() {
                        let now = chrono::Utc::now();
                        let kind = if fetch.text().is_some() {
                            "empty"
                        } else {
                            "error"
                        };
                        crate::preview_backoff::record_miss_in(
                            &tx,
                            &account.id,
                            folder,
                            remote,
                            kind,
                            now,
                        )?;
                    }
                }
            }
            continue;
        }
        tx.execute_batch("SAVEPOINT per_mail").map_err(err)?;
        let mail_started = std::time::Instant::now();
        let outcome = (|| -> Result<Option<(String, String)>> {
            let header = fetch.header().ok_or("服务器未返回邮件头")?;
            let read = fetch
                .flags()
                .iter()
                .any(|flag| matches!(flag, imap::types::Flag::Seen));
            let star = fetch
                .flags()
                .iter()
                .any(|flag| matches!(flag, imap::types::Flag::Flagged));
            let attachments = fetch.bodystructure().map(structure_has_attachment);
            let date = fetch.internal_date().map(|date| date.to_rfc3339());
            let hint = fetch.header().and_then(charset_from_header);
            let preview = if with_preview {
                snippet_of_hinted(&fetch, hint)
                    .map(|text| crate::store::Store::tidy_preview(&text))
                    .filter(|text| !text.is_empty())
            } else {
                None
            };
            let (cc, priority, sender_on_behalf_of) =
                archive::header_metadata(header).map_err(err)?;
            let remote = match item.stable_remote.clone() {
                Some(remote) => remote,
                None => format!("content:{uid}:{}", archive::digest(header)),
            };
            let extra = crate::store::HeaderExtra {
                size: fetch.size,
                attachments,
                cc: Some(&cc),
                priority: Some(&priority),
                sender_on_behalf_of: Some(&sender_on_behalf_of),
                server_date: date.as_deref(),
                preview: preview.as_deref(),
            };
            let done = store.ingest_into(
                &tx,
                &current,
                folder,
                &remote,
                header,
                read,
                star,
                Some(&extra),
            )?;
            let id = done.id.clone();
            if preview.is_some() {
                crate::preview_backoff::clear_in(&tx, &account.id, folder, &remote)?;
            } else if with_preview && (done.is_new || done.upgraded) {
                let kind = if fetch.text().is_some() {
                    "empty"
                } else {
                    "error"
                };
                crate::preview_backoff::record_miss_in(
                    &tx,
                    &account.id,
                    folder,
                    &remote,
                    kind,
                    chrono::Utc::now(),
                )?;
            }
            for warning in done.warnings {
                warnings.push(format!("UID {uid}：{warning}"));
            }
            if done.is_new {
                batch_added += 1;
            }
            if rule_seen.insert(id.clone()) {
                rule_targets.push((id.clone(), false));
            }
            Ok(Some((remote, id)))
        })();
        ingest_ms += mail_started.elapsed().as_millis() as u64;
        match outcome {
            Ok(Some((remote, _id))) => {
                tx.execute_batch("RELEASE per_mail").map_err(err)?;
                if let Some(validity) = validity {
                    cached_flags.push((
                        format!("{validity}:{uid}"),
                        fetch
                            .flags()
                            .iter()
                            .any(|flag| matches!(flag, imap::types::Flag::Seen)),
                        fetch
                            .flags()
                            .iter()
                            .any(|flag| matches!(flag, imap::types::Flag::Flagged)),
                    ));
                }
                remote_ids.push(remote);
                cleared.push(item.failure_key.clone());
            }
            Err(error) => {
                tx.execute_batch("ROLLBACK TO per_mail; RELEASE per_mail")
                    .map_err(err)?;
                failed.push((item.failure_key.clone(), uid, error.clone()));
                warnings.push(format!("UID {uid}：{error}"));
            }
            Ok(None) => {
                tx.execute_batch("RELEASE per_mail").map_err(err)?;
            }
        }
    }
    // 同步失败清理合进本批同一个事务（无历史失败时零额外写入，消除原来批后 500 次独立写事务）。
    if has_sync_failures && !cleared.is_empty() {
        crate::store::Store::clear_sync_failures_in(&tx, &account.id, folder, &cleared)?;
    }
    tx.commit().map_err(err)?;
    drop(db);
    *count += batch_added;
    if batch_added > 0 {
        increment_folder_local(batch_added);
        // 整批提交落盘后再发一次 UI 刷新，消除循环内 500 次提前事件争抢写锁。
        updated();
    }
    let total_ms = batch_started.elapsed().as_millis() as u64;
    let _ = store.log(&format!(
        "邮件头批量收取完成：{} 封，网络 {}ms，解析写入 {}ms，提交 {}ms",
        batch.len(),
        fetch_ms,
        ingest_ms,
        total_ms.saturating_sub(fetch_ms + ingest_ms)
    ));
    // Yield briefly for UI writes without throttling throughput.
    std::thread::sleep(std::time::Duration::from_millis(2));
    for (key, uid, error) in failed {
        if !is_transport_failure(&error) {
            let _ = store.record_sync_failure(
                &account.id,
                folder,
                &key,
                uid,
                "下载邮件头",
                &error,
                None,
            );
        }
    }
    for warning in warnings {
        let _ = store.log(&format!("文件夹「{folder}」{warning}"));
    }
    for (_, error) in store.apply_rules_batch(&rule_targets)? {
        let _ = store.log(&format!("文件夹「{folder}」规则执行失败：{error}"));
    }
    Ok(())
}
#[cfg(test)]
mod remote_tests {
    use super::*;
    #[test]
    fn snippet_decodes_a_base64_body_prefix() {
        let raw = b"RGVhciBCZXJrZQ0KDQpIb3BlIHRoaXMgZW1haWwgZmluZHMgeW91IHdlbGwuDQoNCkJlc3QgcmVnYXJkcywNCkJlcmtlIERFTUlS";
        let out = snippet_text(raw).expect("a base64 body prefix must decode");
        assert!(out.starts_with("Dear Berke"), "{out}");
    }

    #[test]
    fn snippet_rejects_a_base64_payload_that_decodes_to_noise() {
        let raw = b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert!(snippet_text(raw).is_none());
    }

    #[test]
    fn snippet_decodes_quoted_printable_before_extracting_text() {
        let raw = b"This is a multipart message in MIME format.=20=20\r\n\r\nDear,=20=20Please quote 2x20GP=20IZMIT.";
        assert_eq!(
            snippet_text(raw).as_deref(),
            Some("Dear, Please quote 2x20GP IZMIT.")
        );
    }

    #[test]
    fn snippet_drops_a_slice_that_is_only_the_multipart_notice() {
        let raw = b"This is a multipart message in MIME format.=20=20\r\n\r\n";
        assert!(snippet_text(raw).is_none());
    }

    #[test]
    fn snippet_skips_multipart_structure_and_keeps_the_body_text() {
        let raw = b"This is a multi-part message in MIME format.\r\n\r\n------=_001_NextPart_000\r\nContent-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: 8bit\r\n\r\nPlease quote IZMIT for 2x20GP.\r\n";
        assert_eq!(
            snippet_text(raw).as_deref(),
            Some("Please quote IZMIT for 2x20GP.")
        );
    }

    #[test]
    fn snippet_rejects_a_slice_that_is_only_mime_structure() {
        let raw = b"This is a multi-part message in MIME format.\r\n\r\n------=_001_NextPart_000\r\nContent-Type: text/html; charset=\"utf-8\"\r\n";
        assert!(snippet_text(raw).is_none());
    }

    #[test]
    fn snippet_reads_text_out_of_an_html_part_and_drops_stylesheet_text() {
        // HTML markup is mostly punctuation, which used to fail the plain-ratio
        // gate and leave the whole list row blank.
        let raw = b"Content-Type: text/html; charset=\"utf-8\"\r\nContent-Transfer-Encoding: 7bit\r\n\r\n<html><head><style>.ExternalClass{display:block!important}</style></head><body><div>Dear Gary,</div><div>Please find the invoice attached.</div></body></html>";
        let out = snippet_text(raw).expect("an HTML part must still yield text");
        assert!(out.contains("Dear Gary"), "{out}");
        assert!(!out.contains("ExternalClass"), "{out}");
    }

    #[test]
    fn snippet_survives_a_nested_multipart_wrapper() {
        let raw = b"------=_001_NextPart_000\r\nContent-Type: multipart/related;\r\n\tboundary=\"----=_002_NextPart_000\"\r\n\r\n------=_002_NextPart_000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nDear Danny please kindly contact the shipper\r\n";
        let out = snippet_text(raw).expect("nested multipart must reach the text part");
        assert!(out.contains("Dear Danny"), "{out}");
    }

    #[test]
    fn snippet_decodes_html_entities() {
        let raw =
            b"Content-Type: text/html; charset=utf-8\r\n\r\n<p>SO&nbsp;confirmed &amp; booked</p>";
        let out = snippet_text(raw).expect("entities must not block extraction");
        assert!(out.contains("SO confirmed & booked"), "{out}");
    }

    #[test]
    fn snippet_decodes_a_base64_text_part_inside_a_multipart_wrapper() {
        // The shape every Chinese provider sends: a multipart wrapper, then a
        // base64 text/plain part. Judging the wrapper by "is it readable ASCII"
        // before decoding hands the user a wall of base64 instead of the body.
        let raw = b"\r\n------=_001_NextPart_000\r\nContent-Type: multipart/alternative;\r\n\tboundary=\"----=_002_NextPart_000\"\r\n\r\n------=_002_NextPart_000\r\nContent-Type: text/plain; charset=\"UTF-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8gdGVhbSwgdGhlIHNoaXBtZW50IGlzIHJlYWR5IGFuZCBib29rZWQgb24gZGVjaw==";
        let out = snippet_text(raw).expect("a base64 text part must be decoded");
        assert!(out.contains("Hello team, the shipment is ready"), "{out}");
        assert!(
            !out.contains("SGVsbG8"),
            "raw base64 leaked into the preview: {out}"
        );
    }

    #[test]
    fn snippet_decodes_foxmail_nested_gb2312_base64_and_html_qp_slices() {
        let plain_gbk = encoding_rs::GBK
            .encode("Dear ALL\r\n\r\n危险品附加费(DG.ADD)收费标准: $400/TEU\r\nCARRIER EMC\r\n")
            .0
            .into_owned();
        let plain_b64 = base64::engine::general_purpose::STANDARD.encode(&plain_gbk);
        let full = format!(
            "This is a multi-part message in MIME format.\r\n\r\n\
------=_001_NextPart622415005748_=----\r\n\
Content-Type: multipart/alternative;\r\n\tboundary=\"----=_002_NextPart506568518437_=----\"\r\n\r\n\
------=_002_NextPart506568518437_=----\r\n\
Content-Type: text/plain;\r\n\tcharset=\"GB2312\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\n\
{plain_b64}\r\n\r\n\
------=_002_NextPart506568518437_=----\r\n\
Content-Type: text/html;\r\n\tcharset=\"GB2312\"\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\n\
<html><body><div>Dear=20ALL</div><div>=CE=A3=CF=D5=C6=B7</div></body></html>\r\n"
        );
        let bytes = full.as_bytes();
        let slice_512 = &bytes[..bytes.len().min(512)];
        let slice_4096 = &bytes[..bytes.len().min(4096)];
        for (label, slice) in [("512", slice_512), ("4096", slice_4096)] {
            let out = snippet_text(slice).unwrap_or_else(|| panic!("slice {label} returned None"));
            assert!(out.contains("Dear ALL"), "slice {label}: {out}");
            assert!(out.contains("危险品附加费"), "slice {label}: {out}");
            assert!(!out.contains('\u{FFFD}'), "slice {label}: {out}");
        }
    }

    #[test]
    fn snippet_decodes_rfc2047_encoded_words_in_preview() {
        let encoded = format!(
            "From: Winpax-Echo To: winpax Subject: =?UTF-8?B?{}?= Body text follows.",
            base64::engine::general_purpose::STANDARD.encode("Fw: 第二阶段管控措施")
        );
        let out = snippet_text(encoded.as_bytes()).expect("RFC 2047 preview must decode");
        assert!(out.contains("第二阶段管控措施"), "{out}");
        assert!(!out.contains("=?UTF-8?B?"), "{out}");
    }

    #[test]
    fn snippet_decodes_short_base64_in_deeply_nested_multipart_and_never_leaks_raw_base64() {
        let miao_slice = concat!(
            "--_016_c1c071c9ce9c491fb4cf067c7c679712cargopartnercom_\r\n",
            "Content-Type: multipart/related;\r\n",
            "\tboundary=\"_015_c1c071c9ce9c491fb4cf067c7c679712cargopartnercom_\";\r\n",
            "\ttype=\"multipart/alternative\"\r\n\r\n",
            "--_015_c1c071c9ce9c491fb4cf067c7c679712cargopartnercom_\r\n",
            "Content-Type: multipart/alternative;\r\n",
            "\tboundary=\"_000_c1c071c9ce9c491fb4cf067c7c679712cargopartnercom_\"\r\n\r\n",
            "--_000_c1c071c9ce9c491fb4cf067c7c679712cargopartnercom_\r\n",
            "Content-Type: text/plain; charset=\"utf-8\"\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\n",
            "RGVhciBDbGllbnQNCg0"
        );
        let decoded = snippet_text(miao_slice.as_bytes()).expect("19-byte explicit base64 decodes");
        assert_eq!(decoded, "Dear Client");
        assert!(!decoded.contains("RGVhci"));

        // Even when truncated to 5 chars (< 12 min_len), explicit base64 must NEVER leak raw tokens.
        let tiny_slice = &miao_slice[..miao_slice.len() - 14];
        assert_eq!(snippet_text(tiny_slice.as_bytes()), None);
    }

    #[test]
    fn preview_outcome_log_deduplicates_repeated_empty_misses_within_window() {
        let root = std::path::Path::new("/tmp/preview-dedup-test-root");
        let miss = PreviewOutcome {
            requested: 20,
            filled: 0,
            unreadable: 20,
            unanswered: 0,
            ..Default::default()
        };
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &miss, 1_000),
            Some(0)
        );
        // Same miss signature within 10-minute window is suppressed.
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &miss, 1_120),
            None
        );
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &miss, 1_300),
            None
        );
        // After window expires, emits once with suppressed repeat count = 2.
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &miss, 1_700),
            Some(2)
        );
        // A filled outcome always logs immediately and flushes prior suppressed count.
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &miss, 1_710),
            None
        );
        let filled = PreviewOutcome {
            requested: 5,
            filled: 3,
            unreadable: 2,
            unanswered: 0,
            ..Default::default()
        };
        assert_eq!(
            should_emit_preview_outcome_log(root, "INBOX", &filled, 1_720),
            Some(1)
        );
    }

    #[test]
    fn protocol_panic_returns_an_error_without_poisoning_the_folder_gate() {
        let gate = crate::sync_control::FolderGate::default();
        {
            let _folder = gate.lock().unwrap();
            let result: Result<()> = guard_imap(|| panic!("synthetic protocol parser panic"));
            assert!(result.unwrap_err().contains("邮件协议库处理响应异常"));
        }
        assert!(gate.try_lock().is_ok());
    }

    fn attachment_name_fixture(value: &[u8], literal: bool) -> (Vec<u8>, Vec<u8>) {
        let raw = b"From: sender@example.com\r\nSubject: Legacy attachment\r\nDate: Mon, 29 Mar 2021 17:48:00 +0800\r\n\r\n".to_vec();
        // Match the observed shape, with entirely synthetic names and headers.
        let mut response = b"* 706 FETCH (UID 1339 FLAGS (\\Seen) INTERNALDATE \"29-Mar-2021 17:48:00 +0800\" RFC822.SIZE 108692 BODYSTRUCTURE ((\"TEXT\" \"HTML\" (\"charset\" \"UTF-8\") NIL NIL \"BASE64\" 96788 1242 NIL NIL NIL)(\"APPLICATION\" \"OCTET-STREAM\" (\"name\" \"encoded-name\") \"synthetic-content-id\" NIL \"BASE64\" 9294 NIL (\"attachment\" (\"filename\" ".to_vec();
        if literal {
            response.extend_from_slice(format!("{{{}}}\r\n", value.len()).as_bytes());
            response.extend_from_slice(value);
        } else {
            response.push(b'"');
            response.extend_from_slice(value);
            response.push(b'"');
        }
        response.extend_from_slice(
            b")) NIL) \"MIXED\" (\"BOUNDARY\" \"synthetic-boundary\") NIL NIL) ",
        );
        response.extend_from_slice(format!("BODY[HEADER] {{{}}}\r\n", raw.len()).as_bytes());
        response.extend_from_slice(&raw);
        response.extend_from_slice(b")\r\na2 OK FETCH completed\r\n");
        (response, raw)
    }
    #[test]
    fn legacy_filename_metadata_keeps_headers_attachment_and_following_completion() {
        for literal in [false, true] {
            let (response, raw) = attachment_name_fixture(b"legacy_\xd6\xd0\xce\xc4.pdf", literal);
            let (headers, size, read) = parse_header_fetch(&response, 1339).unwrap();
            assert_eq!(headers, raw);
            assert_eq!(size, Some(108692));
            assert!(read);
            assert_eq!(header_attachments(&response, 1339).unwrap(), Some(true));
            assert_eq!(
                internal_dates(&response).unwrap()[0].1,
                "2021-03-29T17:48:00+08:00"
            );
            let (rest, _) = imap_proto::parse_response(&response).unwrap();
            assert!(imap_proto::parse_response(rest).unwrap().0.is_empty());
            // A header FETCH must still never be treated as complete MIME.
            assert!(parse_full_fetch(&response, 1339).is_err());
            assert!(response.windows(4).any(|v| v == b"\xd6\xd0\xce\xc4"));
        }
    }
    #[test]
    fn valid_utf8_filename_remains_exact_in_structure() {
        let filename = "测试附件.pdf";
        let (response, _) = attachment_name_fixture(filename.as_bytes(), false);
        let (_, imap_proto::Response::Fetch(_, attrs)) =
            imap_proto::parse_response(&response).unwrap()
        else {
            panic!("not FETCH")
        };
        let body = attrs
            .iter()
            .find_map(|a| match a {
                imap_proto::AttributeValue::BodyStructure(body) => Some(body),
                _ => None,
            })
            .unwrap();
        let imap_proto::BodyStructure::Multipart { bodies, .. } = body else {
            panic!("not multipart")
        };
        let imap_proto::BodyStructure::Basic { common, .. } = &bodies[1] else {
            panic!("not attachment")
        };
        assert_eq!(
            common
                .disposition
                .as_ref()
                .unwrap()
                .params
                .as_ref()
                .unwrap()[0],
            ("filename", filename)
        );
    }
    #[test]
    fn filename_compatibility_does_not_relax_other_parameters_or_encoding() {
        for structure in [
            b"* 1 FETCH (BODYSTRUCTURE (\"TEXT\" \"HTML\" (\"charset\" \"\xff\") NIL NIL \"BASE64\" 4 1))\r\n".as_slice(),
            b"* 1 FETCH (BODYSTRUCTURE ((\"TEXT\" \"HTML\" NIL NIL NIL \"7BIT\" 4 1) \"MIXED\" (\"boundary\" \"\xff\")))\r\n".as_slice(),
            b"* 1 FETCH (BODYSTRUCTURE (\"APPLICATION\" \"OCTET-STREAM\" NIL NIL NIL \"\xff\" 4))\r\n".as_slice(),
        ] {
            assert!(imap_proto::parse_response(structure).is_err());
        }
    }
    #[test]
    fn legacy_filename_compatibility_rejects_truncated_values_and_header_literals() {
        for literal in [false, true] {
            let (response, _) = attachment_name_fixture(b"legacy_\xff.pdf", literal);
            let start = response.windows(7).position(|v| v == b"legacy_").unwrap();
            assert!(imap_proto::parse_response(&response[..start + 8]).is_err());
            let header = response.windows(5).position(|v| v == b"From:").unwrap();
            assert!(imap_proto::parse_response(&response[..header + 10]).is_err());
        }
    }
    #[test]
    fn nil_transfer_encoding_keeps_multipart_headers_and_following_response() {
        use imap_proto::{
            parse_response, AttributeValue, BodyStructure, ContentEncoding, Response,
        };
        // Sanitized structure observed on Tencent: the plain alternative has
        // no Content-Transfer-Encoding header, reported as an unquoted NIL.
        let raw = b"From: sender@example.com\r\nSubject: Missing encoding\r\n\r\n";
        let mut response = b"* 1 FETCH (UID 12 FLAGS (\\Seen) RFC822.SIZE 5500 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"charset\" \"UTF-8\" \"format\" \"flowed\" \"delsp\" \"yes\") NIL NIL NIL 364 12 NIL NIL NIL)(\"TEXT\" \"HTML\" (\"charset\" \"UTF-8\") NIL NIL \"QUOTED-PRINTABLE\" 664 12 NIL NIL NIL) \"ALTERNATIVE\" (\"BOUNDARY\" \"synthetic-boundary\") NIL NIL) ".to_vec();
        response.extend_from_slice(format!("BODY[HEADER] {{{}}}\r\n", raw.len()).as_bytes());
        response.extend_from_slice(raw);
        response.extend_from_slice(b")\r\n");
        let (headers, size, read) = parse_header_fetch(&response, 12).unwrap();
        assert_eq!(headers, raw);
        assert_eq!(size, Some(5500));
        assert!(read);
        assert_eq!(header_attachments(&response, 12).unwrap(), Some(false));
        let (_, parsed) = parse_response(&response).unwrap();
        let Response::Fetch(_, attributes) = parsed else {
            panic!("not a FETCH")
        };
        let parts = attributes
            .iter()
            .find_map(|attr| match attr {
                AttributeValue::BodyStructure(BodyStructure::Multipart { bodies, .. }) => {
                    Some(bodies)
                }
                _ => None,
            })
            .unwrap();
        let BodyStructure::Text { other, .. } = &parts[0] else {
            panic!("not TEXT")
        };
        assert_eq!(other.transfer_encoding, ContentEncoding::SevenBit);
        let BodyStructure::Text { other, .. } = &parts[1] else {
            panic!("not TEXT")
        };
        assert_eq!(other.transfer_encoding, ContentEncoding::QuotedPrintable);
        assert!(parse_response(&response[..response.len() - 5]).is_err());
        response.extend_from_slice(b"a7 OK FETCH completed\r\n");
        let (remaining, _) = parse_response(&response).unwrap();
        let (remaining, _) = parse_response(remaining).unwrap();
        assert!(remaining.is_empty());
    }
    #[test]
    fn headers_and_internal_dates_preserve_old_dates_without_full_download() {
        let raw = b"From: a@example.com\r\nSubject: Old mail\r\n\r\n";
        let mut response=format!("* 1 FETCH (UID 12 FLAGS (\\Seen) INTERNALDATE \"29-Mar-2021 17:48:00 +0800\" RFC822.SIZE 900 BODY[HEADER] {{{}}}\r\n",raw.len()).into_bytes();
        response.extend_from_slice(raw);
        response.extend_from_slice(b")\r\n");
        let (headers, size, read) = parse_header_fetch(&response, 12).unwrap();
        assert_eq!(headers, raw);
        assert_eq!(size, Some(900));
        assert!(read);
        assert_eq!(
            internal_dates(&response).unwrap()[0].1,
            "2021-03-29T17:48:00+08:00"
        );
        assert!(parse_full_fetch(&response, 12).is_err());
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    #[test]
    fn protocol_outline_redacts_private_strings_and_mime_literals() {
        let data = b"* 3 FETCH (UID 42 BODYSTRUCTURE (\"TEXT\" \"private@example.com\" NIL) BODY[HEADER] {22}\r\nprivate mail content!! INTERNALDATE \"secret date\")\r\n";
        let result = response_outline(data);
        assert!(result.contains("UID 42"));
        assert!(result.contains("<literal>"));
        assert!(!result.contains("private"));
        assert!(!result.contains("secret"));
        assert!(!result.contains("example"));
    }
    #[test]
    fn protocol_outline_shows_only_fixed_mime_tokens_and_invalid_utf8_length() {
        let data = b"* 1 FETCH (BODYSTRUCTURE (\"IMAGE\" \"JPEG\" (\"NAME\" \"\xd6\xd0\xce\xc4.jpg\") NIL NIL \"BASE64\" 9294 NIL (\"INLINE\" (\"FILENAME\" \"secret.png\")) NIL))\r\n";
        let result = response_outline(data);
        assert!(result.contains("\"IMAGE\" \"JPEG\""));
        assert!(result.contains("\"NAME\" \"<non-utf8:8 bytes>\""));
        assert!(result.contains("\"BASE64\""));
        assert!(result.contains("\"INLINE\""));
        assert!(!result.contains("secret"));
        assert!(!result.contains(".jpg"));
        assert!(!result.contains(".png"));
    }
    #[test]
    fn protocol_outline_keeps_escaped_and_unterminated_values_private() {
        for data in [
            b"\"TEXT\\\"private\"".as_slice(),
            b"\"unclosed private".as_slice(),
        ] {
            assert!(!response_outline(data).contains("private"));
        }
    }
}

pub(crate) fn apply_server_flag(
    a: &Account,
    op: &crate::operations::Operation,
) -> std::result::Result<(), crate::operations::Failure> {
    use crate::operations::Failure;
    let secret = auth::credentials(a).map_err(Failure::Retry)?;
    let mut session = imap_session(a, &secret).map_err(Failure::Retry)?;
    let result = apply_flag_session(&mut session, op);
    // Dropping the connection does not expunge. Never issue CLOSE/EXPUNGE.
    drop(session);
    result
}
fn flag_error(stage: &str, e: imap::error::Error) -> crate::operations::Failure {
    use crate::operations::Failure;
    match e {
        imap::error::Error::No(_) | imap::error::Error::Bad(_) => {
            if e.to_string()
                .to_ascii_lowercase()
                .contains("need to select first")
            {
                Failure::Blocked(format!(
                    "{stage}失败：服务器未保持该文件夹的选择状态，无法同步此目录。本地状态已保留"
                ))
            } else {
                Failure::Blocked(format!("{stage}失败，服务器拒绝状态同步：{e}"))
            }
        }
        _ => Failure::Retry(format!("{stage}连接失败，将自动重试：{e}")),
    }
}
fn apply_flag_session<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    op: &crate::operations::Operation,
) -> std::result::Result<(), crate::operations::Failure> {
    use crate::operations::{remote_identity, Failure};
    use imap::types::Flag;
    let blocked = |s: &str| Failure::Blocked(s.into());
    let (validity, uid, content_hash) =
        remote_identity(&op.remote_id).ok_or_else(|| blocked("服务器邮件标识无效，请重新收取"))?;
    let flag = match op.action.as_str() {
        "read" => Flag::Seen,
        "star" => Flag::Flagged,
        _ => return Err(blocked("不支持的服务器动作")),
    };
    // SELECT is deliberately the last mailbox selection before STORE. STATUS
    // may deselect on Tencent servers, so don't use the read-only recovery helper.
    let mailbox = session
        .select(&op.folder)
        .map_err(|e| flag_error("打开文件夹", e))?;
    if let Some(expected) = validity {
        if mailbox.uid_validity != Some(expected) {
            return Err(blocked(
                "服务器文件夹的邮件标识已变化或无法确认，请重新收取后再操作",
            ));
        }
    }
    if !mailbox.permanent_flags.is_empty() && !mailbox.permanent_flags.contains(&flag) {
        return Err(blocked("该服务器文件夹不允许永久修改此状态"));
    }
    let uid = uid.to_string();
    if let Some(expected_hash) = content_hash {
        // For servers without UIDVALIDITY, content identities are checked in
        // this selected session. Support both archived MIME and online headers.
        let raw = session
            .uid_fetch(&uid, "(UID BODY.PEEK[])")
            .map_err(|e| flag_error("核对完整邮件", e))?;
        let message = raw
            .iter()
            .find(|m| m.uid.map(|u| u.to_string()) == Some(uid.clone()))
            .ok_or_else(|| blocked("原邮件已从服务器移除，本地存档保留"))?;
        let body = message
            .body()
            .ok_or_else(|| blocked("服务器未返回可验证的原邮件"))?;
        let full_matches = archive::header_fields_matches(body, expected_hash);
        drop(raw);
        if !full_matches {
            let headers = session
                .uid_fetch(&uid, "(UID BODY.PEEK[HEADER])")
                .map_err(|e| flag_error("核对邮件头", e))?;
            let message = headers
                .iter()
                .find(|m| m.uid.map(|u| u.to_string()) == Some(uid.clone()))
                .ok_or_else(|| blocked("原邮件已从服务器移除，本地存档保留"))?;
            if message
                .header()
                .is_none_or(|h| archive::digest(h) != expected_hash)
            {
                return Err(blocked(
                    "服务器邮件内容与本地来源不一致，请重新收取后再操作",
                ));
            }
        }
    }
    let before = session
        .uid_fetch(&uid, "(UID FLAGS)")
        .map_err(|e| flag_error("读取邮件状态", e))?;
    let message = before
        .iter()
        .find(|m| m.uid.map(|u| u.to_string()) == Some(uid.clone()))
        .ok_or_else(|| blocked("原邮件已从服务器移除，本地存档保留"))?;
    if message.flags().contains(&flag) == op.value {
        return Ok(());
    }
    drop(before);
    let name = if op.action == "read" {
        "\\Seen"
    } else {
        "\\Flagged"
    };
    let direction = if op.value { "+" } else { "-" };
    session
        .uid_store(&uid, format!("{direction}FLAGS.SILENT ({name})"))
        .map_err(|e| flag_error("提交邮件状态", e))?;
    let after = session
        .uid_fetch(&uid, "(UID FLAGS)")
        .map_err(|e| flag_error("确认邮件状态", e))?;
    let message = after
        .iter()
        .find(|m| m.uid.map(|u| u.to_string()) == Some(uid.clone()))
        .ok_or_else(|| blocked("同步期间原邮件已移除，本地存档保留"))?;
    if message.flags().contains(&flag) != op.value {
        return Err(blocked("服务器未保存状态修改，可能为只读文件夹"));
    }
    Ok(())
}

// imap 2.4 consumes the tagged completion (including COPYUID). Capture only
// this command's bounded response in memory; never record credentials or MIME.
#[derive(Default, Debug)]
struct CopyCapture {
    enabled: bool,
    input: Vec<u8>,
    output: Vec<u8>,
    overflow: bool,
}
#[derive(Debug)]
struct CopyStream<T> {
    inner: T,
    capture: Arc<Mutex<CopyCapture>>,
}
impl<T: std::io::Read> std::io::Read for CopyStream<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buffer)?;
        if let Ok(mut capture) = self.capture.lock() {
            if capture.enabled {
                if capture.input.len() + n <= 65536 {
                    capture.input.extend_from_slice(&buffer[..n]);
                } else {
                    capture.overflow = true;
                }
            }
        }
        Ok(n)
    }
}
impl<T: Write> Write for CopyStream<T> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buffer)?;
        if let Ok(mut capture) = self.capture.lock() {
            if capture.enabled {
                if capture.output.len() + n <= 8192 {
                    capture.output.extend_from_slice(&buffer[..n]);
                } else {
                    capture.overflow = true;
                }
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
fn copy_receipt(
    capture: &CopyCapture,
    uid: u32,
    target_validity: u32,
) -> Result<crate::directory_operations::CopyReceipt> {
    use imap_proto::{Response, Status};
    if capture.overflow {
        return Err("复制确认响应过大，结果未确认；请核对目标目录".into());
    }
    let command = std::str::from_utf8(&capture.output).map_err(err)?;
    let tag = command
        .split_whitespace()
        .next()
        .ok_or("复制命令标识缺失")?;
    let mut remaining = capture.input.as_slice();
    while !remaining.is_empty() {
        let (rest, response) =
            imap_proto::parse_response(remaining).map_err(|_| "复制确认响应无效或未完整传输")?;
        remaining = rest;
        if let Response::Done {
            tag: actual,
            status: Status::Ok,
            information: Some(info),
            ..
        } = response
        {
            if actual.as_bytes() != tag.as_bytes() {
                continue;
            }
            let code = info
                .strip_prefix('[')
                .and_then(|s| s.split_once(']').map(|(v, _)| v))
                .ok_or("服务器已接受复制，但未返回 COPYUID；请核对目标目录，不会自动重复复制")?;
            let fields: Vec<_> = code.split_whitespace().collect();
            let one_uid = |s: &str| -> Option<u32> {
                if let Some((a, b)) = s.split_once(':') {
                    if a != b {
                        return None;
                    }
                    return a.parse().ok().filter(|n| *n > 0);
                }
                s.parse().ok().filter(|n| *n > 0)
            };
            if fields.len() != 4
                || !fields[0].eq_ignore_ascii_case("COPYUID")
                || one_uid(fields[1]) != Some(target_validity)
                || one_uid(fields[2]) != Some(uid)
            {
                return Err("复制确认的来源或目标邮件标识不匹配；请核对目标目录".into());
            }
            return Ok(crate::directory_operations::CopyReceipt {
                validity: target_validity,
                uid: one_uid(fields[3]).ok_or("复制目标邮件编号无效")?,
            });
        }
    }
    Err("复制完成确认缺失；请核对目标目录，不会自动重复复制".into())
}
// RFC 6851 recommends untagged COPYUID before EXPUNGE. Sequence numbers
// cannot prove which UID disappeared; source absence is verified separately.
fn move_receipt(
    capture: &CopyCapture,
    uid: u32,
    target_validity: u32,
) -> Result<crate::directory_operations::CopyReceipt> {
    use imap_proto::{Response, Status};
    if capture.overflow {
        return Err("移动确认响应过大，请核对原目录和目标目录，不会自动重发".into());
    }
    let command = std::str::from_utf8(&capture.output).map_err(err)?;
    let tag = command
        .split_whitespace()
        .next()
        .ok_or("移动命令标识缺失")?;
    let mut remaining = capture.input.as_slice();
    let mut receipt: Option<crate::directory_operations::CopyReceipt> = None;
    let mut completed = false;
    while !remaining.is_empty() {
        let (rest, response) =
            imap_proto::parse_response(remaining).map_err(|_| "移动确认响应无效或未完整传输")?;
        remaining = rest;
        let info = match response {
            Response::Data {
                status: Status::Ok,
                information,
                ..
            } => information,
            Response::Done {
                tag: actual,
                status,
                information,
                ..
            } if actual.as_bytes() == tag.as_bytes() => {
                if !matches!(status, Status::Ok | Status::No | Status::Bad) {
                    return Err("移动响应状态无效".into());
                }
                completed = true;
                information
            }
            _ => None,
        };
        let Some(code) = info
            .and_then(|s| s.strip_prefix('['))
            .and_then(|s| s.split_once(']').map(|(v, _)| v))
        else {
            continue;
        };
        let fields: Vec<_> = code.split_whitespace().collect();
        if fields
            .first()
            .is_none_or(|s| !s.eq_ignore_ascii_case("COPYUID"))
        {
            continue;
        }
        let one = |s: &str| -> Option<u32> {
            let (a, b) = s.split_once(':').unwrap_or((s, s));
            if a != b {
                return None;
            }
            a.parse().ok().filter(|n| *n > 0)
        };
        if fields.len() != 4
            || one(fields[1]) != Some(target_validity)
            || one(fields[2]) != Some(uid)
        {
            return Err(format!("移动回执标识不匹配：预期目录 UIDVALIDITY={target_validity}、来源 UID={uid}；返回目录 UIDVALIDITY={:?}、来源 UID={:?}。请核对两个目录",fields.get(1).and_then(|s|one(s)),fields.get(2).and_then(|s|one(s))));
        }
        let next = crate::directory_operations::CopyReceipt {
            validity: target_validity,
            uid: one(fields[3]).ok_or("移动目标邮件编号无效")?,
        };
        if receipt.as_ref().is_some_and(|r| r.uid != next.uid) {
            return Err("移动返回了相互矛盾的目标编号，请核对两个目录".into());
        }
        receipt = Some(next);
    }
    if !completed {
        return Err("移动完成响应缺失，请核对两个目录，不会自动重发".into());
    }
    receipt.ok_or("移动未返回可靠的 COPYUID，请核对两个目录，不会自动重发".into())
}
pub(crate) struct CopySession {
    session: imap::Session<CopyStream<TlsStream<TcpStream>>>,
    capture: Arc<Mutex<CopyCapture>>,
    identity: String,
    uidplus: Option<bool>,
    native_move: Option<bool>,
    target_validities: std::collections::HashMap<String, u32>,
}

impl CopySession {
    pub(crate) fn connect(account: &Account) -> Result<Self> {
        let secret = auth::credentials(account)?;
        let capture = Arc::new(Mutex::new(CopyCapture::default()));
        let session = imap_session_using(account, &secret, None, |inner| CopyStream {
            inner,
            capture: capture.clone(),
        })?;
        Ok(Self {
            session,
            capture,
            identity: crate::operations::identity(account),
            uidplus: None,
            native_move: None,
            target_validities: std::collections::HashMap::new(),
        })
    }

    pub(crate) fn matches_account(&self, account: &Account) -> bool {
        self.identity == crate::operations::identity(account)
    }

    pub(crate) fn apply(
        &mut self,
        store: &Store,
        op: &crate::directory_operations::DirectoryOperation,
    ) -> Result<()> {
        apply_copy_session_inner(
            store,
            op,
            &mut self.session,
            &self.capture,
            Some(&mut self.uidplus),
            Some(&mut self.native_move),
            Some(&mut self.target_validities),
        )
    }
}


fn verify_directory_target<T: std::io::Read + Write>(
    op: &crate::directory_operations::DirectoryOperation,
    session: &mut imap::Session<T>,
) -> Result<()> {
    let receipt = op.receipt.as_ref().ok_or("文件夹操作确认缺失")?;
    let mailbox = examine_verified(session, &op.target)?;
    if mailbox.uid_validity != Some(receipt.validity) {
        return Err("目标目录的邮件标识已变化，保留确认记录，请重新收取核对".into());
    }
    let messages = session
        .uid_fetch(receipt.uid.to_string(), "(UID BODY.PEEK[])")
        .map_err(err)?;
    let raw = messages
        .iter()
        .find(|m| m.uid == Some(receipt.uid))
        .and_then(|m| m.body())
        .ok_or("已保存回执，但尚未读取到目标邮件；稍后只读核对")?;
    if archive::digest(raw) != op.content_hash {
        return Err("目标内容与原邮件不一致；保留确认记录，请重新核对".into());
    }
    drop(messages);
    Ok(())
}
fn verify_copy_session<T: std::io::Read + Write>(
    store: &Store,
    op: &crate::directory_operations::DirectoryOperation,
    session: &mut imap::Session<T>,
) -> Result<()> {
    verify_directory_target(op, session)?;
    if op.kind == "move" {
        let (validity, uid, _) =
            crate::operations::remote_identity(&op.remote_id).ok_or("移动来源标识缺失")?;
        let source = examine_verified(session, &op.folder)?;
        if validity.is_none() || source.uid_validity != validity {
            return Err("移动后原目录的 UIDVALIDITY 已变化，无法确认原编号已移除；保留回执".into());
        }
        // UID FETCH may legally return no FETCH data when the UID is absent.
        // Verify only this UID; unrelated EXPUNGE sequence numbers are ignored.
        let remaining = session.uid_fetch(uid.to_string(), "(UID)").map_err(err)?;
        if !remaining.is_empty() {
            return Err(
                "目标全文已确认，但原邮件仍存在或原目录响应异常；稍后只读核对，不会重发移动".into(),
            );
        }
    }
    store.complete_copy(op)
}
/// RFC 4315: only the exact UID is marked/expunged after proving a durable target.
/// A crash after submit_move_cleanup switches to read-only recovery; it never
/// silently repeats COPY, STORE or EXPUNGE. Explicit continuation rechecks both copies.
fn cleanup_move_session<T: std::io::Read + Write>(
    store: &Store,
    op: &crate::directory_operations::DirectoryOperation,
    session: &mut imap::Session<T>,
) -> Result<()> {
    if op.kind != "move" || op.strategy.as_deref() != Some("copy-delete") || op.receipt.is_none() {
        return Err("兼容移动缺少已保存的目标确认".into());
    }
    let caps = session.capabilities().map_err(err)?;
    if !caps.has_str("UIDPLUS") && !caps.has_str("IMAP4rev2") {
        return Err("服务器不支持精确 UID EXPUNGE，目标副本保留，原邮件未移除".into());
    }
    drop(caps);
    verify_directory_target(op, session)?;
    let (validity, uid, _) =
        crate::operations::remote_identity(&op.remote_id).ok_or("来源编号无效")?;
    let source = session.select(&op.folder).map_err(err)?;
    if validity.is_none() || source.uid_validity != validity {
        return Err("原目录 UIDVALIDITY 已变化，目标副本保留，未移除原邮件".into());
    }
    let messages = session
        .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
        .map_err(err)?;
    if messages.is_empty() {
        // Another client may already have finished removal. No cleanup write is needed.
        return store.complete_copy(op);
    }
    let raw = messages
        .iter()
        .find(|m| m.uid == Some(uid))
        .and_then(|m| m.body())
        .ok_or("原目录响应异常，未移除原邮件")?;
    if archive::digest(raw) != op.content_hash {
        return Err("原邮件全文已变化，目标副本保留，未移除原邮件".into());
    }
    drop(messages);
    if !source.permanent_flags.is_empty()
        && !source.permanent_flags.contains(&imap::types::Flag::Deleted)
    {
        return Err("原目录不允许删除标记，两个副本保留".into());
    }
    // Last durable boundary before any source mutation; changes to credentials,
    // isolation, trusted sources or pending flag work are checked in the transaction.
    store.submit_move_cleanup(op)?;
    session
        .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
        .map_err(|e| format!("原目录移除已提交：{e}；先只读核对，不会自动再次移除"))?;
    let flags = session
        .uid_fetch(uid.to_string(), "(UID FLAGS)")
        .map_err(err)?;
    if !flags
        .iter()
        .any(|m| m.uid == Some(uid) && m.flags().contains(&imap::types::Flag::Deleted))
    {
        return Err("未确认原邮件的删除标记，未执行 UID EXPUNGE；请只读核对".into());
    }
    drop(flags);
    session
        .run_command_and_read_response(format!("UID EXPUNGE {uid}"))
        .map_err(|e| format!("精确移除已提交：{e}；先只读核对，不会自动重复移除"))?;
    // Re-read the target as well: do not retire the local source solely on an OK.
    verify_copy_session(store, op, session)
}
#[cfg(test)]
fn apply_copy_session<T: std::io::Read + Write>(
    store: &Store,
    op: &crate::directory_operations::DirectoryOperation,
    session: &mut imap::Session<T>,
    capture: &Arc<Mutex<CopyCapture>>,
) -> Result<()> {
    apply_copy_session_inner(store, op, session, capture, None, None, None)
}
fn apply_copy_session_inner<T: std::io::Read + Write>(
    store: &Store,
    op: &crate::directory_operations::DirectoryOperation,
    session: &mut imap::Session<T>,
    capture: &Arc<Mutex<CopyCapture>>,
    cached_uidplus: Option<&mut Option<bool>>,
    cached_native_move: Option<&mut Option<bool>>,
    cached_validities: Option<&mut std::collections::HashMap<String, u32>>,
) -> Result<()> {
    if op.receipt.is_some() {
        if op.status == "cleanup_pending" {
            return cleanup_move_session(store, op, session);
        }
        return verify_copy_session(store, op, session);
    }
    let (has_uidplus, has_move) = match (cached_uidplus, cached_native_move) {
        (Some(u @ Some(_)), Some(m @ Some(_))) => (u.unwrap(), m.unwrap()),
        (u_slot, m_slot) => {
            let caps = session.capabilities().map_err(err)?;
            let uidplus = caps.has_str("UIDPLUS") || caps.has_str("IMAP4rev2");
            let native_move = caps.has_str("MOVE") || caps.has_str("IMAP4rev2");
            drop(caps);
            if let Some(slot) = u_slot {
                *slot = Some(uidplus);
            }
            if let Some(slot) = m_slot {
                *slot = Some(native_move);
            }
            (uidplus, native_move)
        }
    };
    if !has_uidplus {
        return Err("服务器未提供 UIDPLUS，无法可靠确认文件夹操作；尚未提交".into());
    }
    let compatibility = op.kind == "move" && !has_move;
    let batch_mode = cached_validities.is_some();
    let target_validity = if let Some(cached) = cached_validities
        .as_ref()
        .and_then(|map| map.get(&op.target).copied())
    {
        cached
    } else {
        let target = examine_verified(session, &op.target)?;
        let validity = mailbox_uid_validity(session, &op.target, &target)?
            .filter(|n| *n > 0)
            .ok_or("目标目录没有可靠的 UIDVALIDITY；尚未提交")?;
        if let Some(map) = cached_validities {
            map.insert(op.target.clone(), validity);
        }
        validity
    };
    let (validity, uid, hash) =
        crate::operations::remote_identity(&op.remote_id).ok_or("来源邮件编号无效")?;
    // This is the last selection before COPY; no STATUS command intervenes.
    let source = session.select(&op.folder).map_err(err)?;
    if validity.is_some_and(|v| source.uid_validity != Some(v)) {
        return Err("来源目录的邮件标识已变化；尚未提交".into());
    }
    // Fast-path when batching: if the full raw RFC822 message is already archived
    // locally, verify the server UID via HEADER.FIELDS (~400 bytes) instead of
    // downloading the full body + attachments twice.
    let local_hash = if batch_mode {
        store
            .mail(&op.mail_id)
            .ok()
            .filter(|m| m.saved_locally && !m.hash.is_empty())
            .filter(|m| crate::archive::read_raw(&store.root, &m.hash).is_ok())
            .map(|m| m.hash)
    } else {
        None
    };
    let content_hash = if let Some(saved_hash) = local_hash {
        let headers = session
            .uid_fetch(
                uid.to_string(),
                "(UID BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)])",
            )
            .map_err(err)?;
        let hdr_bytes = headers
            .iter()
            .find(|m| m.uid == Some(uid))
            .and_then(|m| m.header().or_else(|| m.body()))
            .ok_or("原服务器邮件已不存在；尚未提交")?;
        if let Some(expected) = hash {
            if !archive::header_fields_matches(hdr_bytes, expected)
                && archive::digest(hdr_bytes) != expected
            {
                // Fallback to full BODY.PEEK[] if header-fields format differs
                drop(headers);
                let messages = session
                    .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
                    .map_err(err)?;
                let raw = messages
                    .iter()
                    .find(|m| m.uid == Some(uid))
                    .and_then(|m| m.body())
                    .ok_or("原服务器邮件已不存在；尚未提交")?;
                archive::digest(raw)
            } else {
                saved_hash
            }
        } else {
            saved_hash
        }
    } else {
        let messages = session
            .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
            .map_err(err)?;
        let raw = messages
            .iter()
            .find(|m| m.uid == Some(uid))
            .and_then(|m| m.body())
            .ok_or("原服务器邮件已不存在；尚未提交")?;
        let content_hash = archive::digest(raw);
        let header_ok = hash.is_none_or(|expected| archive::header_fields_matches(raw, expected));
        drop(messages);
        if let Some(expected) = hash {
            if !header_ok {
                let headers = session
                    .uid_fetch(uid.to_string(), "(UID BODY.PEEK[HEADER])")
                    .map_err(err)?;
                if headers
                    .iter()
                    .find(|m| m.uid == Some(uid))
                    .and_then(|m| m.header())
                    .is_none_or(|h| archive::digest(h) != expected)
                {
                    return Err("来源邮件内容不一致；尚未提交".into());
                }
            }
        }
        content_hash
    };
    store.submit_directory(op, &content_hash, compatibility)?;
    *capture.lock().map_err(err)? = CopyCapture {
        enabled: true,
        ..Default::default()
    };
    let target = op.target.replace('\\', "\\\\").replace('"', "\\\"");
    let verb = if op.kind == "move" && !compatibility {
        "MOVE"
    } else {
        "COPY"
    };
    let result = session.run_command_and_read_response(format!("UID {verb} {uid} \"{target}\""));
    capture.lock().map_err(err)?.enabled = false;
    if op.kind == "move" && !compatibility {
        // MOVE can partially succeed even with NO. A saved mapping permits
        // read-only verification, never automatic replay of the command.
        if result
            .as_ref()
            .is_err_and(|e| !matches!(e, imap::error::Error::No(_) | imap::error::Error::Bad(_)))
        {
            return Err("移动已提交但连接中断，请核对两个目录，不会自动重发".into());
        }
        let receipt = move_receipt(&*capture.lock().map_err(err)?, uid, target_validity)?;
        store.save_copy_receipt(op, &receipt)?;
        let current = store.directory_operation(&op.id)?;
        return verify_copy_session(store, &current, session);
    }
    match result {
        Err(e @ (imap::error::Error::No(_) | imap::error::Error::Bad(_))) => {
            let reason = format!("服务器明确拒绝复制：{e}；原邮件保留");
            store.fail_copy(&op.id, &reason, true)?;
            return Err(reason);
        }
        Err(_) => return Err("复制请求已提交，但连接中断；结果未确认，不会自动重复复制".into()),
        Ok(_) => {}
    }
    let receipt = copy_receipt(&*capture.lock().map_err(err)?, uid, target_validity)?;
    store.save_copy_receipt(op, &receipt)?;
    if compatibility {
        // Persisted cleanup_pending is picked up separately; COPY can never be
        // replayed by this stage, even across process restarts.
        return Ok(());
    }
    let current = store.directory_operation(&op.id)?;
    verify_copy_session(store, &current, session)
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    use std::{
        collections::VecDeque,
        io::{Cursor, Read},
    };
    #[derive(Debug)]
    struct Script {
        replies: VecDeque<Vec<u8>>,
        current: Cursor<Vec<u8>>,
        pending: Vec<u8>,
        written: Arc<Mutex<Vec<u8>>>,
    }
    impl Read for Script {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.current.read(buffer)
        }
    }
    impl Write for Script {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(buffer);
            self.pending.extend_from_slice(buffer);
            if self.pending.ends_with(b"\r\n") {
                self.current = Cursor::new(self.replies.pop_front().unwrap_or_default());
                self.pending.clear();
            }
            Ok(buffer.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn session(
        replies: Vec<Vec<u8>>,
    ) -> (
        imap::Session<CopyStream<Script>>,
        Arc<Mutex<CopyCapture>>,
        Arc<Mutex<Vec<u8>>>,
    ) {
        let capture = Arc::new(Mutex::new(CopyCapture::default()));
        let written = Arc::new(Mutex::new(Vec::new()));
        let script = Script {
            replies: replies.into(),
            current: Cursor::new(Vec::new()),
            pending: Vec::new(),
            written: written.clone(),
        };
        let client = imap::Client::new(CopyStream {
            inner: script,
            capture: capture.clone(),
        });
        (
            client.login("fixture", "not-a-real-password").unwrap(),
            capture,
            written,
        )
    }
    fn fetch(tag: &str, uid: u32, raw: &[u8]) -> Vec<u8> {
        let mut bytes = format!("* 1 FETCH (UID {uid} BODY[] {{{}}}\r\n", raw.len()).into_bytes();
        bytes.extend(raw);
        bytes.extend(format!(")\r\n{tag} OK fetched\r\n").as_bytes());
        bytes
    }
    fn replies(copy: &str, target_raw: &[u8]) -> Vec<Vec<u8>> {
        vec![
            b"a1 OK login\r\n".to_vec(),
            b"* CAPABILITY IMAP4rev1 UIDPLUS MOVE\r\na2 OK caps\r\n".to_vec(),
            b"* 0 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na3 OK examined\r\n".to_vec(),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na4 OK selected\r\n".to_vec(),
            fetch("a5", 12, &crate::tests::raw()),
            copy.as_bytes().to_vec(),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na7 OK examined\r\n".to_vec(),
            fetch("a8", 34, target_raw),
        ]
    }
    #[test]
    fn copyuid_is_bound_to_exact_tag_source_and_target_not_unilateral_messages() {
        for (input, valid) in [
            (
                "* OK [COPYUID 9 12 999] unrelated\r\na6 OK [COPYUID 9 12 34] copied\r\n",
                true,
            ),
            ("a6 OK [copyuid 9 12:12 34:34] copied\r\n", true),
            ("a6 OK [COPYUID 9 13 34] copied\r\n", false),
            ("a6 OK [COPYUID 10 12 34] copied\r\n", false),
            ("a6 OK [COPYUID 9 12 0] copied\r\n", false),
            ("a6 OK [COPYUID 9 12 34:35] copied\r\n", false),
            ("a6 OK copied without receipt\r\n", false),
            ("a6 OK [COPYUID 9 12 34] trunc", false),
        ] {
            let capture = CopyCapture {
                input: input.as_bytes().to_vec(),
                output: b"a6 UID COPY 12 \"Archive\"\r\n".to_vec(),
                ..Default::default()
            };
            assert_eq!(copy_receipt(&capture, 12, 9).is_ok(), valid, "{input}");
        }
    }
    #[test]
    fn copy_preserves_source_and_requires_receipt_and_matching_target_bytes() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let job = store.queue_copy(&id, "INBOX", "Archive").unwrap();
        let op = store.directory_operation(&job).unwrap();
        store.claim_copy(&op).unwrap();
        let (mut session, capture, written) = session(replies(
            "a6 OK [COPYUID 9 12 34] copied\r\n",
            &crate::tests::raw(),
        ));
        apply_copy_session(&store, &op, &mut session, &capture).unwrap();
        assert_eq!(store.directory_operation(&job).unwrap().status, "completed");
        assert!(store.has_source(&a.id, "INBOX", "7:12").unwrap());
        assert!(store.has_source(&a.id, "Archive", "9:34").unwrap());
        let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert_eq!(commands.matches("UID COPY").count(), 1);
        assert!(commands.contains("UID COPY 12 \"Archive\""));
        assert!(
            !commands.contains("STORE")
                && !commands.contains("EXPUNGE")
                && !commands.contains("CLOSE")
                && !commands.contains("UID MOVE")
        );
        let capture = capture.lock().unwrap();
        assert!(!String::from_utf8_lossy(&capture.input).contains("Content-Type"));
    }
    #[test]
    fn submitted_disconnect_missing_or_wrong_receipt_never_requeues_copy() {
        for reply in [
            "",
            "a6 OK copied\r\n",
            "a6 OK [COPYUID 99 12 34] wrong\r\n",
            "a6 NO permission denied\r\n",
        ] {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let job = store.queue_copy(&id, "INBOX", "Archive").unwrap();
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut session, capture, written) = session(replies(reply, &crate::tests::raw()));
            let error = apply_copy_session(&store, &op, &mut session, &capture).unwrap_err();
            store.fail_copy(&job, &error, false).unwrap();
            let status = store.directory_operation(&job).unwrap().status;
            assert_eq!(
                status,
                if reply.contains(" NO ") {
                    "blocked"
                } else {
                    "uncertain"
                }
            );
            assert!(store.due_copies(&a.id).unwrap().is_empty());
            let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
            assert_eq!(commands.matches("UID COPY").count(), 1);
        }
    }
    #[test]
    fn saved_receipt_recovers_by_readonly_verification_without_a_second_copy() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let job = store.queue_copy(&id, "INBOX", "Archive").unwrap();
        let op = store.directory_operation(&job).unwrap();
        store.claim_copy(&op).unwrap();
        let (mut first, capture, _) = session(replies(
            "a6 OK [COPYUID 9 12 34] copied\r\n",
            b"wrong content",
        ));
        let error = apply_copy_session(&store, &op, &mut first, &capture).unwrap_err();
        store.fail_copy(&job, &error, false).unwrap();
        let confirmed = store.directory_operation(&job).unwrap();
        assert_eq!(confirmed.status, "confirmed");
        assert!(!store.has_source(&a.id, "Archive", "9:34").unwrap());
        store.claim_copy(&confirmed).unwrap();
        let (mut second, capture, written) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na2 OK examined\r\n".to_vec(),
            fetch("a3", 34, &crate::tests::raw()),
        ]);
        apply_copy_session(&store, &confirmed, &mut second, &capture).unwrap();
        assert_eq!(store.directory_operation(&job).unwrap().status, "completed");
        let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(
            !commands.contains("COPY")
                && !commands.contains("SELECT ")
                && !commands.contains("STORE")
        );
    }
    #[test]
    fn missing_uidplus_and_changed_source_validity_are_rejected_before_submission() {
        for no_capability in [true, false] {
            let (_temp, store, _a, id) = crate::directory_operations::tests::fixture();
            let job = store.queue_copy(&id, "INBOX", "Archive").unwrap();
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let mut script = replies("a6 OK [COPYUID 9 12 34] copied\r\n", &crate::tests::raw());
            if no_capability {
                script[1] = b"* CAPABILITY IMAP4rev1\r\na2 OK caps\r\n".to_vec();
            } else {
                script[3] =
                    b"* 1 EXISTS\r\n* OK [UIDVALIDITY 8] changed\r\na4 OK selected\r\n".to_vec();
            }
            let (mut session, capture, written) = session(script);
            assert!(apply_copy_session(&store, &op, &mut session, &capture).is_err());
            assert_eq!(store.directory_operation(&job).unwrap().status, "preparing");
            assert!(!String::from_utf8_lossy(&written.lock().unwrap()).contains("UID COPY"));
        }
    }
    fn move_replies(reply: &str, source_remaining: bool) -> Vec<Vec<u8>> {
        let mut script = replies(reply, &crate::tests::raw());
        script.push(b"* 0 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na9 OK examined\r\n".to_vec());
        script.push(if source_remaining {
            b"* 1 FETCH (UID 12)\r\na10 OK fetched\r\n".to_vec()
        } else {
            b"a10 OK fetched\r\n".to_vec()
        });
        script
    }
    #[test]
    fn move_untagged_receipt_and_expunge_require_exact_mapping_and_completion() {
        for (input, valid) in [
            (
                "* OK [COPYUID 9 12 34]\r\n* 77 EXPUNGE\r\na6 OK moved\r\n",
                true,
            ),
            ("a6 OK [COPYUID 9 12 34] moved\r\n", true),
            ("* OK [COPYUID 9 12 34]\r\na6 NO partially moved\r\n", true),
            ("* OK [COPYUID 9 12 34]\r\na7 OK unrelated\r\n", false),
            (
                "* OK [COPYUID 9 12 34]\r\na6 OK [COPYUID 9 12 35]\r\n",
                false,
            ),
            ("* OK [COPYUID 9 13 34]\r\na6 OK moved\r\n", false),
            ("* OK [COPYUID 10 12 34]\r\na6 OK moved\r\n", false),
            ("* OK [COPYUID 9 12 34:35]\r\na6 OK moved\r\n", false),
            ("* 1 EXPUNGE\r\na6 OK moved\r\n", false),
            ("* OK [COPYUID 9 12 34]\r\na6 OK trunc", false),
        ] {
            let capture = CopyCapture {
                input: input.as_bytes().to_vec(),
                output: b"a6 UID MOVE 12 \"Archive\"\r\n".to_vec(),
                ..Default::default()
            };
            assert_eq!(move_receipt(&capture, 12, 9).is_ok(), valid, "{input}");
        }
    }
    #[test]
    fn move_requires_full_target_and_source_absence_without_delete_fallback() {
        for remaining in [false, true] {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let job = store.queue_move(&id, "INBOX", "Archive").unwrap();
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut session, capture, written) = session(move_replies(
                "* OK [COPYUID 9 12 34]\r\n* 99 EXPUNGE\r\na6 OK moved\r\n",
                remaining,
            ));
            let result = apply_copy_session(&store, &op, &mut session, &capture);
            assert_eq!(result.is_ok(), !remaining);
            if let Err(error) = result {
                store.fail_copy(&job, &error, false).unwrap();
            }
            assert_eq!(
                store.directory_operation(&job).unwrap().status,
                if remaining { "confirmed" } else { "completed" }
            );
            let active:bool=store.db().unwrap().query_row("SELECT active FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id='7:12'",[&a.id],|r|r.get(0)).unwrap();
            assert_eq!(active, remaining);
            let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
            assert_eq!(commands.matches("UID MOVE").count(), 1);
            assert!(
                !commands.contains("UID COPY")
                    && !commands.contains("STORE")
                    && !commands.contains("EXPUNGE")
                    && !commands.contains("CLOSE")
            );
        }
    }
    #[test]
    fn move_no_or_disconnect_without_mapping_never_retries() {
        for response in ["a6 NO rejected\r\n", "", "a6 OK moved without mapping\r\n"] {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let job = store.queue_move(&id, "INBOX", "Archive").unwrap();
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut session, capture, _) = session(move_replies(response, false));
            let e = apply_copy_session(&store, &op, &mut session, &capture).unwrap_err();
            store.fail_copy(&job, &e, false).unwrap();
            assert_eq!(store.directory_operation(&job).unwrap().status, "uncertain");
            assert!(store.due_copies(&a.id).unwrap().is_empty());
        }
    }
    #[test]
    fn move_receipt_with_no_recovers_readonly_and_changed_source_namespace_stays_unconfirmed() {
        let (_temp, store, _a, id) = crate::directory_operations::tests::fixture();
        let job = store.queue_move(&id, "INBOX", "Archive").unwrap();
        let op = store.directory_operation(&job).unwrap();
        store.claim_copy(&op).unwrap();
        let (mut first, capture, _) = session(move_replies(
            "* OK [COPYUID 9 12 34]\r\na6 NO partial\r\n",
            true,
        ));
        let error = apply_copy_session(&store, &op, &mut first, &capture).unwrap_err();
        store.fail_copy(&job, &error, false).unwrap();
        for validity in [8, 7] {
            let op = store.directory_operation(&job).unwrap();
            assert_eq!(op.status, "confirmed");
            store.claim_copy(&op).unwrap();
            let (mut second, capture, written) = session(vec![
                b"a1 OK login\r\n".to_vec(),
                b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na2 OK examined\r\n".to_vec(),
                fetch("a3", 34, &crate::tests::raw()),
                format!("* 0 EXISTS\r\n* OK [UIDVALIDITY {validity}] valid\r\na4 OK examined\r\n")
                    .into_bytes(),
                b"a5 OK fetched\r\n".to_vec(),
            ]);
            let result = apply_copy_session(&store, &op, &mut second, &capture);
            assert_eq!(result.is_ok(), validity == 7);
            if let Err(error) = result {
                store.fail_copy(&job, &error, false).unwrap();
            }
            let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
            assert!(
                !commands.contains("MOVE")
                    && !commands.contains("COPY")
                    && !commands.contains("STORE")
                    && !commands.contains("SELECT ")
            );
        }
        assert_eq!(store.directory_operation(&job).unwrap().status, "completed");
    }
    #[test]
    fn lost_move_mapping_observation_verifies_content_and_absence_with_no_mutation() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        let job = store.queue_move(&id, "INBOX", "Archive").unwrap();
        let op = store.directory_operation(&job).unwrap();
        store.claim_copy(&op).unwrap();
        store
            .submit_copy(&op, &archive::digest(&crate::tests::raw()))
            .unwrap();
        store.fail_copy(&job, "bad receipt", false).unwrap();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources VALUES(?1,'Archive','9:34',?2,1)",
                rusqlite::params![a.id, id],
            )
            .unwrap();
        store.directory_action(&job, "verify").unwrap();
        for raw in [b"wrong target".as_slice(), crate::tests::raw().as_slice()] {
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut session, capture, written) = session(vec![
                b"a1 OK login\r\n".to_vec(),
                b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na2 OK examined\r\n".to_vec(),
                fetch("a3", 34, raw),
                b"* 0 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na4 OK examined\r\n".to_vec(),
                b"a5 OK fetched\r\n".to_vec(),
            ]);
            let result = apply_copy_session(&store, &op, &mut session, &capture);
            assert_eq!(result.is_ok(), raw == crate::tests::raw().as_slice());
            if let Err(error) = result {
                store.fail_copy(&job, &error, false).unwrap();
            }
            let commands = String::from_utf8(written.lock().unwrap().clone()).unwrap();
            assert!(
                !commands.contains("MOVE")
                    && !commands.contains("COPY")
                    && !commands.contains("STORE")
                    && !commands.contains("EXPUNGE")
                    && !commands.contains("CLOSE")
            );
        }
        assert_eq!(store.directory_operation(&job).unwrap().status, "completed");
    }

    fn compatibility_job(
        store: &Store,
        id: &str,
    ) -> crate::directory_operations::DirectoryOperation {
        let job = store.queue_move(id, "INBOX", "Archive").unwrap();
        let op = store.directory_operation(&job).unwrap();
        store.claim_copy(&op).unwrap();
        let mut script = replies("a6 OK [COPYUID 9 12 34] copied\r\n", &crate::tests::raw());
        script[1] = b"* CAPABILITY IMAP4rev1 UIDPLUS\r\na2 OK caps\r\n".to_vec();
        let (mut session, capture, written) = session(script);
        apply_copy_session(store, &op, &mut session, &capture).unwrap();
        let op = store.directory_operation(&job).unwrap();
        assert_eq!(op.status, "cleanup_pending");
        assert_eq!(op.strategy.as_deref(), Some("copy-delete"));
        let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
        assert_eq!(commands.matches("UID COPY").count(), 1);
        assert!(
            !commands.contains("STORE")
                && !commands.contains("EXPUNGE")
                && !commands.contains("MOVE")
        );
        op
    }
    fn cleanup_replies() -> Vec<Vec<u8>> {
        vec![
            b"a1 OK login\r\n".to_vec(),
            b"* CAPABILITY IMAP4rev1 UIDPLUS\r\na2 OK caps\r\n".to_vec(),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na3 OK examined\r\n".to_vec(),
            fetch("a4", 34, &crate::tests::raw()),
            b"* 2 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na5 OK selected\r\n".to_vec(),
            fetch("a6", 12, &crate::tests::raw()),
            b"a7 OK marked\r\n".to_vec(),
            b"* 1 FETCH (UID 12 FLAGS (\\Deleted \\Seen custom))\r\na8 OK flags\r\n".to_vec(),
            b"* 1 EXPUNGE\r\na9 OK expunged\r\n".to_vec(),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na10 OK examined\r\n".to_vec(),
            fetch("a11", 34, &crate::tests::raw()),
            b"* 1 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na12 OK examined\r\n".to_vec(),
            b"a13 OK fetched\r\n".to_vec(),
        ]
    }
    #[test]
    fn no_move_compatibility_persists_copy_then_only_expunges_exact_uid_after_full_verification() {
        let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
        store
            .db()
            .unwrap()
            .execute(
                "INSERT INTO sources VALUES(?1,'INBOX','7:99',?2,1)",
                rusqlite::params![a.id, id],
            )
            .unwrap();
        let op = compatibility_job(&store, &id);
        store.claim_copy(&op).unwrap();
        let (mut session, capture, written) = session(cleanup_replies());
        apply_copy_session(&store, &op, &mut session, &capture).unwrap();
        assert_eq!(
            store.directory_operation(&op.id).unwrap().status,
            "completed"
        );
        assert!(store.has_source(&a.id, "Archive", "9:34").unwrap());
        let active: bool = store
            .db()
            .unwrap()
            .query_row(
                "SELECT active FROM sources WHERE folder='INBOX' AND remote_id='7:12'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!active);
        assert!(store.has_source(&a.id, "INBOX", "7:99").unwrap());
        assert_eq!(
            store.message_raw(&store.mail(&id).unwrap()).unwrap(),
            crate::tests::raw()
        );
        let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
        assert!(commands.contains("UID STORE 12 +FLAGS.SILENT (\\Deleted)"));
        assert_eq!(commands.matches("UID EXPUNGE 12").count(), 1);
        assert!(
            !commands.contains("COPY")
                && !commands.contains("MOVE")
                && !commands.contains("CLOSE")
                && !commands.contains(" EXPUNGE\r\n")
        );
        assert!(
            commands.find("UID FETCH 34 (UID BODY.PEEK[])").unwrap()
                < commands.find("UID STORE").unwrap()
        );
    }
    #[test]
    fn compatibility_wrong_target_source_namespace_content_or_capability_never_mutates_source() {
        for variant in 0..5 {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let op = compatibility_job(&store, &id);
            store.claim_copy(&op).unwrap();
            let mut script = cleanup_replies();
            match variant {
                0 => script[1] = b"* CAPABILITY IMAP4rev1\r\na2 OK caps\r\n".to_vec(),
                1 => {
                    script[2] = b"* 1 EXISTS\r\n* OK [UIDVALIDITY 10] changed\r\na3 OK examined\r\n"
                        .to_vec()
                }
                2 => script[3] = fetch("a4", 34, b"wrong target"),
                3 => {
                    script[4] =
                        b"* 1 EXISTS\r\n* OK [UIDVALIDITY 8] changed\r\na5 OK selected\r\n".to_vec()
                }
                _ => script[5] = fetch("a6", 12, b"wrong source"),
            }
            let (mut session, capture, written) = session(script);
            let e = apply_copy_session(&store, &op, &mut session, &capture).unwrap_err();
            store.fail_copy(&op.id, &e, false).unwrap();
            assert_eq!(
                store.directory_operation(&op.id).unwrap().status,
                "cleanup_blocked"
            );
            assert!(store.due_copies(&a.id).unwrap().is_empty());
            let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
            assert!(
                !commands.contains("STORE")
                    && !commands.contains("EXPUNGE")
                    && !commands.contains("COPY")
            );
        }
    }
    #[test]
    fn interrupted_cleanup_is_readonly_until_explicit_continuation_and_never_recopies() {
        for boundary in [6, 7, 8] {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let op = compatibility_job(&store, &id);
            store.claim_copy(&op).unwrap();
            let mut script = cleanup_replies();
            script[boundary] = vec![];
            let (mut first, capture, _) = session(script);
            let e = apply_copy_session(&store, &op, &mut first, &capture).unwrap_err();
            store.fail_copy(&op.id, &e, false).unwrap();
            assert_eq!(
                store.directory_operation(&op.id).unwrap().status,
                "cleanup_uncertain"
            );
            assert!(store.due_copies(&a.id).unwrap().is_empty());
            store.directory_action(&op.id, "verify").unwrap();
            let op = store.directory_operation(&op.id).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut second, capture, written) = session(vec![
                b"a1 OK login\r\n".to_vec(),
                b"* 1 EXISTS\r\n* OK [UIDVALIDITY 9] valid\r\na2 OK examined\r\n".to_vec(),
                fetch("a3", 34, &crate::tests::raw()),
                b"* 1 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\na4 OK examined\r\n".to_vec(),
                b"* 1 FETCH (UID 12)\r\na5 OK fetched\r\n".to_vec(),
            ]);
            let e = apply_copy_session(&store, &op, &mut second, &capture).unwrap_err();
            store.fail_copy(&op.id, &e, false).unwrap();
            let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
            for forbidden in ["COPY", "MOVE", "STORE", "EXPUNGE", "SELECT "] {
                assert!(!commands.contains(forbidden));
            }
            store.directory_action(&op.id, "continue_move").unwrap();
            let op = store.directory_operation(&op.id).unwrap();
            store.claim_copy(&op).unwrap();
            let (mut third, capture, written) = session(cleanup_replies());
            apply_copy_session(&store, &op, &mut third, &capture).unwrap();
            assert_eq!(
                store.directory_operation(&op.id).unwrap().status,
                "completed"
            );
            assert!(!String::from_utf8_lossy(&written.lock().unwrap()).contains("COPY"));
        }
    }
    #[test]
    fn cleanup_checks_deleted_flag_and_rechecks_target_and_absence_after_expunge() {
        for variant in 0..3 {
            let (_temp, store, _a, id) = crate::directory_operations::tests::fixture();
            let op = compatibility_job(&store, &id);
            store.claim_copy(&op).unwrap();
            let mut script = cleanup_replies();
            match variant {
                0 => script[7] = b"* 1 FETCH (UID 12 FLAGS (\\Seen))\r\na8 OK flags\r\n".to_vec(),
                1 => script[10] = fetch("a11", 34, b"changed target"),
                _ => script[12] = b"* 1 FETCH (UID 12)\r\na13 OK still there\r\n".to_vec(),
            }
            let (mut session, capture, written) = session(script);
            let e = apply_copy_session(&store, &op, &mut session, &capture).unwrap_err();
            store.fail_copy(&op.id, &e, false).unwrap();
            assert_eq!(
                store.directory_operation(&op.id).unwrap().status,
                "cleanup_uncertain"
            );
            if variant == 0 {
                assert!(!String::from_utf8_lossy(&written.lock().unwrap()).contains("EXPUNGE"));
            }
        }
    }
    #[test]
    fn compatibility_copy_without_reliable_receipt_never_schedules_source_removal() {
        for response in ["", "a6 OK copied\r\n", "a6 OK [COPYUID 10 12 34] wrong\r\n"] {
            let (_temp, store, a, id) = crate::directory_operations::tests::fixture();
            let job = store.queue_move(&id, "INBOX", "Archive").unwrap();
            let op = store.directory_operation(&job).unwrap();
            store.claim_copy(&op).unwrap();
            let mut script = replies(response, &crate::tests::raw());
            script[1] = b"* CAPABILITY IMAP4rev1 UIDPLUS\r\na2 OK caps\r\n".to_vec();
            let (mut session, capture, written) = session(script);
            let e = apply_copy_session(&store, &op, &mut session, &capture).unwrap_err();
            store.fail_copy(&job, &e, false).unwrap();
            let current = store.directory_operation(&job).unwrap();
            assert_eq!(current.status, "uncertain");
            assert_eq!(current.strategy.as_deref(), Some("copy-delete"));
            assert!(current.receipt.is_none());
            assert!(store.due_copies(&a.id).unwrap().is_empty());
            assert!(store.directory_action(&job, "continue_move").is_err());
            let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
            assert!(!commands.contains("STORE") && !commands.contains("EXPUNGE"));
        }
    }
    #[test]
    fn compatibility_source_already_absent_completes_without_any_cleanup_write() {
        let (_temp, store, _a, id) = crate::directory_operations::tests::fixture();
        let op = compatibility_job(&store, &id);
        store.claim_copy(&op).unwrap();
        let mut script = cleanup_replies();
        script[5] = b"a6 OK absent\r\n".to_vec();
        let (mut session, capture, written) = session(script);
        apply_copy_session(&store, &op, &mut session, &capture).unwrap();
        assert_eq!(
            store.directory_operation(&op.id).unwrap().status,
            "completed"
        );
        let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
        assert!(
            !commands.contains("COPY")
                && !commands.contains("STORE")
                && !commands.contains("EXPUNGE")
        );
    }
    #[test]
    fn compatibility_cleanup_journal_failure_prevents_network_delete() {
        let (_temp, store, _a, id) = crate::directory_operations::tests::fixture();
        let op = compatibility_job(&store, &id);
        store.claim_copy(&op).unwrap();
        store.db().unwrap().execute_batch("CREATE TRIGGER fail_cleanup BEFORE UPDATE ON directory_operations WHEN NEW.status='cleanup_submitted' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        let (mut session, capture, written) = session(cleanup_replies());
        assert!(apply_copy_session(&store, &op, &mut session, &capture).is_err());
        let commands = String::from_utf8_lossy(&written.lock().unwrap()).into_owned();
        assert!(!commands.contains("STORE") && !commands.contains("EXPUNGE"));
        assert_eq!(
            store.directory_operation(&op.id).unwrap().status,
            "cleanup_running"
        );
    }
}

// APPEND receipts must not capture outgoing credentials or MIME literals.
#[derive(Default, Debug)]
struct AppendCapture {
    enabled: bool,
    input: Vec<u8>,
    tag: Option<String>,
    overflow: bool,
}
#[derive(Debug)]
struct AppendStream<T> {
    inner: T,
    capture: Arc<Mutex<AppendCapture>>,
}
impl<T: std::io::Read> std::io::Read for AppendStream<T> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(b)?;
        if let Ok(mut c) = self.capture.lock() {
            if c.enabled {
                if c.input.len() + n <= 65536 {
                    c.input.extend_from_slice(&b[..n]);
                } else {
                    c.overflow = true;
                }
            }
        }
        Ok(n)
    }
}
impl<T: Write> Write for AppendStream<T> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(b)?;
        if let Ok(mut c) = self.capture.lock() {
            if c.enabled && c.tag.is_none() {
                c.tag = std::str::from_utf8(&b[..n.min(128)])
                    .ok()
                    .and_then(|s| s.split_whitespace().next())
                    .map(str::to_string);
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
fn append_uid(c: &AppendCapture, validity: u32) -> Result<Option<u32>> {
    use imap_proto::{Response, Status};
    if c.overflow {
        return Err("上传响应超出大小限制，只能核对结果".into());
    }
    let tag = c.tag.as_deref().ok_or("上传命令标识缺失")?;
    let mut bytes = c.input.as_slice();
    while !bytes.is_empty() {
        let (rest, response) = imap_proto::parse_response(bytes)
            .map_err(|_| "上传响应无效或未完整传输，只能核对结果")?;
        bytes = rest;
        if let Response::Done {
            tag: actual,
            status: Status::Ok,
            information,
            ..
        } = response
        {
            if actual.as_bytes() != tag.as_bytes() {
                continue;
            }
            let Some(info) = information else {
                return Ok(None);
            };
            let Some(code) = info
                .strip_prefix('[')
                .and_then(|s| s.split_once(']').map(|(code, _)| code))
            else {
                return Ok(None);
            };
            let fields: Vec<_> = code.split_whitespace().collect();
            if fields
                .first()
                .is_none_or(|v| !v.eq_ignore_ascii_case("APPENDUID"))
            {
                return Ok(None);
            }
            let one = |s: &str| s.parse::<u32>().ok().filter(|v| *v > 0);
            if fields.len() != 3 || one(fields[1]) != Some(validity) {
                return Err("上传回执的目录标识不匹配，只能核对结果".into());
            }
            return one(fields[2])
                .map(Some)
                .ok_or("上传回执 UID 无效，只能核对结果".into());
        }
    }
    Err("上传完成确认缺失，只能核对结果".into())
}
fn append_rejection(c: &AppendCapture) -> Option<String> {
    use imap_proto::{Response, Status};
    if c.overflow {
        return None;
    }
    let tag = c.tag.as_deref()?;
    let mut bytes = c.input.as_slice();
    while !bytes.is_empty() {
        let (rest, response) = imap_proto::parse_response(bytes).ok()?;
        bytes = rest;
        if let Response::Done {
            tag: actual,
            status: Status::No | Status::Bad,
            information,
            ..
        } = response
        {
            if actual.as_bytes() == tag.as_bytes() {
                return Some(
                    information
                        .unwrap_or("服务器拒绝 APPEND")
                        .chars()
                        .take(256)
                        .collect(),
                );
            }
        }
    }
    None
}
// Preserve all original headers and the complete MIME body/attachments.
// Relays may add trace/signature headers; those additions do not duplicate a send.
fn sent_header_mismatches(
    original: &[mailparse::MailHeader<'_>],
    server: &[mailparse::MailHeader<'_>],
    renamed: bool,
) -> Vec<&'static str> {
    use mailparse::MailHeaderMap;
    let names = [
        "From",
        "Sender",
        "Reply-To",
        "To",
        "Cc",
        "Bcc",
        "Date",
        "Subject",
        "Message-ID",
        "In-Reply-To",
        "References",
        "MIME-Version",
        "Content-Type",
        "Content-Transfer-Encoding",
        "Content-Disposition",
        "Content-ID",
    ];
    let mut differences = names
        .into_iter()
        .filter(|name| {
            !(renamed && *name == "Message-ID")
                && original.get_all_values(name) != server.get_all_values(name)
        })
        .collect::<Vec<_>>();
    if original.iter().any(|header| {
        let name = header.get_key();
        !names.iter().any(|known| known.eq_ignore_ascii_case(&name))
            && original.get_all_values(&name) != server.get_all_values(&name)
    }) {
        differences.push("Other headers");
    }
    differences
}
fn sent_headers_match(
    original: &[mailparse::MailHeader<'_>],
    server: &[mailparse::MailHeader<'_>],
    renamed: bool,
) -> bool {
    sent_header_mismatches(original, server, renamed).is_empty()
}
#[cfg(test)]
fn sent_content_matches(local: &[u8], remote: &[u8]) -> Result<bool> {
    sent_content_matches_id(local, remote, false)
}
fn sent_content_matches_id(local: &[u8], remote: &[u8], renamed: bool) -> Result<bool> {
    use mailparse::MailHeaderMap;
    let (original, start) = mailparse::parse_headers(local).map_err(err)?;
    let (server, server_start) = mailparse::parse_headers(remote).map_err(err)?;
    if !sent_headers_match(&original, &server, renamed) {
        return Ok(false);
    }
    let body = &local[start..];
    let server_body = &remote[server_start..];
    if body != server_body {
        // Compare a narrowly observed empty multipart epilogue; preserve raw MIME.
        let kind = mailparse::parse_content_type(
            &original.get_first_value("Content-Type").unwrap_or_default(),
        );
        let closing = kind.params.get("boundary").map(|v| format!("--{v}--\r\n"));
        if !kind.mimetype.starts_with("multipart/")
            || closing.is_none_or(|v| !body.ends_with(v.as_bytes()))
            || !matches!(
                server_body.strip_prefix(body),
                Some(b"\r\n") | Some(b"\r\n\r\n")
            )
        {
            return Ok(false);
        }
    }
    Ok(true)
}
fn sent_fetch_match<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    uid: u32,
    raw: &[u8],
    renamed: bool,
) -> Result<String> {
    let result = session
        .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
        .map_err(err)?;
    if result.len() != 1 || result[0].uid != Some(uid) {
        return Err("已发送副本不存在或返回编号不匹配，只能核对结果".into());
    }
    let body = result[0].body().ok_or("已发送副本未返回完整原件")?;
    if !sent_content_matches_id(raw, body, renamed)? {
        let (local, _) = mailparse::parse_headers(raw).map_err(err)?;
        let (remote, _) = mailparse::parse_headers(body).map_err(err)?;
        let names = sent_header_mismatches(&local, &remote, renamed);
        return Err(if names.is_empty() {
            "服务器副本的完整 MIME 内容不同，请人工核对；不会再次上传".into()
        } else {
            format!(
                "服务器副本的邮件头字段不一致（仅字段名称）：{}；不会再次上传",
                names.join("、")
            )
        });
    }
    let (headers, _) = mailparse::parse_headers(body).map_err(err)?;
    use mailparse::MailHeaderMap;
    let values = headers.get_all_values("Message-ID");
    if values.len() != 1
        || archive::message_ids(&values[0]) != values
        || values[0].len() > 998
        || !values[0].is_ascii()
    {
        return Err("服务器副本 Message-ID 无效".into());
    }
    Ok(values[0].clone())
}
fn sent_find<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    u: &crate::sent_uploads::SentUpload,
    raw: &[u8],
    allow_renamed: bool,
) -> Result<Option<(u32, String)>> {
    use mailparse::MailHeaderMap;
    let mid = u.message_id.replace('\\', "\\\\").replace('"', "\\\"");
    let ids = session
        .uid_search(format!("HEADER Message-ID \"{mid}\""))
        .map_err(err)?;
    if ids.len() > 1 {
        return Err("已发送目录有多个匹配副本，请人工核对；不会再次上传".into());
    }
    if let Some(uid) = ids.into_iter().next() {
        return Ok(Some((uid, sent_fetch_match(session, uid, raw, false)?)));
    }
    if !allow_renamed {
        return Ok(None);
    }
    // QQ rewrites Message-ID in its automatic SMTP archive. A generated random
    // multipart boundary plus all immutable headers and the entire MIME payload
    // identify the outgoing instance. Equal subject/date alone is never enough.
    let (headers, _) = mailparse::parse_headers(raw).map_err(err)?;
    let kind =
        mailparse::parse_content_type(&headers.get_first_value("Content-Type").unwrap_or_default());
    if !kind.mimetype.starts_with("multipart/")
        || kind.params.get("boundary").is_none_or(|v| v.len() < 16)
    {
        return Ok(None);
    }
    let Some(date) = headers
        .get_first_value("Date")
        .and_then(|v| chrono::DateTime::parse_from_rfc2822(&v).ok())
    else {
        return Ok(None);
    };
    let from = archive::addresses(&headers.get_first_value("From").unwrap_or_default())?;
    if from.len() != 1 {
        return Ok(None);
    }
    let query = format!(
        "SENTSINCE {} SENTBEFORE {}",
        (date - chrono::Duration::days(1)).format("%d-%b-%Y"),
        (date + chrono::Duration::days(2)).format("%d-%b-%Y")
    );
    let ids = session.uid_search(query).map_err(err)?;
    // QQ can return a broad result despite date keys. Header batches remain
    // bounded; download full MIME only after every original header matches.
    if ids.len() > 1000 || ids.contains(&0) {
        return Err("已发送邮件头候选过多或编号无效，无法完整核对；不会上传".into());
    }
    let mut ids: Vec<u32> = ids.into_iter().collect();
    ids.sort_unstable();
    let mut candidates = Vec::new();
    let mut same_boundary_differences = std::collections::BTreeSet::new();
    for batch in ids.chunks(50) {
        let set = batch
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fetched = session
            .uid_fetch(set, "(UID BODY.PEEK[HEADER])")
            .map_err(err)?;
        let returned: std::collections::HashSet<u32> =
            fetched.iter().filter_map(|v| v.uid).collect();
        if fetched.len() != batch.len()
            || returned.len() != batch.len()
            || batch.iter().any(|uid| !returned.contains(uid))
        {
            return Err("候选目录在核对中变化或返回编号无效，请刷新后只读核对".into());
        }
        for message in fetched.iter() {
            let header = message.header().ok_or("候选副本缺少邮件头")?;
            let (remote, _) = mailparse::parse_headers(header).map_err(err)?;
            if sent_headers_match(&headers, &remote, true) {
                candidates.push(message.uid.unwrap());
            } else {
                let remote_kind = mailparse::parse_content_type(
                    &remote.get_first_value("Content-Type").unwrap_or_default(),
                );
                if remote_kind.params.get("boundary") == kind.params.get("boundary") {
                    same_boundary_differences
                        .extend(sent_header_mismatches(&headers, &remote, true));
                }
            }
        }
    }
    if candidates.is_empty() && !same_boundary_differences.is_empty() {
        return Err(format!(
            "发现保留原 MIME 边界的副本，但头字段不一致（仅字段名称）：{}；只能核对，不会再次上传",
            same_boundary_differences
                .into_iter()
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if candidates.len() > 20 {
        return Err("全文候选副本过多，无法唯一核对；不会上传".into());
    }
    let mut found = None;
    for uid in candidates {
        let server_id = sent_fetch_match(session, uid, raw, true)?;
        if found.is_some() {
            return Err("有多个全文一致的改写标识副本，不能猜测目录来源".into());
        }
        found = Some((uid, server_id));
    }
    Ok(found)
}
fn upload_sent_session<T: std::io::Read + Write>(
    store: &Store,
    job: &crate::sent_uploads::SentUpload,
    session: &mut imap::Session<T>,
    capture: &Arc<Mutex<AppendCapture>>,
) -> Result<()> {
    let mut u = store.sent_upload(&job.id)?.ok_or("上传任务不存在")?;
    let (account, raw) = store.upload_content(&u)?;
    let allow_renamed = account.provider == "qq";
    let target = store.upload_target(&u)?;
    let mailbox = examine_verified(session, &target)?;
    let validity = mailbox_uid_validity(session, &target, &mailbox)?
        .ok_or("已发送目录缺少可靠 UIDVALIDITY，未执行上传")?;
    let read_only = job.status != "queued";
    if read_only {
        if u.validity != validity || u.target != target {
            return Err("原上传目录的 UIDVALIDITY 已变化，不能确认旧上传结果".into());
        }
    } else {
        store.bind_upload(&u, &target, validity)?;
        u = store.sent_upload(&u.id)?.unwrap();
    }
    // Tencent may reject writes after EXAMINE. SELECT changes session access
    // only; it never marks/deletes mail and we never issue CLOSE/EXPUNGE.
    let selected = if read_only {
        examine_verified(session, &u.target)?
    } else {
        session.select(&u.target).map_err(err)?
    };
    if selected.uid_validity != Some(u.validity) {
        return Err("上传前目录 UIDVALIDITY 无法确认或已变化，尚未提交".into());
    }
    if let Some(uid) = u.uid {
        let server_id = sent_fetch_match(session, uid, &raw, allow_renamed)?;
        if !u.server_message_id.is_empty() && server_id != u.server_message_id {
            return Err("已确认的服务器 Message-ID 已变化，请人工核对".into());
        }
        store.set_upload_server_id(&u.id, &server_id)?;
        store.receipt_upload(&u, uid)?;
        return store.complete_upload(&store.sent_upload(&u.id)?.unwrap());
    }
    if let Some((uid, server_id)) = sent_find(session, &u, &raw, allow_renamed)? {
        store.set_upload_server_id(&u.id, &server_id)?;
        store.receipt_upload(&u, uid)?;
        return store.complete_upload(&store.sent_upload(&u.id)?.unwrap());
    }
    if read_only {
        return Err("暂未找到唯一且内容一致的已发送副本；不会重新上传，请稍后只读核对".into());
    }
    store.submit_upload(&u)?;
    *capture.lock().map_err(err)? = AppendCapture {
        enabled: true,
        ..Default::default()
    };
    // imap 2.4 does not escape the mailbox in its APPEND builder.
    let quoted = u.target.replace('\\', "\\\\").replace('"', "\\\"");
    let (headers, _) = mailparse::parse_headers(&raw).map_err(err)?;
    use mailparse::MailHeaderMap;
    let date = headers
        .get_first_value("Date")
        .and_then(|v| chrono::DateTime::parse_from_rfc2822(&v).ok());
    let result =
        session.append_with_flags_and_date(&quoted, &raw, &[imap::types::Flag::Seen], date);
    capture.lock().map_err(err)?.enabled = false;
    if matches!(&result, Err(imap::error::Error::Append)) {
        // imap 2.4 emits Error::Append exclusively before writing the literal.
        // A tagged NO/BAD therefore proves this attempt transmitted no MIME.
        if let Some(reason) = append_rejection(&*capture.lock().map_err(err)?) {
            if account.provider == "qq" && reason == "Mail has saved by smtp!" {
                store.smtp_reported_upload(&u.id)?;
                return Err("服务器报告 SMTP 已保存；等待新连接只读核对，不会再次上传".into());
            }
            let error = format!("服务器明确拒绝上传，原件尚未传输：{reason}");
            store.reject_upload_before_literal(&u.id, &error)?;
            return Err(error);
        }
    }
    result.map_err(|e| format!("上传已提交但确认未取得：{e}；不会自动重复上传"))?;
    let uid = append_uid(&*capture.lock().map_err(err)?, u.validity)?;
    if let Some(uid) = uid {
        store.receipt_upload(&u, uid)?;
    }
    // Reopen read-only after APPEND; never CLOSE/EXPUNGE or change other flags.
    let mailbox = examine_verified(session, &u.target)?;
    let current = mailbox_uid_validity(session, &u.target, &mailbox)?;
    if current != Some(u.validity) {
        return Err("上传后目标目录的 UIDVALIDITY 已变化，只能核对结果".into());
    }
    let uid = match uid {
        Some(uid) => {
            let server_id = sent_fetch_match(session, uid, &raw, allow_renamed)?;
            store.set_upload_server_id(&u.id, &server_id)?;
            uid
        }
        None => {
            let (uid, server_id) = sent_find(session, &u, &raw, allow_renamed)?
                .ok_or("上传成功响应已收到，但副本尚未核对到；不会再次上传")?;
            store.set_upload_server_id(&u.id, &server_id)?;
            uid
        }
    };
    if u.uid.is_none() && store.sent_upload(&u.id)?.unwrap().uid.is_none() {
        store.receipt_upload(&u, uid)?;
    }
    store.complete_upload(&store.sent_upload(&u.id)?.unwrap())
}
pub(crate) fn upload_sent(store: &Store, job: &crate::sent_uploads::SentUpload) -> Result<()> {
    let target = store.upload_target(job)?;
    let gate = crate::sync_control::folder_gate(&store.root, &job.account_id, &target)?;
    let _guard = gate.lock().map_err(err)?;
    let (a, _) = store.upload_content(job)?;
    let capture = Arc::new(Mutex::new(AppendCapture::default()));
    let shared = capture.clone();
    let mut session =
        imap_session_using(&a, &auth::credentials(&a)?, None, |inner| AppendStream {
            inner,
            capture: shared,
        })?;
    upload_sent_session(store, job, &mut session, &capture)
}

#[cfg(test)]
mod sent_tests {
    use super::*;
    use std::{
        collections::VecDeque,
        io::{Cursor, Read},
    };
    #[derive(Debug)]
    struct Wire {
        responses: VecDeque<Vec<u8>>,
        current: Cursor<Vec<u8>>,
        pending: bool,
        written: Arc<Mutex<Vec<u8>>>,
    }
    impl Read for Wire {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.current.read(b)
        }
    }
    impl Write for Wire {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.written.lock().unwrap().extend(b);
            self.pending = true;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.pending {
                self.current = Cursor::new(self.responses.pop_front().unwrap_or_default());
                self.pending = false;
            }
            Ok(())
        }
    }
    fn session(
        replies: Vec<Vec<u8>>,
    ) -> (
        imap::Session<AppendStream<Wire>>,
        Arc<Mutex<AppendCapture>>,
        Arc<Mutex<Vec<u8>>>,
    ) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let capture = Arc::new(Mutex::new(AppendCapture::default()));
        let wire = Wire {
            responses: replies.into(),
            current: Cursor::new(Vec::new()),
            pending: false,
            written: written.clone(),
        };
        let client = imap::Client::new(AppendStream {
            inner: wire,
            capture: capture.clone(),
        });
        (
            client.login("fixture", "not-real").unwrap(),
            capture,
            written,
        )
    }
    fn examine(tag: &str, v: u32) -> Vec<u8> {
        format!("* 1 EXISTS\r\n* OK [UIDVALIDITY {v}] stable\r\n{tag} OK [READ-ONLY] done\r\n")
            .into_bytes()
    }
    fn fetch(tag: &str, uid: u32, raw: &[u8]) -> Vec<u8> {
        let mut r = format!("* 1 FETCH (UID {uid} BODY[] {{{}}}\r\n", raw.len()).into_bytes();
        r.extend(raw);
        r.extend(format!(")\r\n{tag} OK done\r\n").as_bytes());
        r
    }
    fn claim(s: &Store, id: &str) -> crate::sent_uploads::SentUpload {
        let u = s.sent_upload(id).unwrap().unwrap();
        assert!(s.claim_upload(&u).unwrap());
        u
    }
    #[test]
    fn append_uid_receipt_content_verification_and_source_link() {
        let (_temp, s, a, id, raw) = crate::sent_uploads::tests::fixture();
        let u = claim(&s, &id);
        let (mut session, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"+ ready\r\n".to_vec(),
            b"a5 OK [APPENDUID 7 9] appended\r\n".to_vec(),
            examine("a6", 7),
            fetch("a7", 9, &raw),
        ]);
        upload_sent_session(&s, &u, &mut session, &c).unwrap();
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "completed");
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().origin, "appended");
        assert!(s.has_source(&a.id, "Sent Messages", "7:9").unwrap());
        assert_eq!(
            String::from_utf8_lossy(&w.lock().unwrap())
                .matches(" APPEND ")
                .count(),
            1
        );
        assert!(!c.lock().unwrap().input.windows(20).any(|v| v == &raw[..20]));
    }
    #[test]
    fn existing_relay_copy_and_missing_appenduid_never_create_extra_duplicates() {
        let (_temp, s, _, id, raw) = crate::sent_uploads::tests::fixture();
        let u = claim(&s, &id);
        let mut relayed = b"Received: relay-added-trace\r\n".to_vec();
        relayed.extend(&raw);
        let (mut session, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH 9\r\na4 OK searched\r\n".to_vec(),
            fetch("a5", 9, &relayed),
        ]);
        upload_sent_session(&s, &u, &mut session, &c).unwrap();
        assert!(!String::from_utf8_lossy(&w.lock().unwrap()).contains("APPEND"));
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().origin, "existing");
        let (_temp, s, _, id, raw) = crate::sent_uploads::tests::fixture();
        let u = claim(&s, &id);
        let (mut session, c, _) = self::session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"+ ready\r\n".to_vec(),
            b"a5 OK appended\r\n".to_vec(),
            examine("a6", 7),
            b"* SEARCH 9\r\na7 OK searched\r\n".to_vec(),
            fetch("a8", 9, &raw),
        ]);
        upload_sent_session(&s, &u, &mut session, &c).unwrap();
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().uid, Some(9));
    }
    #[test]
    fn lost_confirmation_only_recovers_by_observation_and_never_reappends() {
        let (temp, s, _, id, raw) = crate::sent_uploads::tests::fixture();
        let u = claim(&s, &id);
        let (mut wire, c, _) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"+ ready\r\n".to_vec(),
            vec![],
        ]);
        assert!(upload_sent_session(&s, &u, &mut wire, &c).is_err());
        s.fail_upload(&id, "lost").unwrap();
        let s = Store::new(temp.path().into()).unwrap();
        assert!(s.due_uploads().unwrap().is_empty());
        assert!(s.sent_upload_action(&id, "retry").is_err());
        s.sent_upload_action(&id, "verify").unwrap();
        let u = claim(&s, &id);
        let (mut wire, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH 9\r\na4 OK searched\r\n".to_vec(),
            fetch("a5", 9, &raw),
        ]);
        upload_sent_session(&s, &u, &mut wire, &c).unwrap();
        assert!(!String::from_utf8_lossy(&w.lock().unwrap()).contains("APPEND"));
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "completed");
    }
    #[test]
    fn ambiguous_copies_content_changes_and_receipt_mismatch_stop_upload() {
        for ids in ["9 10", "9"] {
            let (_temp, s, _, id, raw) = crate::sent_uploads::tests::fixture();
            let u = claim(&s, &id);
            let mut replies = vec![
                b"a1 OK login\r\n".to_vec(),
                examine("a2", 7),
                examine("a3", 7),
                format!("* SEARCH {ids}\r\na4 OK searched\r\n").into_bytes(),
            ];
            if ids == "9" {
                let mut changed = raw.clone();
                changed.extend(b"changed");
                replies.push(fetch("a5", 9, &changed));
            }
            let (mut wire, c, w) = session(replies);
            assert!(upload_sent_session(&s, &u, &mut wire, &c).is_err());
            assert!(!String::from_utf8_lossy(&w.lock().unwrap()).contains("APPEND"));
        }
        for receipt in [
            "a5 OK [APPENDUID 8 9] done\r\n",
            "a5 OK [APPENDUID 7 9:9] done\r\n",
        ] {
            let (_temp, s, _, id, _) = crate::sent_uploads::tests::fixture();
            let u = claim(&s, &id);
            let (mut wire, c, _) = session(vec![
                b"a1 OK login\r\n".to_vec(),
                examine("a2", 7),
                examine("a3", 7),
                b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
                b"+ ready\r\n".to_vec(),
                receipt.as_bytes().to_vec(),
            ]);
            assert!(upload_sent_session(&s, &u, &mut wire, &c).is_err());
            s.fail_upload(&id, "bad receipt").unwrap();
            assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "uncertain");
        }
    }
    #[test]
    fn original_headers_mime_and_attachment_bytes_are_preserved() {
        let (_temp, _, _, _, raw) = crate::sent_uploads::tests::fixture();
        let mut traced = b"DKIM-Signature: relay\r\n".to_vec();
        traced.extend(&raw);
        assert!(sent_content_matches(&raw, &traced).unwrap());
        let mut changed = b"Reply-To: stranger@example.com\r\n".to_vec();
        changed.extend(&raw);
        assert!(!sent_content_matches(&raw, &changed).unwrap());
        for tail in [b"\r\n".as_slice(), b"\r\n\r\n".as_slice()] {
            let mut padded = raw.clone();
            padded.extend(tail);
            assert!(sent_content_matches(&raw, &padded).unwrap());
        }
        for tail in [b"extra epilogue".as_slice(), b"\r\n\r\n\r\n".as_slice()] {
            let mut changed = raw.clone();
            changed.extend(tail);
            assert!(!sent_content_matches(&raw, &changed).unwrap());
        }
        let plain = b"Message-ID: <plain@example.com>\r\nContent-Type: text/plain\r\n\r\nbody\r\n";
        let mut padded = plain.to_vec();
        padded.extend(b"\r\n");
        assert!(!sent_content_matches(plain, &padded).unwrap());
        let mut changed = raw.clone();
        changed.extend(b"modified body");
        assert!(!sent_content_matches(&raw, &changed).unwrap());
    }
    #[test]
    fn qq_rewritten_identifier_requires_unique_complete_payload_and_preserves_reply_links() {
        for duplicate in [false, true] {
            let (_temp, s, mut a, id, raw) = crate::sent_uploads::tests::fixture();
            a.provider = "qq".into();
            s.save_account(&a).unwrap();
            let u = claim(&s, &id);
            let remote = String::from_utf8(raw.clone())
                .unwrap()
                .replace(&u.message_id, "<rewritten@example.com>")
                .into_bytes();
            let (_, end) = mailparse::parse_headers(&remote).unwrap();
            let mut replies = vec![
                b"a1 OK login\r\n".to_vec(),
                examine("a2", 7),
                examine("a3", 7),
                b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
                if duplicate {
                    b"* SEARCH 9 10\r\na5 OK searched\r\n".to_vec()
                } else {
                    b"* SEARCH 9\r\na5 OK searched\r\n".to_vec()
                },
            ];
            let mut header = Vec::new();
            for uid in if duplicate { vec![9, 10] } else { vec![9] } {
                header.extend(
                    format!("* 1 FETCH (UID {uid} BODY[HEADER] {{{}}}\r\n", end).as_bytes(),
                );
                header.extend(&remote[..end]);
                header.extend(b")\r\n");
            }
            header.extend(b"a6 OK done\r\n");
            replies.push(header);
            replies.push(fetch("a7", 9, &remote));
            if duplicate {
                replies.push(fetch("a8", 10, &remote));
            }
            let (mut wire, c, w) = session(replies);
            let result = upload_sent_session(&s, &u, &mut wire, &c);
            assert!(!String::from_utf8_lossy(&w.lock().unwrap()).contains("APPEND"));
            if duplicate {
                assert!(result.is_err());
                continue;
            }
            result.unwrap();
            let completed = s.sent_upload(&id).unwrap().unwrap();
            assert_eq!(completed.server_message_id, "<rewritten@example.com>");
            assert_eq!(completed.origin, "existing");
            let local = s.snapshot(&crate::tests::query()).unwrap().messages[0].clone();
            assert_eq!(s.message_raw(&s.mail(&local.id).unwrap()).unwrap(), raw);
            let reply=b"From: recipient@example.com\r\nTo: test@example.com\r\nMessage-ID: <reply@example.com>\r\nIn-Reply-To: <rewritten@example.com>\r\nSubject: reply\r\nDate: Wed, 07 Oct 2026 00:00:00 +0000\r\n\r\nreply";
            s.ingest(&a, "INBOX", "7:12", reply, true).unwrap();
            assert_eq!(s.conversation(&local.id).unwrap().len(), 2);
        }
    }
    #[test]
    fn broad_qq_date_search_prefilters_headers_and_fetches_only_one_complete_candidate() {
        let (_temp, s, mut a, id, raw) = crate::sent_uploads::tests::fixture();
        a.provider = "qq".into();
        s.save_account(&a).unwrap();
        let u = claim(&s, &id);
        let remote = String::from_utf8(raw.clone())
            .unwrap()
            .replace(&u.message_id, "<rewritten@example.com>")
            .into_bytes();
        let (_, end) = mailparse::parse_headers(&remote).unwrap();
        let list = (1..=30)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let mut headers = Vec::new();
        for uid in 1..=30 {
            let mut header = remote[..end].to_vec();
            if uid != 30 {
                header = [b"Subject: unrelated\r\n".as_slice(), header.as_slice()].concat();
            }
            headers.extend(
                format!(
                    "* {uid} FETCH (UID {uid} BODY[HEADER] {{{}}}\r\n",
                    header.len()
                )
                .as_bytes(),
            );
            headers.extend(header);
            headers.extend(b")\r\n");
        }
        headers.extend(b"a6 OK done\r\n");
        let (mut wire, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK done\r\n".to_vec(),
            format!("* SEARCH {list}\r\na5 OK done\r\n").into_bytes(),
            headers,
            fetch("a7", 30, &remote),
        ]);
        upload_sent_session(&s, &u, &mut wire, &c).unwrap();
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().uid, Some(30));
        let commands = String::from_utf8_lossy(&w.lock().unwrap()).into_owned();
        assert_eq!(commands.matches("BODY.PEEK[]").count(), 1);
        assert!(!commands.contains("APPEND"));
    }
    #[test]
    fn renamed_candidate_with_same_boundary_but_changed_headers_never_uploads_or_logs_values() {
        let (_temp, s, mut account, id, raw) = crate::sent_uploads::tests::fixture();
        account.provider = "qq".into();
        s.save_account(&account).unwrap();
        let u = claim(&s, &id);
        let mut remote = String::from_utf8(raw.clone())
            .unwrap()
            .replace(&u.message_id, "<changed@example.com>")
            .into_bytes();
        remote = [
            b"Reply-To: private-fixture@example.com\r\n".as_slice(),
            remote.as_slice(),
        ]
        .concat();
        let (_, end) = mailparse::parse_headers(&remote).unwrap();
        let mut header = format!("* 1 FETCH (UID 9 BODY[HEADER] {{{end}}}\r\n").into_bytes();
        header.extend(&remote[..end]);
        header.extend(b")\r\na6 OK Header\r\n");
        let (mut wire, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"* SEARCH 9\r\na5 OK searched\r\n".to_vec(),
            header,
        ]);
        let e = upload_sent_session(&s, &u, &mut wire, &c).unwrap_err();
        assert!(e.contains("Reply-To"));
        assert!(!e.contains("private-fixture"));
        assert!(!String::from_utf8_lossy(&w.lock().unwrap()).contains("APPEND"));
        assert_eq!(
            s.upload_content(&s.sent_upload(&id).unwrap().unwrap())
                .unwrap()
                .1,
            raw
        );
    }
    #[test]
    fn smtp_saved_rejection_only_checks_fresh_connections_until_unique_copy_is_verified() {
        let (_temp, s, mut a, id, raw) = crate::sent_uploads::tests::fixture();
        a.provider = "qq".into();
        s.save_account(&a).unwrap();
        let u = claim(&s, &id);
        let (mut wire, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"* SEARCH\r\na5 OK searched\r\n".to_vec(),
            b"a6 NO Mail has saved by smtp!\r\n".to_vec(),
        ]);
        let error = upload_sent_session(&s, &u, &mut wire, &c).unwrap_err();
        s.fail_upload(&id, &error).unwrap();
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "checking");
        assert!(!w
            .lock()
            .unwrap()
            .windows(raw.len())
            .any(|bytes| bytes == raw));
        assert!(s.sent_upload_action(&id, "retry").is_err());
        for visible in [false, true] {
            let u = claim(&s, &id);
            let mut replies = vec![
                b"a1 OK login\r\n".to_vec(),
                examine("a2", 7),
                examine("a3", 7),
            ];
            if visible {
                replies.push(b"* SEARCH 9\r\na4 OK searched\r\n".to_vec());
                replies.push(fetch("a5", 9, &raw));
            } else {
                replies.push(b"* SEARCH\r\na4 OK searched\r\n".to_vec());
                replies.push(b"* SEARCH\r\na5 OK searched\r\n".to_vec());
            }
            let (mut wire, c, w) = session(replies);
            let result = upload_sent_session(&s, &u, &mut wire, &c);
            let commands = String::from_utf8_lossy(&w.lock().unwrap()).into_owned();
            for forbidden in ["APPEND", "SELECT ", "STORE", "EXPUNGE"] {
                assert!(!commands.contains(forbidden));
            }
            if let Err(e) = &result {
                s.fail_upload(&id, e).unwrap();
            }
            assert_eq!(
                s.sent_upload(&id).unwrap().unwrap().status,
                if visible { "completed" } else { "checking" }
            );
        }
        let completed = s.sent_upload(&id).unwrap().unwrap();
        assert_eq!(completed.origin, "existing");
        assert_eq!(completed.uid, Some(9));
        assert!(s.has_source(&a.id, "Sent Messages", "7:9").unwrap());
        assert_eq!(s.upload_content(&completed).unwrap().1, raw);
        assert_eq!(s.outbox().unwrap()[0].status, "sent");
    }
    #[test]
    fn tagged_rejection_before_literal_is_retryable_without_resending_smtp() {
        let (_temp, s, _, id, raw) = crate::sent_uploads::tests::fixture();
        let u = claim(&s, &id);
        let (mut wire, c, w) = session(vec![
            b"a1 OK login\r\n".to_vec(),
            examine("a2", 7),
            examine("a3", 7),
            b"* SEARCH\r\na4 OK searched\r\n".to_vec(),
            b"a5 NO APPEND not permitted\r\n".to_vec(),
        ]);
        let error = upload_sent_session(&s, &u, &mut wire, &c).unwrap_err();
        assert!(error.contains("原件尚未传输"));
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "blocked");
        assert!(!w.lock().unwrap().windows(raw.len()).any(|b| b == raw));
        s.sent_upload_action(&id, "retry").unwrap();
        assert_eq!(s.outbox().unwrap()[0].status, "sent");
        assert_eq!(s.sent_upload(&id).unwrap().unwrap().status, "queued");
    }
}

/// Size-only inventory through a fresh read-only connection for every directory.
/// A failed protocol stream is dropped here, never used for the next directory.
pub(crate) fn saving_inventory(
    store: &Store,
    a: &Account,
    folder: &str,
    control: &ConnectionControl,
) -> Result<crate::retention_budget::Inventory> {
    let secret = auth::credentials(a)?;
    let result = catch_unwind(AssertUnwindSafe(
        || -> Result<crate::retention_budget::Inventory> {
            if a.protocol == "imap" {
                let mut session = imap_session_using(a, &secret, Some(control), |stream| stream)?;
                let result = saving_imap_inventory(&mut session, folder, || {
                    crate::retention_budget::check_account(store, a, control)
                });
                if result.is_ok() {
                    let _ = session.logout();
                }
                result
            } else {
                let mut pop = pop_session_using(a, &secret, Some(control))?;
                pop_command(&mut pop, "UIDL")?;
                let before = pop_inventory_lines(&pop_multiline(&mut pop)?)?;
                crate::retention_budget::check_account(store, a, control)?;
                pop_command(&mut pop, "LIST")?;
                let sizes = pop_inventory_lines(&pop_multiline(&mut pop)?)?;
                pop_command(&mut pop, "UIDL")?;
                let after = pop_inventory_lines(&pop_multiline(&mut pop)?)?;
                let result = saving_pop_inventory(&before, &sizes, &after);
                if result.is_ok() {
                    let _ = pop_command(&mut pop, "QUIT");
                }
                result
            }
        },
    ))
    .unwrap_or_else(|_| Err("服务器预算响应解析异常，请重新检查".into()));
    control.clear();
    result
}
fn pop_inventory_lines(bytes: &[u8]) -> Result<std::collections::HashMap<u32, String>> {
    let text = std::str::from_utf8(bytes).map_err(err)?;
    let mut rows = std::collections::HashMap::new();
    for line in text.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() != 2 {
            return Err("POP3 数量/大小响应不完整".into());
        }
        let index: u32 = fields[0].parse().map_err(err)?;
        if index == 0 || rows.insert(index, fields[1].into()).is_some() {
            return Err("POP3 数量/大小响应含重复编号".into());
        }
    }
    Ok(rows)
}
fn saving_pop_inventory(
    before: &std::collections::HashMap<u32, String>,
    sizes: &std::collections::HashMap<u32, String>,
    after: &std::collections::HashMap<u32, String>,
) -> Result<crate::retention_budget::Inventory> {
    if before != after || before.len() != sizes.len() {
        return Err("检查期间服务器邮件数量或编号变化，请重新检查".into());
    }
    let mut remote_ids = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for (index, uidl) in before {
        if !remote_ids.insert(uidl) {
            return Err("POP3 返回重复邮件标识，无法估算剩余空间".into());
        }
        let size: u64 = sizes
            .get(index)
            .ok_or("服务器未返回全部邮件大小")?
            .parse()
            .map_err(err)?;
        if size == 0 {
            return Err("服务器返回无效邮件大小".into());
        }
        rows.push((uidl.clone(), size));
    }
    Ok(crate::retention_budget::Inventory { rows, stable: true })
}
fn saving_imap_inventory<T: std::io::Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
    check: impl Fn() -> Result<()>,
) -> Result<crate::retention_budget::Inventory> {
    check()?;
    let mailbox = examine_verified(session, folder)
        .map_err(|_| "服务器目录数量响应无效、被拒绝或连接中断".to_string())?;
    let mut ids = session
        .uid_search("ALL")
        .map_err(|_| "服务器邮件编号检查失败，预算未完成".to_string())?
        .into_iter()
        .collect::<Vec<_>>();
    let mut exists = mailbox.exists;
    for event in session.unsolicited_responses.try_iter() {
        if let imap::types::UnsolicitedResponse::Exists(n) = event {
            exists = n;
        }
    }
    if ids.len() != exists as usize {
        return Err("目录数量与邮件编号矛盾或检查期间发生变化，请重新检查".into());
    }
    if ids.len() > 200_000 || ids.contains(&0) {
        return Err("服务器目录编号异常或超过本次 20 万封检查范围".into());
    }
    let validity = mailbox.uid_validity.filter(|v| *v > 0);
    ids.sort_unstable();
    let mut rows = Vec::new();
    for batch in ids.chunks(500) {
        check()?;
        let requested = batch
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let set = batch
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response = session
            .run_command_and_read_response(format!("UID FETCH {set} (UID RFC822.SIZE)"))
            .map_err(|_| "服务器大小响应无效、被拒绝或连接中断".to_string())?;
        let sizes = saving_sizes(&response, &requested)?;
        for uid in batch {
            let size = *sizes
                .get(uid)
                .ok_or("服务器未返回全部邮件大小，预算检查未完成")?;
            let remote =
                validity.map_or_else(|| format!("unknown:{uid}"), |v| format!("{v}:{uid}"));
            rows.push((remote, size));
        }
    }
    check()?;
    let final_mailbox = examine_verified(session, folder)
        .map_err(|_| "服务器目录数量响应无效、被拒绝或连接中断".to_string())?;
    if final_mailbox.uid_validity.filter(|v| *v > 0) != validity {
        return Err("检查期间 UIDVALIDITY 变化，请重新检查".into());
    }
    let after = session
        .uid_search("ALL")
        .map_err(|_| "服务器邮件编号检查失败，预算未完成".to_string())?;
    let mut final_exists = final_mailbox.exists;
    for event in session.unsolicited_responses.try_iter() {
        if let imap::types::UnsolicitedResponse::Exists(n) = event {
            final_exists = n;
        }
    }
    if after.len() != final_exists as usize
        || after.len() != ids.len()
        || ids.iter().any(|uid| !after.contains(uid))
    {
        return Err("检查期间服务器目录变化，请重新检查预算".into());
    }
    Ok(crate::retention_budget::Inventory {
        rows,
        stable: validity.is_some(),
    })
}
fn saving_sizes(
    response: &[u8],
    requested: &std::collections::HashSet<u32>,
) -> Result<std::collections::HashMap<u32, u64>> {
    let mut rows = std::collections::HashMap::new();
    let mut remaining = response;
    while !remaining.is_empty() {
        let (rest, response) = imap_proto::parse_response(remaining)
            .map_err(|_| "服务器邮件大小响应无效或不完整".to_string())?;
        remaining = rest;
        if let imap_proto::Response::Fetch(_, attrs) = response {
            let uid = attrs.iter().find_map(|a| {
                if let imap_proto::AttributeValue::Uid(v) = a {
                    Some(*v)
                } else {
                    None
                }
            });
            let Some(uid) = uid.filter(|uid| requested.contains(uid)) else {
                continue;
            };
            if attrs
                .iter()
                .filter(|a| matches!(a, imap_proto::AttributeValue::Uid(_)))
                .count()
                != 1
            {
                return Err("服务器大小响应含重复邮件编号".into());
            }
            let sizes = attrs
                .iter()
                .filter_map(|a| {
                    if let imap_proto::AttributeValue::Rfc822Size(v) = a {
                        Some(*v as u64)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            if sizes.len() != 1 || sizes[0] == 0 || rows.insert(uid, sizes[0]).is_some() {
                return Err("服务器邮件大小缺失、重复或无效".into());
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod saving_inventory_tests {
    use super::*;
    use std::io::{Cursor, Read};
    #[derive(Debug)]
    struct Transcript {
        input: Cursor<Vec<u8>>,
        output: Arc<Mutex<Vec<u8>>>,
    }
    impl Read for Transcript {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(bytes)
        }
    }
    impl Write for Transcript {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.output.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn inventory(response: &str) -> (Result<crate::retention_budget::Inventory>, String) {
        let output = Arc::new(Mutex::new(Vec::new()));
        let transcript = Transcript {
            input: Cursor::new(response.as_bytes().to_vec()),
            output: output.clone(),
        };
        let mut session = imap::Client::new(transcript)
            .login("fixture", "fixture-only")
            .unwrap();
        let result = saving_imap_inventory(&mut session, "INBOX", || Ok(()));
        let commands = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        (result, commands)
    }
    #[test]
    fn imap_logout_accepts_bye_without_tagged_completion() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let transcript = Transcript {
            input: Cursor::new(b"a1 OK Login\r\n* BYE iCloud closing\r\n".to_vec()),
            output: output.clone(),
        };
        let session = imap::Client::new(transcript)
            .login("fixture", "fixture-only")
            .unwrap();

        best_effort_imap_logout(session);

        let commands = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(commands.contains("a2 LOGOUT"));
    }
    fn response(validity: &str, last_validity: &str, fetch: &str, after: &str) -> String {
        format!("a1 OK Login\r\n* 2 EXISTS\r\n* FLAGS ()\r\n{validity}a2 OK [READ-ONLY] Open\r\n* SEARCH 12 13\r\na3 OK Search\r\n{fetch}a4 OK Sizes\r\n* 2 EXISTS\r\n* FLAGS ()\r\n{last_validity}a5 OK [READ-ONLY] Open\r\n* SEARCH {after}\r\na6 OK Search\r\n")
    }
    #[test]
    fn size_inventory_reads_all_server_uids_without_body_marking_or_source_mutation() {
        let r = response(
            "* OK [UIDVALIDITY 7] Valid\r\n",
            "* OK [UIDVALIDITY 7] Valid\r\n",
            "* 1 FETCH (UID 12 RFC822.SIZE 100)\r\n* 2 FETCH (UID 13 RFC822.SIZE 200)\r\n",
            "12 13",
        );
        let (result, commands) = inventory(&r);
        let data = result.unwrap();
        assert_eq!(data.rows, vec![("7:12".into(), 100), ("7:13".into(), 200)]);
        assert!(data.stable);
        assert!(commands.contains("EXAMINE \"INBOX\""));
        assert!(commands.contains("UID FETCH 12,13 (UID RFC822.SIZE)"));
        for forbidden in ["BODY", "STORE", "SELECT INBOX", "MOVE", "EXPUNGE"] {
            assert!(!commands.contains(forbidden));
        }
    }
    #[test]
    fn missing_sizes_truncated_and_changed_namespaces_never_claim_complete_inventory() {
        let v = "* OK [UIDVALIDITY 7] Valid\r\n";
        for fetch in [
            "* 1 FETCH (UID 12 RFC822.SIZE 100)\r\n",
            "* 1 FETCH (UID 12 RFC822.SIZE 100)\r\n* 2 FETCH (UID 13 RFC822.SIZE 0)\r\n",
            "* 1 FETCH (UID 12 RFC822.SIZE 100)\r\n* 2 FETCH (UID 13 RFC822.SIZE 200",
        ] {
            assert!(inventory(&response(v, v, fetch, "12 13")).0.is_err());
        }
        let fetch = "* 1 FETCH (UID 12 RFC822.SIZE 100)\r\n* 2 FETCH (UID 13 RFC822.SIZE 200)\r\n";
        assert!(inventory(&response(
            v,
            "* OK [UIDVALIDITY 8] Valid\r\n",
            fetch,
            "12 13"
        ))
        .0
        .is_err());
        assert!(inventory(&response(v, v, fetch, "12 14")).0.is_err());
        assert!(
            !inventory(&response("", "", fetch, "12 13"))
                .0
                .unwrap()
                .stable
        );
        let r = response(v, v, fetch, "12 13").replacen(
            "a4 OK Sizes\r\n* 2 EXISTS",
            "a4 OK Sizes\r\n* 0 EXISTS",
            1,
        );
        assert!(inventory(&r).0.is_err());
        assert!(saving_sizes(
            b"* 1 FETCH (UID 12 UID 13 RFC822.SIZE 100)\r\n",
            &std::collections::HashSet::from([12, 13])
        )
        .is_err());
    }
    #[test]
    fn contradictory_container_stops_before_size_fetch() {
        let (result, commands) = inventory("a1 OK Login\r\n* 0 EXISTS\r\n* FLAGS ()\r\na2 OK [READ-ONLY] Open\r\n* SEARCH 12\r\na3 OK Search\r\n");
        assert!(result.is_err());
        assert!(!commands.contains("UID FETCH"));
    }
    #[test]
    fn pop_sizes_require_complete_unique_uidl_and_stable_snapshot() {
        let before = pop_inventory_lines(b"1 abc\r\n2 def\r\n").unwrap();
        let sizes = pop_inventory_lines(b"1 100\r\n2 200\r\n").unwrap();
        assert_eq!(
            saving_pop_inventory(&before, &sizes, &before)
                .unwrap()
                .rows
                .len(),
            2
        );
        assert!(saving_pop_inventory(
            &before,
            &sizes,
            &pop_inventory_lines(b"1 abc\r\n2 changed\r\n").unwrap()
        )
        .is_err());
        assert!(pop_inventory_lines(b"1 abc\r\n1 def\r\n").is_err());
        assert!(saving_pop_inventory(
            &pop_inventory_lines(b"1 abc\r\n2 abc\r\n").unwrap(),
            &sizes,
            &before
        )
        .is_err());
    }
    #[test]
    fn connection_errors_report_explicit_stage_and_endpoint() {
        let closed_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let tcp_err = socket("127.0.0.1", closed_port).unwrap_err();
        assert!(
            tcp_err.contains(&format!("连接服务器失败（127.0.0.1:{closed_port}）：")),
            "unexpected tcp error: {tcp_err}"
        );

        let mut account = Account {
            id: "acc-stage-test".into(),
            name: "测试邮箱".into(),
            email: "tester@example.com".into(),
            provider: "custom".into(),
            protocol: "imap".into(),
            incoming_host: "127.0.0.1".into(),
            incoming_port: closed_port,
            incoming_tls: "tls".into(),
            smtp_host: "127.0.0.1".into(),
            smtp_port: closed_port,
            smtp_tls: "tls".into(),
            username: "tester@example.com".into(),
            smtp_username: String::new(),
            auth: "password".into(),
            oauth_client_id: String::new(),
            enabled: true,
            save_locally: true,
            server_retention_days: None,
            last_sync: None,
            error: None,
        };
        let secret = Secret {
            password: "test-password".into(),
            ..Default::default()
        };
        let stages = std::cell::RefCell::new(Vec::<String>::new());
        let closed_err = test_with_progress(&account, &secret, &|stage| {
            stages.borrow_mut().push(stage.to_string());
        })
        .unwrap_err();
        assert_eq!(*stages.borrow(), vec!["incoming".to_string()]);
        assert!(
            closed_err.contains(&format!("连接服务器失败（127.0.0.1:{closed_port}）：")),
            "unexpected closed port error: {closed_err}"
        );

        let tls_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tls_port = tls_listener.local_addr().unwrap().port();
        let tls_server = std::thread::spawn(move || {
            let _ = tls_listener.accept();
        });
        account.incoming_port = tls_port;
        let tls_err = test_with_progress(&account, &secret, &|_| {}).unwrap_err();
        tls_server.join().unwrap();
        assert!(
            tls_err.contains(&format!("收件 TLS 握手失败（127.0.0.1:{tls_port}）：")),
            "unexpected tls error: {tls_err}"
        );

        let starttls_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let starttls_port = starttls_listener.local_addr().unwrap().port();
        let starttls_server = std::thread::spawn(move || {
            let _ = starttls_listener.accept();
        });
        account.incoming_port = starttls_port;
        account.incoming_tls = "starttls".into();
        let starttls_err = test_with_progress(&account, &secret, &|_| {}).unwrap_err();
        starttls_server.join().unwrap();
        assert!(
            starttls_err.contains("IMAP STARTTLS"),
            "unexpected starttls error: {starttls_err}"
        );
    }

    #[test]
    fn remote_folder_names_are_trimmed_and_reject_reserved_or_ambiguous_values() {
        let mut account = crate::tests::account();
        let cached = vec![RemoteFolder {
            account_id: account.id.clone(),
            name: "Projects".into(),
            display_name: "Projects".into(),
            delimiter: Some("/".into()),
            selectable: true,
            sync_error: None,
            detected_roles: None,
            roles: Vec::new(),
        }];
        assert_eq!(
            validate_remote_folder_name(&account, &cached, "  Archive 2026  ").unwrap(),
            "Archive 2026"
        );
        let unicode = validate_remote_folder_name(&account, &cached, "  项目 2026  ").unwrap();
        assert_eq!(crate::remote::display_name(&unicode), "项目 2026");
        let unicode_cached = vec![RemoteFolder {
            account_id: account.id.clone(),
            name: unicode,
            display_name: "项目 2026".into(),
            delimiter: Some("/".into()),
            selectable: true,
            sync_error: None,
            detected_roles: None,
            roles: Vec::new(),
        }];
        assert!(validate_remote_folder_name(&account, &unicode_cached, "项目 2026").is_err());
        for invalid in [
            "", "INBOX", "inbox", "projects", "/Archive", "Archive/", "A//B",
        ] {
            assert!(
                validate_remote_folder_name(&account, &cached, invalid).is_err(),
                "{invalid} should be rejected"
            );
        }
        assert!(validate_remote_folder_name(&account, &cached, "A\nB").is_err());
        account.enabled = false;
        assert!(validate_remote_folder_name(&account, &cached, "Archive").is_err());
        account.enabled = true;
        account.protocol = "pop3".into();
        assert!(validate_remote_folder_name(&account, &cached, "Archive").is_err());
    }

    #[test]
    fn only_selectable_custom_folders_can_be_renamed_or_deleted() {
        let mut account = crate::tests::account();
        let folder = |name: &str, selectable: bool, roles: Vec<FolderRole>| RemoteFolder {
            account_id: account.id.clone(),
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            selectable,
            sync_error: None,
            detected_roles: None,
            roles,
        };
        let cached = vec![
            folder("Projects", true, Vec::new()),
            folder("INBOX", true, vec![FolderRole::Inbox]),
            folder("Sent", true, vec![FolderRole::Sent]),
            folder("Container", false, Vec::new()),
        ];
        assert_eq!(
            validate_existing_remote_folder(&account, &cached, "Projects", "重命名")
                .unwrap()
                .name,
            "Projects"
        );
        for invalid in ["INBOX", "Sent", "Container", "Missing"] {
            assert!(
                validate_existing_remote_folder(&account, &cached, invalid, "删除").is_err(),
                "{invalid} should be rejected"
            );
        }
        account.enabled = false;
        assert!(validate_existing_remote_folder(&account, &cached, "Projects", "删除").is_err());
        account.enabled = true;
        account.protocol = "pop3".into();
        assert!(validate_existing_remote_folder(&account, &cached, "Projects", "删除").is_err());
    }
}

#[cfg(test)]
mod charset_tests {
    use super::{declared_charset, snippet_text};

    fn part(charset: &str, body: &[u8]) -> Vec<u8> {
        let mut raw = format!(
            "Content-Type: text/plain; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n\r\n"
        )
        .into_bytes();
        raw.extend_from_slice(body);
        raw
    }

    #[test]
    fn reads_the_declared_charset() {
        assert_eq!(
            declared_charset("Content-Type: text/plain; charset=\"windows-1254\"\r\n\r\nx")
                .map(|e| e.name()),
            Some("windows-1254")
        );
        assert!(declared_charset("no headers here").is_none());
    }

    #[test]
    fn decodes_a_turkish_body_instead_of_showing_replacement_characters() {
        // Ç a ğ l a — 0xC7 0x61 0xF0 0x6C 0x61 in Windows-1254.
        let raw = part(
            "windows-1254",
            b"Merhaba, From: \xC7\x61\xF0\x6C\x61 AKSU. Bu e-posta bir deneme.\r\n",
        );
        let out = snippet_text(&raw).expect("turkish body must decode");
        assert!(out.contains("Çağla AKSU"), "{out}");
        assert!(!out.contains('\u{FFFD}'), "{out}");
    }

    #[test]
    fn drops_a_utf8_slice_cut_mid_character_instead_of_emitting_a_replacement_char() {
        // “座” is E5 BA A7; cut it after the first byte.
        let mut body = "Dear 附件报关单请查收核对 Levi Lin 座".as_bytes().to_vec();
        body.truncate(body.len() - 2);
        let raw = part("utf-8", &body);
        let out = snippet_text(&raw);
        if let Some(preview) = out {
            assert!(!preview.contains('\u{FFFD}'), "{preview}");
        }
    }

    #[test]
    fn refuses_a_preview_that_could_only_be_rendered_with_replacement_characters() {
        let raw = part(
            "utf-8",
            b"From: \xC7\x61\xF0\x6C\x61 AKSU\xFF\xFE broken bytes here",
        );
        assert!(snippet_text(&raw).is_none());
    }
}
