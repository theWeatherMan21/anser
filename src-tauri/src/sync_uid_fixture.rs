//! 合成 IMAP 协议夹具：按账号 × 文件夹对照服务端与本地 UID 集合。
//!
//! 这不是"总数相等"的冒烟测试：每个场景都记录服务端 UID 集合、本地活动
//! 来源 UID 集合，以及 missing / extra 两个差集的实际计数。期望集合来自
//! 夹具里的 IMAP 服务器状态本身，不是被测 SQL 的派生结果。
//!
//! 一条命令复跑（--nocapture 会打印每个文件夹的差集计数）：
//!
//! ```text
//! cargo test --manifest-path src-tauri/Cargo.toml --lib sync_uid_fixture -- --nocapture --test-threads=1
//! ```
//!
//! 覆盖：全量基线、UIDVALIDITY 变化、服务端删除、部分失败、push 中断续传、
//! 失败后重试。全部只读写临时目录里的隔离库；不发真实邮件、不碰生产库、
//! 不启动或操作用户 App。输出只含夹具账号 id 与文件夹名（INBOX/Archive），
//! 不含业务邮件或凭据。
use crate::models::Account;
use crate::store::Store;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One synthetic server folder. Tests mutate this through the shared handle to
/// simulate a UIDVALIDITY rollover, a server-side deletion, a partial failure
/// and its later repair.
#[derive(Clone, Debug)]
struct FixtureFolder {
    name: String,
    validity: u32,
    uids: Vec<u32>,
    /// Reject the single-message BODY fetch for this UID (tagged NO).
    reject_fetch: Option<u32>,
    /// Reject the batched `UID FETCH ... (UID FLAGS)` backfill (tagged NO).
    reject_flags: bool,
    /// EXAMINE reports messages but `UID SEARCH ALL` returns an empty list.
    search_empty: bool,
    /// Deliver the BODY for this UID, then drop the TCP connection without a
    /// tagged response: the real "Connection Lost" mid-fetch shape.
    drop_after_body: Option<u32>,
    /// Same as `drop_after_body` but on the header-only fetch path.
    drop_after_header: Option<u32>,
    /// Deliver the FLAGS response for this UID and then drop the TCP connection
    /// without a tagged response (used for a post-ingest disconnect whose
    /// reconnect scan has no new mail).
    drop_after_flags: Option<u32>,
    /// 断连故障持续存在（每次会话都断）：用于验证同轮重连额度用尽后
    /// 必须显式报「本轮收取未完成」。默认 false = 故障一次性（断一次后
    /// 自动清除，模拟服务器恢复，让同轮重连能成功收敛）。
    persist_fault: bool,
}

impl FixtureFolder {
    fn new(name: &str, validity: u32, uids: &[u32]) -> Self {
        Self {
            name: name.into(),
            validity,
            uids: uids.to_vec(),
            reject_fetch: None,
            reject_flags: false,
            search_empty: false,
            drop_after_body: None,
            drop_after_header: None,
            drop_after_flags: None,
            persist_fault: false,
        }
    }
}

type FolderState = Arc<Mutex<Vec<FixtureFolder>>>;

fn raw_for(folder: &str, uid: u32) -> Vec<u8> {
    format!(
        "From: fixture@example.com\r\nTo: ops@example.com\r\nSubject: UID fixture {folder} {uid}\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\nMessage-ID: <uid-fixture-{folder}-{uid}@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSynthetic body for {folder} UID {uid}. ANSER_SECRET_MARKER leak-canary\r\n"
    )
    .into_bytes()
}

fn internal_date(uid: u32) -> String {
    // Distinct but valid INTERNALDATE per UID; no real timestamps are used.
    format!("09-Oct-2026 01:{:02}:00 +0000", uid % 60)
}

fn parse_set(set: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in set.split(',') {
        let trimmed = part.trim();
        if let Some((a, b)) = trimmed.split_once(':') {
            if let (Ok(start), Ok(end)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                if start <= end {
                    out.extend(start..=end);
                } else {
                    out.extend((end..=start).rev());
                }
            }
        } else if let Ok(v) = trimmed.parse::<u32>() {
            out.push(v);
        }
    }
    out
}

/// Minimal IMAP4rev1 subset used by the receive path. It answers by command
/// shape instead of a fixed transcript, so the client may issue any valid
/// order (and retries) without the fixture desynchronizing.
fn serve(
    listener: TcpListener,
    folders: FolderState,
    commands: Arc<Mutex<Vec<String>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    let _ = listener.set_nonblocking(true);
    let mut workers = Vec::new();
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        match listener.accept() {
            Ok((socket, _)) => {
                let _ = socket.set_nonblocking(false);
                let f = folders.clone();
                let c = commands.clone();
                workers.push(std::thread::spawn(move || handle_session(socket, f, c)));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break,
        }
    }
    for w in workers {
        let _ = w.join();
    }
}

fn handle_session(socket: TcpStream, folders: FolderState, commands: Arc<Mutex<Vec<String>>>) {
    let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(5)));
    let mut peer = BufReader::new(socket);
    if peer
        .get_mut()
        .write_all(b"* OK Anser fixture IMAP4rev1\r\n")
        .is_err()
    {
        return;
    }
    let mut examined: Option<String> = None;
    loop {
        let mut line = String::new();
        if peer.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let command = line.trim_end().to_string();
        commands.lock().unwrap().push(command.clone());
        let mut parts = command.splitn(2, ' ');
        let tag = parts.next().unwrap_or("*").to_string();
        let rest = parts.next().unwrap_or("").trim();
        let upper = rest.to_uppercase();
        let mut out: Vec<u8> = Vec::new();
        if upper.starts_with("LOGIN") {
            out.extend_from_slice(format!("{tag} OK Login\r\n").as_bytes());
        } else if upper.starts_with("CAPABILITY") {
            out.extend_from_slice(
                format!("* CAPABILITY IMAP4rev1\r\n{tag} OK Caps\r\n").as_bytes(),
            );
        } else if upper.starts_with("LIST") {
            let folders = folders.lock().unwrap().clone();
            for folder in &folders {
                out.extend_from_slice(
                    format!("* LIST () \"/\" \"{}\"\r\n", folder.name).as_bytes(),
                );
            }
            out.extend_from_slice(format!("{tag} OK Listed\r\n").as_bytes());
        } else if upper.starts_with("EXAMINE") || upper.starts_with("SELECT") {
            let name = rest
                .splitn(2, ' ')
                .nth(1)
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string();
            let found = folders
                .lock()
                .unwrap()
                .iter()
                .find(|folder| folder.name == name)
                .cloned();
            match found {
                Some(folder) => {
                    examined = Some(folder.name.clone());
                    out.extend_from_slice(
                        format!(
                            "* {} EXISTS\r\n* OK [UIDVALIDITY {}] Valid\r\n{tag} OK [READ-ONLY] Opened\r\n",
                            folder.uids.len(),
                            folder.validity
                        )
                        .as_bytes(),
                    );
                }
                None => out.extend_from_slice(format!("{tag} NO No such mailbox\r\n").as_bytes()),
            }
        } else if upper.starts_with("UID SEARCH") {
            let found = examined.as_deref().and_then(|name| {
                folders
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|folder| folder.name == name)
                    .cloned()
            });
            match found {
                Some(folder) => {
                    if folder.search_empty {
                        out.extend_from_slice(
                            format!("* SEARCH\r\n{tag} OK Searched\r\n").as_bytes(),
                        );
                    } else {
                        let ids = folder
                            .uids
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(" ");
                        out.extend_from_slice(
                            format!("* SEARCH {ids}\r\n{tag} OK Searched\r\n").as_bytes(),
                        );
                    }
                }
                None => out.extend_from_slice(format!("{tag} NO Not selected\r\n").as_bytes()),
            }
        } else if upper.starts_with("UID FETCH") {
            let found = examined.as_deref().and_then(|name| {
                folders
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|folder| folder.name == name)
                    .cloned()
            });
            let Some(folder) = found else {
                out.extend_from_slice(format!("{tag} NO Not selected\r\n").as_bytes());
                if peer.get_mut().write_all(&out).is_err() {
                    return;
                }
                continue;
            };
            // `UID FETCH <set> (<items>)`
            let after = rest
                .strip_prefix("UID FETCH ")
                .or_else(|| rest.strip_prefix("uid fetch "))
                .unwrap_or("");
            let (set, items) = match after.split_once(' ') {
                Some((set, items)) => (set, items),
                None => ("", ""),
            };
            let items_upper = items.to_uppercase();
            if items_upper.contains("BODY.PEEK[]") || items_upper.contains("BODY[]") {
                let req_uids = parse_set(set);
                let mut rejected = false;
                let mut seq = 0usize;
                for uid in req_uids {
                    if folder.reject_fetch == Some(uid) {
                        out.clear();
                        out.extend_from_slice(
                            format!("{tag} NO Fixture fetch rejected\r\n").as_bytes(),
                        );
                        rejected = true;
                        break;
                    }
                    let raw = raw_for(&folder.name, uid);
                    seq += 1;
                    out.extend_from_slice(
                        format!(
                            "* {seq} FETCH (UID {uid} FLAGS () INTERNALDATE \"{}\" RFC822.SIZE {} BODY[] {{{}}}\r\n",
                            internal_date(uid),
                            raw.len(),
                            raw.len()
                        )
                        .as_bytes(),
                    );
                    out.extend_from_slice(&raw);
                    out.extend_from_slice(b")\r\n");
                    if folder.drop_after_body == Some(uid) {
                        if !folder.persist_fault {
                            if let Ok(mut guard) = folders.lock() {
                                if let Some(f) =
                                    guard.iter_mut().find(|f| f.name == folder.name)
                                {
                                    f.drop_after_body = None;
                                }
                            }
                        }
                        let _ = peer.get_mut().write_all(&out);
                        std::thread::sleep(Duration::from_millis(100));
                        return;
                    }
                }
                if !rejected {
                    out.extend_from_slice(format!("{tag} OK Body\r\n").as_bytes());
                }
            } else if items_upper.contains("BODY.PEEK[HEADER") {
                // Header-only folders: answer the batch with the header slice.
                let mut seq = 0;
                for uid in parse_set(set) {
                    let raw = raw_for(&folder.name, uid);
                    let end = raw
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|p| p + 4)
                        .unwrap_or(raw.len());
                    let header = &raw[..end];
                    let body_text = &raw[end..];
                    let wants_text = items_upper.contains("BODY.PEEK[TEXT]");
                    seq += 1;
                    out.extend_from_slice(
                        format!(
                            "* {seq} FETCH (UID {uid} FLAGS () INTERNALDATE \"{}\" RFC822.SIZE {} BODY[HEADER] {{{}}}\r\n",
                            internal_date(uid),
                            raw.len(),
                            header.len()
                        )
                        .as_bytes(),
                    );
                    out.extend_from_slice(header);
                    if wants_text {
                        out.extend_from_slice(
                            format!(" BODY[TEXT]<0> {{{}}}\r\n", body_text.len()).as_bytes(),
                        );
                        out.extend_from_slice(body_text);
                    }
                    out.extend_from_slice(b")\r\n");
                    if folder.drop_after_header == Some(uid) {
                        // 与 BODY 断连同款的一次性语义：触发后清除标记。
                        if !folder.persist_fault {
                            if let Ok(mut guard) = folders.lock() {
                                if let Some(f) =
                                    guard.iter_mut().find(|f| f.name == folder.name)
                                {
                                    f.drop_after_header = None;
                                }
                            }
                        }
                        // Cut BEFORE the tagged OK: header octets were sent,
                        // tagged response and later UIDs never delivered.
                        let _ = peer.get_mut().write_all(&out);
                        std::thread::sleep(Duration::from_millis(100));
                        return;
                    }
                }
                out.extend_from_slice(format!("{tag} OK Header batch\r\n").as_bytes());
            } else if items_upper.contains("INTERNALDATE") && !items_upper.contains("FLAGS") {
                let mut seq = 0;
                for uid in parse_set(set) {
                    if folder.uids.contains(&uid) {
                        seq += 1;
                        out.extend_from_slice(
                            format!(
                                "* {seq} FETCH (UID {uid} INTERNALDATE \"{}\")\r\n",
                                internal_date(uid)
                            )
                            .as_bytes(),
                        );
                    }
                }
                out.extend_from_slice(format!("{tag} OK Dates\r\n").as_bytes());
            } else if items_upper.contains("FLAGS") {
                if folder.reject_flags {
                    out.extend_from_slice(
                        format!("{tag} NO Fixture flags rejected\r\n").as_bytes(),
                    );
                } else {
                    let drop_uid = folder.drop_after_flags;
                    let mut seq = 0;
                    let requested = parse_set(set);
                    for uid in requested {
                        if folder.uids.contains(&uid) {
                            seq += 1;
                            out.extend_from_slice(
                                format!("* {seq} FETCH (UID {uid} FLAGS ())\r\n").as_bytes(),
                            );
                            if drop_uid == Some(uid) {
                                if !folder.persist_fault {
                                    if let Ok(mut guard) = folders.lock() {
                                        if let Some(f) =
                                            guard.iter_mut().find(|f| f.name == folder.name)
                                        {
                                            f.drop_after_flags = None;
                                        }
                                    }
                                }
                                // Deliver this UID's FLAGS response, then drop
                                // before the tagged OK so the client sees EOF.
                                let _ = peer.get_mut().write_all(&out);
                                std::thread::sleep(Duration::from_millis(100));
                                return;
                            }
                        }
                    }
                    out.extend_from_slice(format!("{tag} OK Flags\r\n").as_bytes());
                }
            } else {
                out.extend_from_slice(format!("{tag} OK Fetch\r\n").as_bytes());
            }
        } else if upper.starts_with("NOOP") {
            out.extend_from_slice(format!("{tag} OK Alive\r\n").as_bytes());
        } else if upper.starts_with("LOGOUT") {
            out.extend_from_slice(b"* BYE Logging out\r\n");
            out.extend_from_slice(format!("{tag} OK Bye\r\n").as_bytes());
            let _ = peer.get_mut().write_all(&out);
            return;
        } else {
            // Anything else is acknowledged so an unexpected optional command
            // cannot deadlock the fixture; the test still asserts what mattered.
            out.extend_from_slice(
                format!("{tag} OK {}\r\n", rest.split(' ').next().unwrap_or("")).as_bytes(),
            );
        }
        if peer.get_mut().write_all(&out).is_err() {
            return;
        }
    }
}

/// Connect one synthetic account, run a full scope sync, and return the
/// command log (used to prove that no write command was ever issued).
fn sync_account(
    store: &Store,
    account: &Account,
    folders: &FolderState,
    updated: &impl Fn(),
    only: Option<&str>,
) -> (crate::models::Result<u32>, Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_folders = folders.clone();
    let server_commands = commands.clone();
    let server_stop = stop.clone();
    let server = std::thread::spawn(move || {
        serve(listener, server_folders, server_commands, server_stop)
    });
    let connect_session = |attempts: u32| -> crate::models::Result<imap::Session<TcpStream>> {
        let mut last = String::from("未知错误");
        for _ in 0..=attempts {
            match TcpStream::connect(address) {
                Ok(socket) => {
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    socket
                        .set_write_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut client = imap::Client::new(socket);
                    // login() consumes the greeting emitted by serve().
                    return client
                        .login("fixture", "fixture-only")
                        .map_err(|(error, _)| error.to_string());
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(last)
    };
    let mut session = connect_session(10).unwrap();
    // 同轮有限重连的夹具入口：断连后经此闭包重建会话（服务器循环 accept）。
    let mut reconnect = move || connect_session(10);
    let result = crate::network::sync_with_same_round_reconnect(
        store,
        account,
        &mut session,
        updated,
        only,
        None,
        &mut reconnect,
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(session);
    let _ = server.join();
    let written = commands.lock().unwrap().clone();
    (result, written)
}

fn fixture_account(id: &str) -> Account {
    let mut account = crate::tests::account();
    account.id = id.into();
    account.email = format!("{id}@example.com");
    account
}

fn local_uids(store: &Store, account: &Account, folder: &str, validity: u32) -> Vec<u32> {
    let mut uids = store
        .folder_uids(&account.id, folder, validity)
        .unwrap()
        .into_iter()
        .collect::<Vec<_>>();
    uids.sort_unstable();
    uids
}

/// Compare one folder's server UID set against the local active UID set and
/// print the diff counts. Returns (missing, extra).
fn assert_folder_matches(
    account: &Account,
    folder: &FixtureFolder,
    local: &[u32],
    context: &str,
) -> (usize, usize) {
    let mut server = folder.uids.clone();
    server.sort_unstable();
    server.dedup();
    let missing = server.iter().filter(|uid| !local.contains(uid)).count();
    let extra = local.iter().filter(|uid| !server.contains(uid)).count();
    println!(
        "[uid-reconcile] {context} account={} folder={} validity={} server={} local={} missing={} extra={}",
        account.id,
        folder.name,
        folder.validity,
        server.len(),
        local.len(),
        missing,
        extra
    );
    assert_eq!(
        missing, 0,
        "{context}: 服务端有、本地缺 UID {server:?} vs {local:?}"
    );
    assert_eq!(extra, 0, "{context}: 本地多出 UID {local:?} vs {server:?}");
    (missing, extra)
}

/// 逐条校验完整命令日志：每条命令的动词都必须落在只读白名单内，白名单外
/// 的动词（STORE/EXPUNGE/COPY/MOVE/APPEND/CREATE/DELETE/RENAME 等一切写操作）
/// 一律失败，不再依赖六动词黑名单的枚举式排除；FETCH 命令再拆到条目级逐项
/// 校验——会隐式置 \Seen 的裸 BODY[ / RFC822 / RFC822.HEADER / RFC822.TEXT
/// 混在合法条目（BODY.PEEK / RFC822.SIZE）中间也必须被拦下。
fn assert_read_only(written: &[String], context: &str) {
    const ALLOWED: &[&str] = &[
        "LOGIN", "CAPABILITY", "ID", "ENABLE", "NAMESPACE", "LIST", "LSUB",
        "EXAMINE", "STATUS", "SEARCH", "UID SEARCH", "FETCH", "UID FETCH",
        "NOOP", "LOGOUT",
    ];
    let mut disallowed: Vec<&String> = Vec::new();
    let mut non_peek_fetch: Vec<(String, Vec<String>)> = Vec::new();
    for command in written {
        let body = command.splitn(2, ' ').nth(1).unwrap_or("").trim();
        let mut words = body.split(' ');
        let first = words.next().unwrap_or("").to_uppercase();
        let verb = if first == "UID" {
            format!("UID {}", words.next().unwrap_or("").to_uppercase())
        } else {
            first
        };
        if !ALLOWED.contains(&verb.as_str()) {
            disallowed.push(command);
        }
        let violations = fetch_item_violations(command);
        if !violations.is_empty() {
            non_peek_fetch.push((command.clone(), violations));
        }
    }
    assert!(
        disallowed.is_empty() && non_peek_fetch.is_empty(),
        "{context}: 命令日志必须逐条只读且取信条目全白名单；\
         白名单外动词={disallowed:?}，会隐式置 \\Seen 的取信条目={non_peek_fetch:?}"
    );
}

/// FETCH 取信条目的逐项白名单：顶层空格切分（`[...]` 内的空格与括号原样
/// 保留），每项必须是无副作用的元数据原子或 BODY.PEEK[...]。混合条目
/// （如 `(UID BODY.PEEK[HEADER] BODY[])`）不再被合法项掩盖。
fn fetch_item_violations(command: &str) -> Vec<String> {
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some(fetch_at) = words.iter().position(|w| w.eq_ignore_ascii_case("FETCH")) else {
        return vec![];
    };
    // FETCH 之后依次是序列集与条目串；条目串剥掉外层括号再逐项切分。
    if fetch_at + 2 >= words.len() {
        return vec![];
    }
    let joined = words[fetch_at + 2..].join(" ");
    let items = joined.trim_start_matches('(').trim_end_matches(')');
    let mut depth = 0i32;
    let mut cur = String::new();
    let mut violations = Vec::new();
    for ch in items.chars() {
        match ch {
            '[' => {
                depth += 1;
                cur.push(ch);
            }
            ']' => {
                depth -= 1;
                cur.push(ch);
            }
            c if c.is_whitespace() && depth == 0 => {
                let item = cur.trim().to_uppercase();
                if !item.is_empty() && !item_allowed(&item) {
                    violations.push(item);
                }
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    let item = cur.trim().to_uppercase();
    if !item.is_empty() && !item_allowed(&item) {
        violations.push(item);
    }
    violations
}

fn item_allowed(item: &str) -> bool {
    item.starts_with("BODY.PEEK[") || ["UID", "FLAGS", "INTERNALDATE", "RFC822.SIZE", "BODYSTRUCTURE"].contains(&item)
}

/// DoD③ 实测入口：对隔离沙箱库串行跑三轮真实收取（不在常规测试里执行）。
/// 沙箱由 live3/build_sandbox.py 生成：accounts+sources 副本、规则清空、
/// 凭据库副本；生产库只读不受影响。断线注入由外层驱动经故障代理完成。
///
/// ```text
/// ANSER_LIVE_STORE=<sandbox-store> cargo test --manifest-path src-tauri/Cargo.toml \
///   --lib sync_uid_fixture::live_reconnect_three_rounds -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "live run: 需 ANSER_LIVE_STORE 指向沙箱库；由 live3rounds.py 驱动"]
fn live_reconnect_three_rounds_sandbox() {
    let root = std::env::var_os("ANSER_LIVE_STORE")
        .map(std::path::PathBuf::from)
        .expect("需要 ANSER_LIVE_STORE 指向沙箱库目录");
    let store = Store::new(root).expect("沙箱库打不开");
    crate::credentials::initialize(&store.root);
    let account = store
        .accounts()
        .expect("沙箱账号读取失败")
        .into_iter()
        .next()
        .expect("沙箱内无账号");
    let host = account.incoming_host.clone();
    let port = account.incoming_port;
    let trace_dir = std::env::var_os("ANSER_LIVE_TRACE_DIR").map(std::path::PathBuf::from);
    let rounds: u32 = std::env::var("ANSER_LIVE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    crate::imap_trace::enable();
    for round in 1..=rounds {
        if let Some(dir) = &trace_dir {
            let _ = std::env::set_var(
                "ANSER_IMAP_TRACE_LOG",
                dir.join(format!("round{round}-imap-trace.log")),
            );
        }
        crate::imap_trace::clear_ring();
        let t0 = std::time::Instant::now();
        let result = crate::network::sync_with_updates(&store, &account, || {});
        let elapsed = t0.elapsed().as_millis();
        match result {
            Ok(count) => println!("LIVE round {round}: host={host}:{port} elapsed_ms={elapsed} new={count} status=ok"),
            Err(e) => println!("LIVE round {round}: host={host}:{port} elapsed_ms={elapsed} status=err error={e}"),
        }
    }
}

/// 负向用例：证明上面的白名单真的会拦——写动词与裸 BODY[]/RFC822 任何一条
/// 混进日志都必须红，防止断言本身静默失效。
#[test]
fn read_only_whitelist_rejects_write_and_non_peek_commands() {
    let clean = vec![
        "a1 LOGIN user pass".to_string(),
        "a2 EXAMINE \"INBOX\"".to_string(),
        "a3 UID FETCH 1 (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])".to_string(),
        "a3b UID FETCH 2 (BODY.PEEK[HEADER.FIELDS (Subject From Date)])".to_string(),
    ];
    assert_read_only(&clean, "negative-clean");
    let must_reject = [
        "a4 UID STORE 1 +FLAGS (\\Seen)",
        "a5 UID FETCH 1 (UID BODY[])",
        "a5b UID FETCH 1 (UID BODY.PEEK[HEADER] BODY[])",
        "a6 UID FETCH 1 RFC822.TEXT",
        "a6b UID FETCH 1 (UID RFC822.SIZE RFC822.TEXT)",
        "a6c UID FETCH 1 (UID RFC822.HEADER BODY.PEEK[])",
        "a7 EXPUNGE",
        "a8 UID COPY 1 Archive",
        "a9 UID MOVE 1 Archive",
        "a10 APPEND INBOX {3}",
        "a11 CREATE Junk",
        "a12 SELECT \"INBOX\"",
    ];
    for bad in must_reject {
        let log = clean.iter().cloned().chain([bad.to_string()]).collect::<Vec<_>>();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_read_only(&log, "negative-bad")
        }))
        .is_err();
        assert!(caught, "白名单必须拦截：{bad}");
    }
}

/// 基线：两账号 × 两文件夹，首轮全量后本地活动 UID 集合与服务端逐文件夹全等。
#[test]
fn baseline_full_sync_matches_every_folder_uid_set() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    for (id, inbox, archive) in [
        ("uid-fixture-a", vec![5, 9, 12, 20], vec![1, 2]),
        ("uid-fixture-b", vec![7], vec![4, 8, 15]),
    ] {
        let account = fixture_account(id);
        store.save_account(&account).unwrap();
        let folders: FolderState = Arc::new(Mutex::new(vec![
            FixtureFolder::new("INBOX", 7, &inbox),
            FixtureFolder::new("Archive", 3, &archive),
        ]));
        let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
        assert_eq!(result.unwrap(), inbox.len() as u32 + archive.len() as u32);
        assert_read_only(&written, "baseline");
        let state = folders.lock().unwrap().clone();
        for folder in &state {
            let local = local_uids(&store, &account, &folder.name, folder.validity);
            assert_folder_matches(&account, folder, &local, "baseline");
        }
    }
}

/// UIDVALIDITY 变化：同一文件夹沿用相同 UID 数字也必须整体换成新命名空间，
/// 旧 validity 的来源不能算进新集合。
#[test]
fn uidvalidity_rollover_replaces_the_local_namespace() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-rollover");
    store.save_account(&account).unwrap();
    let folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    assert!(sync_account(&store, &account, &folders, &|| {}, None)
        .0
        .is_ok());
    assert_eq!(
        local_uids(&store, &account, "INBOX", 7),
        vec![1, 2, 3],
        "首轮应建立 validity 7 的本地集合"
    );

    // The server reassigns the same numbers under a new UIDVALIDITY.
    {
        let mut state = folders.lock().unwrap();
        state[0].validity = 8;
        state[0].uids = vec![1, 2, 3, 4];
    }
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", folder.validity);
    assert_folder_matches(&account, &folder, &local, "uidvalidity");
    assert!(
        local_uids(&store, &account, "INBOX", 7).is_empty(),
        "旧 validity 的 UID 不得冒充新命名空间"
    );
}

/// 服务端删除：完整扫描后消失的 UID 必须标记来源失效，但原始存档仍在。
#[test]
fn server_deletion_marks_sources_inactive_without_losing_archive() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-delete");
    store.save_account(&account).unwrap();
    let folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    assert!(sync_account(&store, &account, &folders, &|| {}, None)
        .0
        .is_ok());
    let raw = raw_for("INBOX", 2);
    let saved = store
        .snapshot(&crate::tests::query())
        .unwrap()
        .messages
        .into_iter()
        .find(|mail| mail.subject.contains("2"))
        .expect("UID 2 should be listed");
    let hash = store.message_raw(&saved).unwrap();
    assert_eq!(hash, raw);

    folders.lock().unwrap()[0].uids = vec![1, 3];
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", folder.validity);
    assert_folder_matches(&account, &folder, &local, "deletion");
    let active: bool = store
        .db()
        .unwrap()
        .query_row(
            "SELECT active FROM sources WHERE account_id=?1 AND folder='INBOX' AND remote_id='7:2'",
            [&account.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!active, "被删除的 UID 2 来源应失效");
    assert_eq!(
        crate::archive::read_raw(&store.root, &crate::archive::digest(&raw)).unwrap(),
        raw,
        "来源失效不得删除原始 MIME"
    );
}

/// 部分失败：标记回读被服务器拒绝时，本轮目录快照不完整，绝不能 reconcile
/// 掉旧来源；下一轮成功后集合才收敛到服务端。
#[test]
fn partial_failure_never_vouches_for_a_complete_reconcile() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-partial");
    store.save_account(&account).unwrap();
    let folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    assert!(sync_account(&store, &account, &folders, &|| {}, None)
        .0
        .is_ok());
    assert_eq!(local_uids(&store, &account, "INBOX", 7), vec![1, 2, 3]);

    // UID 2 was removed on the server and a new UID 4 exists, but the FLAGS
    // backfill for this round is rejected. The round must keep UID 2 active.
    {
        let mut state = folders.lock().unwrap();
        state[0].uids = vec![1, 3, 4];
        state[0].reject_flags = true;
    }
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok(), "标记回读失败只跳过该段，不应整轮失败");
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", folder.validity);
    println!(
        "[uid-reconcile] partial-incomplete account={} folder={} local={local:?}",
        account.id, folder.name
    );
    assert_eq!(
        local,
        vec![1, 2, 3, 4],
        "不完整轮次保守保留旧来源 2，并收下新来源 4"
    );

    // Retry with the server healthy: only now is the deletion of 2 applied.
    folders.lock().unwrap()[0].reject_flags = false;
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", folder.validity);
    assert_folder_matches(&account, &folder, &local, "partial-retry");
}

/// Push 中断续传：下载途中到达新邮件通知，旧目录快照不得用于 reconcile；
/// 下一轮以最新快照完成对账。覆盖"本地有、当前快照没有"的来源不被误删。
#[test]
fn push_interrupt_never_reconciles_the_stale_snapshot_then_retry_converges() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-push");
    store.save_account(&account).unwrap();
    // Pre-existing local location 7:9 that is absent from the next snapshot.
    for remote in ["7:9", "7:12"] {
        store
            .ingest(
                &account,
                "INBOX",
                remote,
                &raw_for("INBOX", remote.len() as u32),
                false,
            )
            .unwrap();
    }
    let folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[12, 13])]));
    let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
    // Every ingest calls this; the first notification lands after the newest
    // mail (13) has been saved, i.e. during the old-flags backfill.
    let fired = Mutex::new(false);
    let (result, _) = sync_account(
        &store,
        &account,
        &folders,
        &|| {
            let mut fired = fired.lock().unwrap();
            if !*fired {
                *fired = true;
                gate.notify();
            }
        },
        None,
    );
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    println!(
        "[uid-reconcile] push-interrupted account={} folder={} local={local:?}",
        account.id, folder.name
    );
    assert!(
        local.contains(&9),
        "中断轮次不得把不在旧快照里的本地来源 9 reconcile 掉"
    );
    assert!(local.contains(&13), "中断前已完整保存的新邮件 13 应保留");

    // Next round: fresh snapshot (14 arrived via push), no interruption.
    folders.lock().unwrap()[0].uids = vec![12, 13, 14];
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    assert_folder_matches(&account, &folder, &local, "push-retry");
    assert!(!local.contains(&9), "完整扫描后 9 确实不在服务器，应失效");
}

/// 单封下载失败（服务器 tagged NO）后不得发布该文件夹的"完整"目录，
/// 也不得删除已存在的来源；错误必须冒泡给调用方。
#[test]
fn rejected_body_fetch_keeps_prior_sources_and_reports_the_failure() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-reject");
    store.save_account(&account).unwrap();
    store
        .ingest(&account, "INBOX", "7:1", &raw_for("INBOX", 1), false)
        .unwrap();
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2])]));
    folders.lock().unwrap()[0].reject_fetch = Some(2);
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(
        result.is_err(),
        "单封下载被拒时本轮应报告失败，不能静默宣称成功"
    );
    assert!(
        !written
            .iter()
            .any(|c| c.contains(" STORE ") || c.contains("EXPUNGE")),
        "失败路径不得写服务器"
    );
    let local = local_uids(&store, &account, "INBOX", 7);
    println!(
        "[uid-reconcile] rejected-fetch account={} folder=INBOX local={local:?}",
        account.id
    );
    assert!(local.contains(&1), "既已确认的本地来源 1 必须保留");
    assert!(!local.contains(&2), "失败的 UID 2 不得被当作已收下");

    // The server recovers. A single-folder (INBOX) round bypasses the
    // whole-mailbox failure cooldown, so the retry fetches UID 2 immediately.
    folders.lock().unwrap()[0].reject_fetch = None;
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, Some("INBOX"));
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    assert_folder_matches(&account, &folder, &local, "rejected-retry");
}

/// 空 SEARCH + 非空 EXISTS：目录响应自相矛盾。这是最危险的"部分结果"——
/// 若把它当成完整空目录，reconcile 会一次性停用该文件夹全部来源。
#[test]
fn empty_search_with_messages_never_erases_the_folder_sources() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-empty-search");
    store.save_account(&account).unwrap();
    for uid in [1, 2, 3] {
        store
            .ingest(
                &account,
                "INBOX",
                &format!("7:{uid}"),
                &raw_for("INBOX", uid),
                false,
            )
            .unwrap();
    }
    let folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    folders.lock().unwrap()[0].search_empty = true;
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(
        result.is_err(),
        "EXISTS>0 而 SEARCH 为空时必须报告目录矛盾，不能宣称收到 0 封；result={result:?}"
    );
    assert!(
        !written
            .iter()
            .any(|c| c.contains(" STORE ") || c.contains("EXPUNGE")),
        "矛盾目录不得触发任何服务器写命令"
    );
    // The folder is quarantined, so folder_uids intentionally reports an empty
    // usable set. The invariant under test is that no stored source was
    // deactivated by the contradictory directory.
    let active: u32 = store
        .db()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sources WHERE account_id=?1 AND folder='INBOX' AND active=1",
            [&account.id],
            |row| row.get(0),
        )
        .unwrap();
    println!(
        "[uid-reconcile] empty-search account={} folder=INBOX active_sources={active} quarantined=true",
        account.id
    );
    assert_eq!(active, 3, "矛盾的空目录不得停用任何来源");
    assert!(
        !store.folder_health().unwrap().is_empty(),
        "矛盾目录应被隔离，等待下一轮完整扫描"
    );

    // A healthy SEARCH restores normal reconciliation.
    folders.lock().unwrap()[0].search_empty = false;
    let (result, _) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok());
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    assert_folder_matches(&account, &folder, &local, "empty-search-retry");
    assert!(
        store.folder_health().unwrap().is_empty(),
        "恢复正常后隔离应解除"
    );
}

/// 拉取中途 TCP 断连（真实故障形态是连接层 Connection Lost，不是 tagged NO）：
/// 同轮有限重连必须在同一轮内恢复——重建会话、补回被切断的邮件、扫完全部
/// 文件夹并收敛到服务端全集；全程只读。
#[test]
fn mid_fetch_connection_drop_recovers_within_the_same_round() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-drop");
    store.save_account(&account).unwrap();
    // Pre-existing local locations: 7:1 exists on the server, 7:9 does not.
    for remote in ["7:1", "7:9"] {
        store
            .ingest(&account, "INBOX", remote, &raw_for("INBOX", 1), false)
            .unwrap();
    }
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    folders.lock().unwrap()[0].drop_after_body = Some(2);
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(
        result.is_ok(),
        "同轮有限重连必须补齐断点并完成本轮，不得弃轮；result={result:?}"
    );
    let logins = written.iter().filter(|c| c.contains("LOGIN")).count();
    assert!(
        logins >= 2,
        "同一轮内必须出现重连建链（LOGIN ≥ 2）证明断点后重建了会话；logins={logins}"
    );
    assert_read_only(&written, "单封断连同轮重连");
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    println!(
        "[uid-reconcile] mid-drop-same-round account={} folder=INBOX local={local:?}",
        account.id
    );
    // 一轮之内收敛到服务端全集：被切断的 UID 2 补回，全集与服务器相等。
    assert_folder_matches(&account, &folder, &local, "mid-drop-same-round");
    assert!(local.contains(&1), "已确认来源 1 不得因断连被停用");
}

/// 头模式（save_locally=false）拉取中途 TCP 断连：批量邮件头路径的同一故障
/// 形态，同轮有限重连同样必须一轮收敛。
#[test]
fn mid_header_fetch_connection_drop_recovers_within_the_same_round() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let mut account = fixture_account("uid-fixture-drop-hdr");
    account.save_locally = false;
    store.save_account(&account).unwrap();
    for remote in ["7:1", "7:9"] {
        store
            .ingest(&account, "INBOX", remote, &raw_for("INBOX", 1), false)
            .unwrap();
    }
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    folders.lock().unwrap()[0].drop_after_header = Some(2);
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(
        result.is_ok(),
        "头路径同轮有限重连必须补齐断点并完成本轮；result={result:?}"
    );
    let logins = written.iter().filter(|c| c.contains("LOGIN")).count();
    assert!(
        logins >= 2,
        "同一轮内必须出现重连建链（LOGIN ≥ 2）；logins={logins}"
    );
    assert_read_only(&written, "头路径断连同轮重连");
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    assert_folder_matches(&account, &folder, &local, "mid-drop-hdr-same-round");
}

/// 前一个文件夹已落库 N 封，后一个文件夹在断连后重连的末次扫描新增 0：
/// 整轮返回值必须是 N（不得被末次尝试的 0 覆盖）；生产日志行也必须写出
/// 「本轮新增 N、累计 N」，重试过程中不得再出现「本轮提前结束，下一轮重连继续」。
#[test]
fn same_round_reconnect_preserves_earlier_folder_new_count() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-count");
    store.save_account(&account).unwrap();
    // INBOX 有 3 封：1 已本地存在；2、3 是前一个文件夹本轮真正新增并落库的 N=2。
    store
        .ingest(&account, "INBOX", "7:1", &raw_for("INBOX", 1), false)
        .unwrap();
    // Archive 的 10 本地已有；断连发生在重连前对它缓存的 FLAGS 回读上，
    // 不是新邮件下载，所以重连末次扫描新增 0。
    store
        .ingest(&account, "Archive", "7:10", &raw_for("Archive", 10), false)
        .unwrap();
    let folders: FolderState = Arc::new(Mutex::new(vec![
        FixtureFolder::new("INBOX", 7, &[1, 2, 3]),
        FixtureFolder::new("Archive", 7, &[10]),
    ]));
    {
        let mut guard = folders.lock().unwrap();
        guard[1].drop_after_flags = Some(10);
    }
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    let added = result.expect("后夹断连应经同轮重连恢复，整轮不得报错");
    let logins = written.iter().filter(|c| c.contains("LOGIN")).count();
    assert!(
        logins >= 2,
        "必须在同一轮内重连（LOGIN ≥ 2）；logins={logins}"
    );
    assert_eq!(
        added, 2,
        "前一个文件夹已落库的 2 封不得被末次扫描的 0 覆盖；added={added}"
    );
    let local_inbox = local_uids(&store, &account, "INBOX", 7);
    assert!(
        local_inbox.contains(&2) && local_inbox.contains(&3),
        "前夹新增的 UID 2、3 必须真实落库；local={local_inbox:?}"
    );
    let local_archive = local_uids(&store, &account, "Archive", 7);
    assert!(
        local_archive.contains(&10),
        "后夹原有 UID 10 必须保留；local={local_archive:?}"
    );
    // 走生产同一日志函数：本轮新增 N、累计 N（同步轮次 1）。
    let mut total = 0;
    crate::log_sync_round(&store, 1, added, &mut total);
    let db = store.db().unwrap();
    let logged: String = db
        .query_row(
            "SELECT message FROM logs WHERE message LIKE '全部文件夹第 1 轮%' ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        logged, "全部文件夹第 1 轮：新增 2 封，累计 2 封",
        "日志必须同时写本轮新增 N、累计 N；logged={logged}"
    );
    let premature: String = db
        .query_row(
            "SELECT message FROM logs WHERE message LIKE '%本轮提前结束%' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap_or_default();
    assert!(
        premature.is_empty(),
        "重试中不得再写「本轮提前结束，下一轮重连继续」；logged={premature}"
    );
    assert_read_only(&written, "同轮重连保留前夹新增计数");
}

/// 断连故障持续存在（persist_fault）：同轮重连额度（3 次）用尽后必须显式
/// 报「本轮收取未完成」，已确认来源保留、被切断的邮件不虚报、全程只读。
#[test]
fn exhausted_same_round_reconnect_reports_incomplete() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-fixture-drop-storm");
    store.save_account(&account).unwrap();
    for remote in ["7:1", "7:9"] {
        store
            .ingest(&account, "INBOX", remote, &raw_for("INBOX", 1), false)
            .unwrap();
    }
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    {
        let mut guard = folders.lock().unwrap();
        guard[0].drop_after_body = Some(2);
        guard[0].persist_fault = true;
    }
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    let err = result
        .as_ref()
        .expect_err("持续断连时不得静默宣称本轮完成");
    assert!(
        err.contains("本轮收取未完成"),
        "重连额度用尽必须明确报未完成；err={err}"
    );
    assert!(
        err.contains("同轮重连额度用尽"),
        "未完成报告必须说明额度用尽；err={err}"
    );
    let logins = written.iter().filter(|c| c.contains("LOGIN")).count();
    assert_eq!(
        logins, 4,
        "初始会话 + 3 次同轮重连，第 4 次尝试失败后报未完成；logins={logins}"
    );
    assert_read_only(&written, "重连用尽轮");
    let local = local_uids(&store, &account, "INBOX", 7);
    println!(
        "[uid-reconcile] reconnect-exhausted account={} local={local:?}",
        account.id
    );
    assert!(local.contains(&1), "已确认来源 1 不得因断连被停用");
    assert!(
        local.contains(&9),
        "中断轮快照不完整，不得把不在快照里的本地来源 9 对账掉"
    );
    assert!(
        !local.contains(&2),
        "UID 2 的 tagged 响应始终被切断，不得虚报已收 2；local={local:?}"
    );

    // 服务器恢复：故障清除后，下一轮正常收敛到服务端全集。
    folders.lock().unwrap()[0].persist_fault = false;
    folders.lock().unwrap()[0].drop_after_body = None;
    let (result, written) = sync_account(&store, &account, &folders, &|| {}, None);
    assert!(result.is_ok(), "恢复轮应正常收敛；result={result:?}");
    assert_read_only(&written, "恢复轮");
    let folder = folders.lock().unwrap()[0].clone();
    let local = local_uids(&store, &account, "INBOX", 7);
    assert_folder_matches(&account, &folder, &local, "reconnect-exhausted-retry");
}

/// 脱敏协议 trace 的场景验证：流层只留 EOF / I/O 错误 / 本地 Drop；
/// 协议边界记录断连前最后发出的命令（取证要的「最后一条命令」）。
/// BYE 的解析行为由 imap_trace 单元测试锁定（正文 BYE 不误报、完整响应不漏）。
#[test]
fn imap_trace_distinguishes_bye_eof_and_client_drop() {
    let _trace_guard = crate::imap_trace::test_lock();
    // ① 客户端主动关闭：正常同步完成后直接 drop，无 EOF。
    let (events, structured) = trace_scenario(None);
    assert!(
        events.iter().any(|e| e.contains("close client-drop")),
        "正常完成后的 drop 必须记为 client-drop；events={events:?}"
    );
    assert!(
        structured.iter().any(|e| e.kind == "close" && e.detail == "client-drop" && e.conn > 0),
        "client-drop 必须携带实际连接编号；structured={structured:?}"
    );
    assert!(
        !events.iter().any(|e| e.contains("read-eof")),
        "正常完成的连接不应出现 EOF；events={events:?}"
    );

    // ② 中途 EOF：BODY 发出后连接被切断——流层记 EOF，协议边界记下
    //    断开前最后发出的命令（UID FETCH），且不得误记 client-drop。
    let (events, structured) = trace_scenario(Some(1));
    assert!(
        events.iter().any(|e| e.contains("read-eof")),
        "服务端切断必须记为 EOF；events={events:?}"
    );
    assert!(
        events.iter().any(|e| e.contains("cmd UID FETCH")),
        "断开前最后发出的 UID FETCH 必须可见；events={events:?}"
    );
    let last_fetch = structured
        .iter()
        .rev()
        .find(|e| e.kind == "cmd" && e.detail == "UID FETCH")
        .expect("存在 UID FETCH 命令事件");
    let eof = structured.iter().find(|e| e.kind == "read-eof").expect("存在 EOF 事件");
    assert_eq!(last_fetch.conn, eof.conn, "命令与流 EOF 必须归同一真实 Session ID：{structured:?}");
    assert!(last_fetch.conn > 0, "trace session ID 不得为 0：{structured:?}");
    assert!(
        !events.iter().any(|e| e.contains("close client-drop")),
        "EOF 关闭的连接不得记成 client-drop；events={events:?}"
    );
    // 流里的 `* BYE` 字节不是库确认的状态：流层不猜，事件不得出现 resp BYE。
    assert!(
        !events.iter().any(|e| e.contains("resp BYE")),
        "流层字节不得被猜成服务端状态；events={events:?}"
    );
    // 端到端脱敏：夹具正文带 marker（见 raw_for），流经读写后事件不得出现。
    let joined = events.join("\n");
    assert!(
        !joined.contains("ANSER_SECRET_MARKER"),
        "trace 事件不得透传任意字节片段；events={joined}"
    );
}

fn trace_scenario(drop_after_body: Option<u32>) -> (Vec<String>, Vec<crate::imap_trace::TraceEvent>) {
    crate::imap_trace::enable();
    crate::imap_trace::clear_ring();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let account = fixture_account("uid-trace-scenario");
    store.save_account(&account).unwrap();
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 7, &[1, 2, 3])]));
    folders.lock().unwrap()[0].drop_after_body = drop_after_body;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let server_folders = folders.clone();
    let server_commands = commands.clone();
    let trace_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_stop = trace_stop.clone();
    let server = std::thread::spawn(move || {
        serve(listener, server_folders, server_commands, server_stop)
    });
    let socket = TcpStream::connect(address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut session = {
        let traced = crate::imap_trace::TracedStream::new(socket);
        let trace_id = traced.conn_id();
        let mut client = imap::Client::new(traced);
        let mut session = client
            .login("fixture", "fixture-only")
            .map_err(|(error, _)| error)
            .unwrap();
        session.set_trace_id(trace_id);
        session
    };
    let result = crate::network::sync_imap_scope(&store, &account, &mut session, &|| {}, None);
    drop(session);
    drop(result);
    trace_stop.store(true, std::sync::atomic::Ordering::Relaxed);
    server.join().ok();
    let events = crate::imap_trace::ring_events();
    let structured = crate::imap_trace::ring_structured();
    drop(store);
    drop(temp);
    // 端到端脱敏：夹具正文带 ANSER_SECRET_MARKER，流经真实读写后事件里不得出现。
    let joined = events.join("\n");
    assert!(
        !joined.contains("ANSER_SECRET_MARKER"),
        "trace 事件不得透传任意字节片段（marker 出现了）；events={joined}"
    );
    (events, structured)
}

/// §3 最小可复现与全夹验收（R08 / R12）：
/// - 账号 A：INBOX 预先对齐，Archive 远端比本地多 1 封（UID 11）；
/// - 账号 B：同名夹 INBOX / Archive，独立 UID 空间，Archive 远端多 1 封（UID 202）；
/// - 账号 C：已停用（enabled=false），不得被扫描或计入。
/// 先证明仅扫 INBOX 路径（sync_mail/sync_inboxes 语义）不会补齐 Archive；
/// 再经由统一全夹入口 run_sync_all_loop 验证：非 INBOX 缺件补齐、停用账号跳过、
/// 再次触发幂等 0 新增、中途取消不报成功、重连耗尽明确报未完成并保留已收。
#[test]
fn topbar_full_folder_sync_recovers_non_inbox_and_handles_cancel_and_incomplete() {
    crate::network::clear_sync_cancel();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();

    let mut acc_a = fixture_account("sync-all-a");
    acc_a.enabled = true;
    let mut acc_b = fixture_account("sync-all-b");
    acc_b.enabled = true;
    let mut acc_c = fixture_account("sync-all-disabled");
    acc_c.enabled = false;
    store.save_account(&acc_a).unwrap();
    store.save_account(&acc_b).unwrap();
    store.save_account(&acc_c).unwrap();

    // 预置本地：两启用账号 INBOX 已对齐，Archive 各缺 1 封。
    store
        .ingest(&acc_a, "INBOX", "7:1", &raw_for("INBOX", 1), false)
        .unwrap();
    store
        .ingest(&acc_a, "Archive", "7:10", &raw_for("Archive", 10), false)
        .unwrap();
    store
        .ingest(&acc_b, "INBOX", "9:101", &raw_for("INBOX", 101), false)
        .unwrap();
    store
        .ingest(&acc_b, "Archive", "9:201", &raw_for("Archive", 201), false)
        .unwrap();

    let folders_a: FolderState = Arc::new(Mutex::new(vec![
        FixtureFolder::new("INBOX", 7, &[1]),
        FixtureFolder::new("Archive", 7, &[10, 11]),
    ]));
    let folders_b: FolderState = Arc::new(Mutex::new(vec![
        FixtureFolder::new("INBOX", 9, &[101]),
        FixtureFolder::new("Archive", 9, &[201, 202]),
    ]));
    let folders_c: FolderState = Arc::new(Mutex::new(vec![
        FixtureFolder::new("INBOX", 11, &[301]),
        FixtureFolder::new("Archive", 11, &[302]),
    ]));

    // 1) 对照：旧路径仅扫 INBOX（sync_mail 语义）→ Archive 完全不会被 EXAMINE，缺件仍在。
    let (res_a_inbox, cmds_a_inbox) =
        sync_account(&store, &acc_a, &folders_a, &|| {}, Some("INBOX"));
    assert_eq!(res_a_inbox.unwrap(), 0);
    assert!(
        !cmds_a_inbox.iter().any(|c| c.contains("EXAMINE") && c.contains("Archive")),
        "INBOX 路径不得扫描 Archive；cmds={cmds_a_inbox:?}"
    );
    assert_eq!(local_uids(&store, &acc_a, "Archive", 7), vec![10]);

    // 2) 新路径：统一全夹入口 run_sync_all_loop（sync_all_folders / sync_all 共用核心）。
    let visited_accounts = Arc::new(Mutex::new(Vec::<String>::new()));
    let visited_cmds = Arc::new(Mutex::new(Vec::<String>::new()));
    let outcome = crate::run_sync_all_loop(&store, 10, |account| {
        visited_accounts.lock().unwrap().push(account.id.clone());
        let state = if account.id == acc_a.id {
            &folders_a
        } else if account.id == acc_b.id {
            &folders_b
        } else {
            &folders_c
        };
        let (res, cmds) = sync_account(&store, &account, state, &|| {}, None);
        assert_read_only(&cmds, "topbar-full-folder-sync");
        visited_cmds.lock().unwrap().extend(cmds);
        match res {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e)),
        }
    });

    assert_eq!(outcome.status, "completed", "全夹补齐应收敛完成：{outcome:?}");
    assert_eq!(outcome.added, 2, "账号 A/B 的 Archive 各补 1 封，共 2 封");
    assert!(outcome.errors.is_empty());
    assert!(
        !outcome.totals_pending,
        "全部启用账号的可选夹已扫齐，统计不应再待更新"
    );
    assert!(
        !visited_accounts
            .lock()
            .unwrap()
            .iter()
            .any(|id| id == &acc_c.id),
        "停用账号不得进入全夹扫描"
    );
    for (acc, fstate) in [(&acc_a, &folders_a), (&acc_b, &folders_b)] {
        for folder in fstate.lock().unwrap().iter() {
            let local = local_uids(&store, acc, &folder.name, folder.validity);
            assert_folder_matches(acc, folder, &local, "full-folder-sync");
        }
    }

    // 3) 同一批再点一次：幂等，不重复新增，稳定完成。
    let second = crate::run_sync_all_loop(&store, 10, |account| {
        let state = if account.id == acc_a.id {
            &folders_a
        } else {
            &folders_b
        };
        let (res, cmds) = sync_account(&store, &account, state, &|| {}, None);
        assert_read_only(&cmds, "topbar-full-folder-sync-repeat");
        match res {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e)),
        }
    });
    assert_eq!(second.status, "completed");
    assert_eq!(second.added, 0);
    assert_eq!(second.rounds, 1);

    // 4) 中途取消：不得报 completed，已收邮件保留。
    folders_a.lock().unwrap()[1].uids.push(12);
    folders_b.lock().unwrap()[1].uids.push(203);
    let cancelled = crate::run_sync_all_loop(&store, 10, |account| {
        let state = if account.id == acc_a.id {
            &folders_a
        } else {
            &folders_b
        };
        let (res, _) = sync_account(&store, &account, state, &|| {}, None);
        // 账号 A 收完后立即触发用户取消，账号 B 不应继续且结果必须为 cancelled。
        if account.id == acc_a.id {
            crate::network::request_sync_cancel();
        }
        match res {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e)),
        }
    });
    crate::network::clear_sync_cancel();
    assert_eq!(
        cancelled.status, "cancelled",
        "中途取消绝不得报 completed：{cancelled:?}"
    );
    assert_eq!(cancelled.added, 1, "取消前已收的 1 封必须保留计入");
    assert!(local_uids(&store, &acc_a, "Archive", 7).contains(&12));
    assert!(!local_uids(&store, &acc_b, "Archive", 9).contains(&203));

    // 5) 持续断连耗尽同轮重连额度：必须明确报 incomplete，已收来源不丢。
    {
        let mut guard = folders_b.lock().unwrap();
        guard[1].drop_after_body = Some(203);
        guard[1].persist_fault = true;
    }
    let incomplete = crate::run_sync_all_loop(&store, 10, |account| {
        let state = if account.id == acc_a.id {
            &folders_a
        } else {
            &folders_b
        };
        let (res, cmds) = sync_account(&store, &account, state, &|| {}, None);
        assert_read_only(&cmds, "topbar-full-folder-sync-incomplete");
        match res {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e)),
        }
    });
    assert_eq!(
        incomplete.status, "incomplete",
        "重连额度用尽不得报 completed：{incomplete:?}"
    );
    assert!(
        incomplete
            .errors
            .iter()
            .any(|e| e.contains("本轮收取未完成")),
        "错误摘要须说明本轮收取未完成：{:?}",
        incomplete.errors
    );
    assert!(
        local_uids(&store, &acc_b, "Archive", 9).contains(&202),
        "此前已收来源必须保留"
    );
}

#[test]
fn sync_batch_and_zero_write_fast_path_perf_verify() {
    // 1) UID 区间压缩：单封保持原样，180,000 连续 UID 压缩为 36 条短命令。
    assert_eq!(crate::network::format_uid_ranges(&[12]), "12");
    assert_eq!(crate::network::format_uid_ranges(&[10, 12]), "10,12");
    assert_eq!(
        crate::network::format_uid_ranges(&[15, 13, 14, 10, 11]),
        "10:11,13:15"
    );
    let big_uids: Vec<u32> = (1..=180_000).collect();
    let chunks = crate::network::pack_uid_chunks(&big_uids, 10_000, 1500);
    assert_eq!(chunks.len(), 18, "180k UID 应压为 18 批而非 360 批");
    assert_eq!(chunks[0].0, "1:10000");
    assert_eq!(chunks[17].0, "170001:180000");

    // 2) 50 封完整正文批量收取：最多 4 次 BODY.PEEK[] 往返（原实现需 50 次），零漏零多。
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into()).unwrap();
    let mut acc = crate::tests::account();
    acc.save_locally = true;
    store.save_account(&acc).unwrap();
    let uids: Vec<u32> = (1..=50).collect();
    let folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 77, &uids)]));

    let t_first = std::time::Instant::now();
    let (res1, cmds1) = sync_account(&store, &acc, &folders, &|| {}, None);
    let first_ms = t_first.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(res1.unwrap(), 50);
    assert_read_only(&cmds1, "batch-full-first");
    let body_fetches = cmds1
        .iter()
        .filter(|c| c.contains("UID FETCH") && c.contains("BODY.PEEK[]"))
        .count();
    assert!(
        body_fetches <= 8,
        "50 封完整正文应走批量 FETCH（≤8 次往返），实测 {body_fetches} 次：{cmds1:?}"
    );
    let got1 = local_uids(&store, &acc, "INBOX", 77);
    assert_eq!(got1.len(), 50);

    // 3) 重复同步（0 新增、0 标记变更）：FLAGS 回读压成 1 条 `1:50` 命令，零写事务快速完成。
    let t_repeat = std::time::Instant::now();
    let (res2, cmds2) = sync_account(&store, &acc, &folders, &|| {}, None);
    let repeat_ms = t_repeat.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(res2.unwrap(), 0);
    assert_read_only(&cmds2, "batch-full-repeat");
    let flag_cmds: Vec<&String> = cmds2
        .iter()
        .filter(|c| c.contains("(UID FLAGS)"))
        .collect();
    assert_eq!(
        flag_cmds.len(),
        1,
        "50 封旧邮件 FLAGS 回读应压缩为 1 条区间命令：{flag_cmds:?}"
    );
    assert!(
        flag_cmds[0].contains("1:50"),
        "FLAGS 命令应包含压缩区间 1:50：{flag_cmds:?}"
    );

    // 4) DB 零写快路径基准与语义校验：reconcile_folder / merge_remote_flags / unknown_dates / cached_flag_uids
    let remote_ids: Vec<String> = (1..=50).map(|u| format!("77:{u}")).collect();
    let same_flags: Vec<(String, bool, bool)> =
        remote_ids.iter().map(|r| (r.clone(), false, false)).collect();
    let t_flags_noop = std::time::Instant::now();
    assert_eq!(
        store.merge_remote_flags(&acc, "INBOX", &same_flags).unwrap(),
        0
    );
    let flags_noop_ms = t_flags_noop.elapsed().as_secs_f64() * 1000.0;

    let mut changed_flags = same_flags;
    changed_flags[0].1 = true;
    changed_flags[1].2 = true;
    changed_flags[2].1 = true;
    changed_flags[2].2 = true;
    assert_eq!(
        store
            .merge_remote_flags(&acc, "INBOX", &changed_flags)
            .unwrap(),
        3,
        "仅变更的 3 封必须精确落库"
    );
    let t_reconcile_noop = std::time::Instant::now();
    store.reconcile_folder(&acc.id, "INBOX", &remote_ids).unwrap();
    let reconcile_noop_ms = t_reconcile_noop.elapsed().as_secs_f64() * 1000.0;
    assert!(store.unknown_dates(&acc.id, "INBOX").unwrap().is_empty());
    assert_eq!(store.cached_flag_uids(&acc, "INBOX", 77).unwrap().len(), 50);

    eprintln!(
        "[sync-perf] 50-full-batch={first_ms:.2}ms (body_rtts={body_fetches}) repeat-noop={repeat_ms:.2}ms flags_noop={flags_noop_ms:.2}ms reconcile_noop={reconcile_noop_ms:.2}ms"
    );
}

fn sync_account_parallel(
    store: &Store,
    account: &Account,
    folders: &FolderState,
    updated: &impl Fn(),
    only: Option<&str>,
    allow_workers: bool,
) -> (crate::models::Result<u32>, Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_folders = folders.clone();
    let server_commands = commands.clone();
    let server_stop = stop.clone();
    let server = std::thread::spawn(move || {
        serve(listener, server_folders, server_commands, server_stop)
    });
    let connect_session = move |attempts: u32| -> crate::models::Result<imap::Session<TcpStream>> {
        let mut last = String::from("未知错误");
        for _ in 0..=attempts {
            match TcpStream::connect(address) {
                Ok(socket) => {
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    socket
                        .set_write_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let client = imap::Client::new(socket);
                    return client
                        .login("fixture", "fixture-only")
                        .map_err(|(error, _)| error.to_string());
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(last)
    };
    let mut session = connect_session(10).unwrap();
    let mut reconnect = || connect_session(10);
    let worker_factory =
        |_ctrl: &Arc<crate::idle::ConnectionControl>| -> crate::models::Result<imap::Session<TcpStream>> {
            if !allow_workers {
                return Err("NO Too many concurrent connections".into());
            }
            connect_session(5)
        };
    let result = crate::network::sync_with_same_round_reconnect_parallel(
        store,
        account,
        &mut session,
        updated,
        only,
        None,
        &mut reconnect,
        Some(&worker_factory),
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(session);
    let _ = server.join();
    let written = commands.lock().unwrap().clone();
    (result, written)
}

#[test]
fn parallel_multi_connection_full_and_header_sync_verify() {
    // 1) 完整正文夹：120 封经多连接并行流水线同步（零漏零多、严格只读、真实多连接并发）。
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into()).unwrap();
    let mut acc = fixture_account("parallel-full");
    acc.save_locally = true;
    store.save_account(&acc).unwrap();
    let full_uids: Vec<u32> = (1..=120).collect();
    let full_folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 88, &full_uids)]));
    let t_full = std::time::Instant::now();
    let (res_full, cmds_full) = sync_account_parallel(&store, &acc, &full_folders, &|| {}, None, true);
    let full_ms = t_full.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(res_full.unwrap(), 120);
    assert_read_only(&cmds_full, "parallel-full");
    let full_logins = cmds_full.iter().filter(|c| c.contains("LOGIN")).count();
    assert!(
        full_logins >= 3,
        "120 封完整正文应启动多条并发工作连接（实际 LOGIN={full_logins}）"
    );
    assert_folder_matches(
        &acc,
        &full_folders.lock().unwrap()[0],
        &local_uids(&store, &acc, "INBOX", 88),
        "parallel-full",
    );

    // 2) 头部归档夹：320 封经多连接并行同步，最新 250 封带正文预览，更早 70 封走纯 HEADER.FIELDS
    //    跳过 BODY.PEEK[TEXT]，且不得写进 preview_backoff（保留按需补全能力）。
    let mut header_acc = fixture_account("parallel-header");
    header_acc.save_locally = false;
    store.save_account(&header_acc).unwrap();
    let header_uids: Vec<u32> = (1..=320).collect();
    let header_folders: FolderState = Arc::new(Mutex::new(vec![FixtureFolder::new(
        "Archive",
        99,
        &header_uids,
    )]));
    let t_hdr = std::time::Instant::now();
    let (res_hdr, cmds_hdr) =
        sync_account_parallel(&store, &header_acc, &header_folders, &|| {}, None, true);
    let hdr_ms = t_hdr.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(res_hdr.unwrap(), 320);
    assert_read_only(&cmds_hdr, "parallel-header");
    let hdr_logins = cmds_hdr.iter().filter(|c| c.contains("LOGIN")).count();
    assert!(
        hdr_logins >= 3,
        "320 封头部夹应启动多条并发工作连接（实际 LOGIN={hdr_logins}）"
    );
    let with_text_cmds = cmds_hdr
        .iter()
        .filter(|c| c.contains("HEADER.FIELDS") && c.contains("BODY.PEEK[TEXT]"))
        .count();
    let header_only_cmds = cmds_hdr
        .iter()
        .filter(|c| c.contains("HEADER.FIELDS") && !c.contains("BODY.PEEK[TEXT]"))
        .count();
    assert!(
        with_text_cmds >= 1 && header_only_cmds >= 1,
        "前 250 封应带预览、更早 70 封应走纯 HEADER.FIELDS（with_text={with_text_cmds}, header_only={header_only_cmds}）"
    );
    assert_folder_matches(
        &header_acc,
        &header_folders.lock().unwrap()[0],
        &local_uids(&store, &header_acc, "Archive", 99),
        "parallel-header",
    );

    // 3) 自适应降级：服务端拒绝全部额外并发连接时，自动无缝回退主连接完成 100% 同步。
    let mut fallback_acc = fixture_account("parallel-fallback");
    fallback_acc.save_locally = true;
    store.save_account(&fallback_acc).unwrap();
    let fb_uids: Vec<u32> = (1..=30).collect();
    let fb_folders: FolderState =
        Arc::new(Mutex::new(vec![FixtureFolder::new("INBOX", 66, &fb_uids)]));
    let (res_fb, cmds_fb) =
        sync_account_parallel(&store, &fallback_acc, &fb_folders, &|| {}, None, false);
    assert_eq!(res_fb.unwrap(), 30);
    assert_read_only(&cmds_fb, "parallel-fallback");
    assert_folder_matches(
        &fallback_acc,
        &fb_folders.lock().unwrap()[0],
        &local_uids(&store, &fallback_acc, "INBOX", 66),
        "parallel-fallback",
    );

    // 4) 验证同步活跃期间（sweep_active=true，不触发全库 materialize_graph）新入库邮件
    //    在「按对话」模式下立刻可见（不会像旧版那样一直卡在旧日期直到全夹同步结束）。
    crate::network::set_sweep_active(true);
    let mut live_query = crate::tests::query();
    live_query.account_id = acc.id.clone();
    live_query.limit = 50;
    live_query.exclude_sent = false;
    live_query.list_mode = crate::models::ListMode::Conversations;
    let page = store
        .mail_page(&crate::paging::PageRequest {
            query: live_query,
            cursor: String::new(),
            date_from: String::new(),
            date_before: String::new(),
        })
        .unwrap();
    crate::network::set_sweep_active(false);
    assert!(
        page.snapshot.messages.len() >= 50,
        "sweep_active 期间按对话列表应立刻可见新入库邮件，实测 {} 封",
        page.snapshot.messages.len()
    );

    eprintln!(
        "[parallel-sync-perf] 120-full={full_ms:.2}ms (conns={full_logins}) 320-header={hdr_ms:.2}ms (conns={hdr_logins} preview_batches={with_text_cmds} header_only_batches={header_only_cmds})"
    );
}

#[test]
fn persistent_reader_session_reuses_examined_folder_and_skips_repeat_examine() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let folders: FolderState = Arc::new(Mutex::new(vec![
        FixtureFolder::new("INBOX", 42, &[1, 2, 3]),
        FixtureFolder::new("Archive", 77, &[10]),
    ]));
    let server_folders = folders.clone();
    let server_commands = commands.clone();
    let server_stop = stop.clone();
    let server = std::thread::spawn(move || {
        serve(listener, server_folders, server_commands, server_stop)
    });
    let socket = TcpStream::connect(address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let client = imap::Client::new(socket);
    let mut session = client.login("fixture", "fixture-only").unwrap();
    let mut examined_folder: Option<String> = None;
    let mut examined_validity: Option<u32> = None;

    let raw1 = crate::network::fetch_remote_uid_with_session(
        &mut session,
        &mut examined_folder,
        &mut examined_validity,
        "INBOX",
        "42:1",
    )
    .unwrap();
    let raw2 = crate::network::fetch_remote_uid_with_session(
        &mut session,
        &mut examined_folder,
        &mut examined_validity,
        "INBOX",
        "42:2",
    )
    .unwrap();
    let raw3 = crate::network::fetch_remote_uid_with_session(
        &mut session,
        &mut examined_folder,
        &mut examined_validity,
        "INBOX",
        "42:3",
    )
    .unwrap();
    let raw_arch = crate::network::fetch_remote_uid_with_session(
        &mut session,
        &mut examined_folder,
        &mut examined_validity,
        "Archive",
        "77:10",
    )
    .unwrap();

    assert!(!raw1.is_empty() && !raw2.is_empty() && !raw3.is_empty() && !raw_arch.is_empty());
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(session);
    let _ = server.join();

    let cmds = commands.lock().unwrap().clone();
    let inbox_examines = cmds
        .iter()
        .filter(|c| c.contains("EXAMINE \"INBOX\""))
        .count();
    let archive_examines = cmds
        .iter()
        .filter(|c| c.contains("EXAMINE \"Archive\""))
        .count();
    let logins = cmds.iter().filter(|c| c.contains("LOGIN")).count();
    let fetches = cmds.iter().filter(|c| c.contains("UID FETCH")).count();
    assert_eq!(logins, 1, "常驻阅读会话应只 LOGIN 1 次：{cmds:?}");
    assert_eq!(
        inbox_examines, 1,
        "同文件夹连续读 3 封在线邮件应只 EXAMINE 1 次：{cmds:?}"
    );
    assert_eq!(
        archive_examines, 1,
        "切换文件夹时自动 EXAMINE 新文件夹 1 次：{cmds:?}"
    );
    assert_eq!(fetches, 4, "4 封邮件共发 4 次 UID FETCH：{cmds:?}");
}
