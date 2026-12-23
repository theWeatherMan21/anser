//! 合成邮件夹具：验证列表预览生成、字符集解码与失败退避。
//!
//! 一条命令复跑（--nocapture 会打印每封邮件的请求次数、落库预览与退避状态）：
//!
//! ```text
//! cargo test --manifest-path src-tauri/Cargo.toml --lib preview_fixture -- --nocapture --test-threads=1
//! ```
//!
//! 全部只读写临时目录里的隔离库；不发真实邮件、不碰生产库、不启动或操作用户
//! App。输出只含夹具账号 id、文件夹名、UID 与计数，不含业务邮件或凭据。
use crate::models::Account;
use crate::store::Store;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

// ---------------------------------------------------------------------------
// 合成 IMAP 服务器：只实现收信/预览用到的子集，按命令形状应答。
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct FixtureMail {
    uid: u32,
    /// 完整邮件头（每行以 CRLF 结尾，最后再补一个空行）。
    header: String,
    /// `BODY[TEXT]` 返回的原始正文字节；multipart 时包含分段头与边界。
    body: Vec<u8>,
    /// 应答里不返回 BODY[TEXT] 属性（模拟批答丢 UID/属性的情况）。
    omit_text: bool,
    /// 对 BODY[TEXT] 回 tagged NO（模拟传输/协议错误）。
    reject_text: bool,
}

#[derive(Default)]
struct FixtureState {
    folder: String,
    validity: u32,
    mails: Vec<FixtureMail>,
    commands: Vec<String>,
    /// EXAMINE 处理完后通知测试线程：此时同步已经持有文件夹闸门。
    examined: Option<std::sync::mpsc::Sender<()>>,
}

fn fixture_state(mails: Vec<FixtureMail>) -> Arc<Mutex<FixtureState>> {
    Arc::new(Mutex::new(FixtureState {
        folder: "INBOX".into(),
        validity: 7,
        mails,
        commands: Vec::new(),
        examined: None,
    }))
}

fn header_block(content_type: &str, uid: u32) -> String {
    format!(
        "From: Fixture Sender <fixture@example.com>\r\nTo: fixture@example.com\r\nSubject: Preview fixture {uid}\r\nDate: Fri, 9 Oct 2026 01:00:00 +0000\r\nMessage-ID: <preview-{uid}@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: {content_type}\r\n\r\n"
    )
}

fn text_mail(uid: u32, content_type: &str, body: &[u8]) -> FixtureMail {
    FixtureMail {
        uid,
        header: header_block(content_type, uid),
        body: body.to_vec(),
        omit_text: false,
        reject_text: false,
    }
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

fn requested_fields(items: &str) -> Vec<String> {
    let upper = items.to_uppercase();
    let Some(start) = upper.find("HEADER.FIELDS") else {
        return Vec::new();
    };
    let after = &items[start..];
    let Some(open) = after.find('(') else {
        return Vec::new();
    };
    let Some(close) = after[open..].find(')') else {
        return Vec::new();
    };
    after[open + 1..open + close]
        .split_whitespace()
        .map(|field| field.trim_matches('"').to_uppercase())
        .collect()
}

fn selected_header(mail: &FixtureMail, fields: &[String]) -> Vec<u8> {
    let mut out = String::new();
    for line in mail.header.split("\r\n") {
        let Some((name, _)) = line.split_once(':') else {
            continue;
        };
        if fields
            .iter()
            .any(|field| field.eq_ignore_ascii_case(name.trim()))
        {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str("\r\n");
    out.into_bytes()
}

fn serve(listener: TcpListener, state: Arc<Mutex<FixtureState>>) {
    let Ok((socket, _)) = listener.accept() else {
        return;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(5)));
    let mut peer = BufReader::new(socket);
    if peer
        .get_mut()
        .write_all(b"* OK Anser preview fixture IMAP4rev1\r\n")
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
        state.lock().unwrap().commands.push(command.clone());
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
            let folder = state.lock().unwrap().folder.clone();
            out.extend_from_slice(
                format!("* LIST () \"/\" \"{folder}\"\r\n{tag} OK Listed\r\n").as_bytes(),
            );
        } else if upper.starts_with("EXAMINE") || upper.starts_with("SELECT") {
            let name = rest
                .splitn(2, ' ')
                .nth(1)
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string();
            let found = {
                let state = state.lock().unwrap();
                (state.folder == name)
                    .then(|| (state.validity, state.mails.len(), state.examined.clone()))
            };
            match found {
                Some((validity, exists, signal)) => {
                    examined = Some(name);
                    out.extend_from_slice(
                        format!(
                            "* {exists} EXISTS\r\n* OK [UIDVALIDITY {validity}] Valid\r\n{tag} OK [READ-ONLY] Opened\r\n"
                        )
                        .as_bytes(),
                    );
                    if let Some(signal) = signal {
                        let _ = signal.send(());
                    }
                }
                None => out.extend_from_slice(format!("{tag} NO No such mailbox\r\n").as_bytes()),
            }
        } else if upper.starts_with("UID SEARCH") {
            let found = examined.as_deref().and_then(|name| {
                let state = state.lock().unwrap();
                (state.folder == name).then(|| {
                    state
                        .mails
                        .iter()
                        .map(|mail| mail.uid.to_string())
                        .collect::<Vec<_>>()
                })
            });
            match found {
                Some(ids) => {
                    let list = ids.join(" ");
                    out.extend_from_slice(
                        format!("* SEARCH {list}\r\n{tag} OK Searched\r\n").as_bytes(),
                    );
                }
                None => out.extend_from_slice(format!("{tag} NO Not selected\r\n").as_bytes()),
            }
        } else if upper.starts_with("UID FETCH") {
            let found = examined.as_deref().and_then(|name| {
                let state = state.lock().unwrap();
                (state.folder == name).then(|| state.mails.clone())
            });
            let Some(mails) = found else {
                out.extend_from_slice(format!("{tag} NO Not selected\r\n").as_bytes());
                if peer.get_mut().write_all(&out).is_err() {
                    return;
                }
                continue;
            };
            let after = rest
                .strip_prefix("UID FETCH ")
                .or_else(|| rest.strip_prefix("uid fetch "))
                .unwrap_or("");
            let (set, items) = after.split_once(' ').unwrap_or((after, ""));
            let items_upper = items.to_uppercase();
            let fields = requested_fields(items);
            let wants_full = items_upper.contains("BODY.PEEK[]") || items_upper.contains("BODY[]");
            let wants_header = items_upper.contains("HEADER");
            let wants_text =
                items_upper.contains("BODY.PEEK[TEXT]") || items_upper.contains("BODY[TEXT]");
            let mut rejected = false;
            let mut seq = 0;
            for uid in parse_set(set) {
                let Some(mail) = mails.iter().find(|mail| mail.uid == uid) else {
                    continue;
                };
                if wants_text && mail.reject_text {
                    rejected = true;
                    break;
                }
                seq += 1;
                let mut attr = format!("* {seq} FETCH (UID {uid}");
                if items_upper.contains("FLAGS") {
                    attr.push_str(" FLAGS ()");
                }
                if items_upper.contains("INTERNALDATE") {
                    attr.push_str(&format!(
                        " INTERNALDATE \"09-Oct-2026 01:{:02}:00 +0000\"",
                        uid % 60
                    ));
                }
                if items_upper.contains("RFC822.SIZE") {
                    attr.push_str(&format!(
                        " RFC822.SIZE {}",
                        mail.header.len() + mail.body.len()
                    ));
                }
                out.extend_from_slice(attr.as_bytes());
                if wants_full {
                    let mut raw = mail.header.clone().into_bytes();
                    raw.extend_from_slice(&mail.body);
                    out.extend_from_slice(format!(" BODY[] {{{}}}\r\n", raw.len()).as_bytes());
                    out.extend_from_slice(&raw);
                }
                if wants_header {
                    let header = selected_header(mail, &fields);
                    out.extend_from_slice(
                        format!(
                            " BODY[HEADER.FIELDS ({})] {{{}}}\r\n",
                            fields.join(" "),
                            header.len()
                        )
                        .as_bytes(),
                    );
                    out.extend_from_slice(&header);
                }
                if wants_text && !mail.omit_text {
                    out.extend_from_slice(
                        format!(" BODY[TEXT]<0> {{{}}}\r\n", mail.body.len()).as_bytes(),
                    );
                    out.extend_from_slice(&mail.body);
                }
                out.extend_from_slice(b")\r\n");
            }
            if rejected {
                out.extend_from_slice(
                    format!("{tag} NO Fixture text fetch rejected\r\n").as_bytes(),
                );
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
            out.extend_from_slice(
                format!("{tag} OK {}\r\n", rest.split(' ').next().unwrap_or("")).as_bytes(),
            );
        }
        if peer.get_mut().write_all(&out).is_err() {
            return;
        }
    }
}

/// 起一个夹具服务器，连一条会话，执行 `op`，返回结果与命令日志。
fn with_server<T>(
    state: Arc<Mutex<FixtureState>>,
    op: impl FnOnce(&mut imap::Session<TcpStream>) -> T,
) -> (T, Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server_state = state.clone();
    let server = std::thread::spawn(move || serve(listener, server_state));
    let socket = TcpStream::connect(address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut client = imap::Client::new(socket);
    let mut session = client
        .login("fixture", "fixture-only")
        .map_err(|(error, _)| error)
        .unwrap();
    let result = op(&mut session);
    drop(session);
    let _ = server.join();
    let commands = state.lock().unwrap().commands.clone();
    (result, commands)
}

// ---------------------------------------------------------------------------
// 夹具数据
// ---------------------------------------------------------------------------

fn fixture_account(id: &str) -> Account {
    let mut account = crate::tests::account();
    account.id = id.into();
    account.email = format!("{id}@example.com");
    // 只收邮件头：预览补全走 header-only 路径，和真实的大文件夹一致。
    account.save_locally = false;
    account
}

fn store_for_test() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    (temp, store)
}

fn clear_previews(store: &Store) {
    store
        .db()
        .unwrap()
        .execute("UPDATE messages SET data=json_set(data,'$.preview','')", [])
        .unwrap();
}

fn preview_of(store: &Store, folder: &str, remote: &str) -> String {
    store
        .db()
        .unwrap()
        .query_row(
            "SELECT coalesce(json_extract(m.data,'$.preview'),'') FROM sources s JOIN messages m ON m.id=s.mail_id WHERE s.folder=?1 AND s.remote_id=?2",
            rusqlite::params![folder, remote],
            |r| r.get(0),
        )
        .unwrap()
}

fn assert_clean_preview(preview: &str, context: &str) {
    assert!(
        !preview.contains('\u{FFFD}'),
        "{context}: 预览含替换字符 {preview:?}"
    );
    for leak in [
        "Content-Transfer",
        "Content-Type:",
        "boundary=",
        "NextPart",
        "multipart",
        "SGVsbG8",
    ] {
        assert!(
            !preview.contains(leak),
            "{context}: 预览泄漏 MIME/base64 片段 {leak:?}：{preview:?}"
        );
    }
    assert!(
        !preview.trim_start().starts_with("--"),
        "{context}: 预览以 MIME 边界开头 {preview:?}"
    );
}

/// 中文、土耳其语、base64、quoted-printable、gb2312 multipart 各一封。
fn multicharset_mails() -> Vec<FixtureMail> {
    let gb18030 = encoding_rs::GBK
        .encode("请查收报关单，船期已确认。")
        .0
        .into_owned();
    let turkish = {
        let (encoded, _, _) =
            encoding_rs::WINDOWS_1254.encode("Merhaba, Çağla AKSU. Deneme e-postası.");
        encoded.into_owned()
    };
    let base64 = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode("您好，附件是报关单和箱单。".as_bytes())
    };
    let quoted_printable = {
        // 「中文附件已核对」的 UTF-8 字节，逐字节 =XX。
        let mut out = String::new();
        for byte in "中文附件已核对".as_bytes() {
            out.push_str(&format!("={byte:02X}"));
        }
        out
    };
    let multipart_body = {
        let mut body =
            b"--fixture-boundary\r\nContent-Type: text/plain; charset=\"gb2312\"\r\nContent-Transfer-Encoding: 8bit\r\n\r\n"
                .to_vec();
        body.extend_from_slice(&encoding_rs::GBK.encode("装箱单与发票已附上，请核对。").0);
        body.extend_from_slice(b"\r\n--fixture-boundary--\r\n");
        body
    };
    vec![
        text_mail(
            1,
            "text/plain; charset=utf-8",
            "Please quote 2x20GP IZMIT.".as_bytes(),
        ),
        text_mail(2, "text/plain; charset=gb18030", &gb18030),
        text_mail(3, "text/plain; charset=windows-1254", &turkish),
        text_mail(
            4,
            "text/plain; charset=UTF-8; Content-Transfer-Encoding: base64",
            base64.as_bytes(),
        ),
        text_mail(
            5,
            "text/plain; charset=UTF-8; Content-Transfer-Encoding: quoted-printable",
            quoted_printable.as_bytes(),
        ),
        text_mail(
            6,
            "multipart/alternative; boundary=\"fixture-boundary\"",
            &multipart_body,
        ),
    ]
}

// ---------------------------------------------------------------------------
// 1. 新邮件：header-only 同步入库时就生成预览（含中文与多 charset）
// ---------------------------------------------------------------------------

#[test]
fn new_mail_gets_a_readable_preview_during_the_header_sync() {
    let (_temp, store) = store_for_test();
    let account = fixture_account("preview-new-mail");
    store.save_account(&account).unwrap();
    let state = fixture_state(multicharset_mails());
    let (result, commands) = with_server(state.clone(), |session| {
        crate::network::sync_imap_scope(&store, &account, session, &|| {}, None)
    });
    assert_eq!(result.unwrap(), 6, "夹具的 6 封新邮件应全部入库");
    assert!(
        !commands.iter().any(|command| {
            [" STORE ", "EXPUNGE", "COPY ", " MOVE ", "APPEND "]
                .iter()
                .any(|bad| command.contains(bad))
        }),
        "收信路径出现了写命令：{commands:?}"
    );
    let expected = [
        (1, "Please quote 2x20GP IZMIT."),
        (2, "请查收报关单，船期已确认。"),
        (3, "Merhaba, Çağla AKSU."),
        (4, "您好，附件是报关单和箱单。"),
        (5, "中文附件已核对"),
        (6, "装箱单与发票已附上，请核对。"),
    ];
    for (uid, text) in expected {
        let preview = preview_of(&store, "INBOX", &format!("7:{uid}"));
        println!("[preview-new-mail] uid={uid} preview={preview:?}");
        assert!(
            preview.contains(text),
            "UID {uid} 的预览没有解出正文：{preview:?}"
        );
        assert_clean_preview(&preview, &format!("UID {uid}"));
    }
}

// ---------------------------------------------------------------------------
// 2. 历史空预览：打开文件夹的补全路径能一次补上
// ---------------------------------------------------------------------------

#[test]
fn historical_empty_preview_is_filled_from_one_fetch_round_trip() {
    let (_temp, store) = store_for_test();
    let account = fixture_account("preview-history");
    store.save_account(&account).unwrap();
    let mails = multicharset_mails();
    for mail in &mails {
        store
            .ingest(
                &account,
                "INBOX",
                &format!("7:{}", mail.uid),
                &raw_message(mail),
                false,
            )
            .unwrap();
    }
    clear_previews(&store);
    let state = fixture_state(mails);
    let (outcome, commands) = with_server(state, |session| {
        crate::network::examine_verified(session, "INBOX").unwrap();
        let pending = store.pending_previews(&account.id, "INBOX", 10).unwrap();
        crate::network::backfill_pending_with_session(&store, &account, session, "INBOX", &pending)
            .unwrap()
    });
    println!(
        "[preview-history] requested={} filled={} unreadable={} unanswered={} fetch={}",
        outcome.requested,
        outcome.filled,
        outcome.unreadable,
        outcome.unanswered,
        commands.iter().filter(|c| c.contains("UID FETCH")).count()
    );
    assert_eq!(outcome.requested, 6);
    assert_eq!(outcome.filled, 6, "历史空预览没有全部补上");
    assert_eq!(outcome.unreadable, 0);
    for uid in 1..=6 {
        let preview = preview_of(&store, "INBOX", &format!("7:{uid}"));
        assert!(!preview.is_empty(), "UID {uid} 的预览仍为空");
        assert_clean_preview(&preview, &format!("UID {uid}"));
    }
    // 6 封可读邮件只允许两批 FETCH（512 / 4096），不允许逐封重问。
    let fetches = commands.iter().filter(|c| c.contains("UID FETCH")).count();
    assert!(fetches <= 2, "逐封重问了：{fetches} 次 FETCH\n{commands:?}");
}

fn raw_message(mail: &FixtureMail) -> Vec<u8> {
    let mut raw = mail.header.clone().into_bytes();
    raw.extend_from_slice(&mail.body);
    raw
}

// ---------------------------------------------------------------------------
// 3. 失败退避：取不到正文的邮件只记一次退避，下一轮 sweep 不再 FETCH
// ---------------------------------------------------------------------------

#[test]
fn failures_are_backed_off_instead_of_refetched_every_round() {
    let (_temp, store) = store_for_test();
    let account = fixture_account("preview-backoff");
    store.save_account(&account).unwrap();
    let mut unreadable = text_mail(
        2,
        "text/html; charset=utf-8",
        b"<html><head><style>.ExternalClass{display:block!important}</style></head><body></body></html>",
    );
    let mut unanswered = text_mail(3, "text/plain; charset=utf-8", b"ignored");
    unanswered.omit_text = true;
    let mails = vec![
        text_mail(
            1,
            "text/plain; charset=utf-8",
            b"Please quote 2x20GP IZMIT.",
        ),
        {
            unreadable.omit_text = false;
            unreadable
        },
        unanswered,
    ];
    for mail in &mails {
        store
            .ingest(
                &account,
                "INBOX",
                &format!("7:{}", mail.uid),
                &raw_message(mail),
                false,
            )
            .unwrap();
    }
    clear_previews(&store);
    let state = fixture_state(mails.clone());
    let (outcome, first_commands) = with_server(state, |session| {
        crate::network::examine_verified(session, "INBOX").unwrap();
        let pending = store.pending_previews(&account.id, "INBOX", 10).unwrap();
        crate::network::backfill_pending_with_session(&store, &account, session, "INBOX", &pending)
            .unwrap()
    });
    println!(
        "[preview-backoff] first run: filled={} unreadable={} unanswered={} fetches={}",
        outcome.filled,
        outcome.unreadable,
        outcome.unanswered,
        first_commands
            .iter()
            .filter(|c| c.contains("UID FETCH"))
            .count()
    );
    assert_eq!(outcome.filled, 1);
    assert_eq!(outcome.unreadable, 1);
    assert_eq!(outcome.unanswered, 1);

    let (attempts_empty, due_empty) = store
        .preview_retry_state(&account.id, "INBOX", "7:2")
        .unwrap();
    let (attempts_error, due_error) = store
        .preview_retry_state(&account.id, "INBOX", "7:3")
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    println!(
        "[preview-backoff] uid2 attempts={attempts_empty} due_in={}s; uid3 attempts={attempts_error} due_in={}s; pending_now={}",
        due_empty.unwrap_or(0) - now,
        due_error.unwrap_or(0) - now,
        store.pending_previews(&account.id, "INBOX", 10).unwrap().len()
    );
    assert_eq!(attempts_empty, 1, "无正文的邮件没有记录退避");
    assert_eq!(attempts_error, 1, "未应答的邮件没有记录退避");
    assert!(due_empty.unwrap() > now, "无正文邮件应立即重试，等于没退避");
    assert!(due_error.unwrap() > now);
    assert!(
        store
            .pending_previews(&account.id, "INBOX", 10)
            .unwrap()
            .is_empty(),
        "退避期内的邮件仍被列为待补"
    );
    let lookup = crate::remote::ReceiveLookup::new(&store).unwrap();
    assert!(
        !lookup.preview_missing(&account, "INBOX", "7:2").unwrap(),
        "同步 sweep 的 preview_missing 仍会重取退避期内的邮件"
    );

    // 第二轮：真实 sweep 不应再为退避期内的两封发 BODY[TEXT] FETCH。
    let state = fixture_state(mails.clone());
    let (result, second_commands) = with_server(state, |session| {
        crate::network::sync_imap_scope(&store, &account, session, &|| {}, Some("INBOX"))
    });
    assert_eq!(result.unwrap(), 0, "已入库的邮件不应重复计数");
    let refetched: Vec<&String> = second_commands
        .iter()
        .filter(|command| command.contains("BODY.PEEK[TEXT]"))
        .collect();
    println!(
        "[preview-backoff] second sweep text-fetches={} commands={second_commands:?}",
        refetched.len()
    );
    assert!(
        refetched.is_empty(),
        "退避期内的邮件仍被 sweep 重取：{refetched:?}"
    );

    // 退避到期（把时间拨回过去）后应重新进入待补队列。
    store
        .db()
        .unwrap()
        .execute(
            "UPDATE preview_retry SET next_attempt_at=0 WHERE remote_id IN ('7:2','7:3')",
            [],
        )
        .unwrap();
    let due = store.pending_previews(&account.id, "INBOX", 10).unwrap();
    println!("[preview-backoff] after expiry pending={}", due.len());
    assert_eq!(due.len(), 2, "退避到期后没有恢复重试");
    let lookup = crate::remote::ReceiveLookup::new(&store).unwrap();
    assert!(
        lookup.preview_missing(&account, "INBOX", "7:2").unwrap(),
        "退避到期后 preview_missing 仍拒绝重试"
    );
}

// ---------------------------------------------------------------------------
// 4. 无 charset 头的 GB18030 正文（中文邮件常见）也要解出来
// ---------------------------------------------------------------------------

#[test]
fn gb18030_body_without_a_charset_header_is_decoded() {
    let body = encoding_rs::GBK
        .encode("请查收报关单，船期已确认。")
        .0
        .into_owned();
    let out = crate::network::snippet_text(&body);
    println!("[preview-charset] gb18030 without header preview={out:?}");
    assert_eq!(out.as_deref(), Some("请查收报关单，船期已确认。"));
}

// ---------------------------------------------------------------------------
// 5. 同步并发：同步持有文件夹闸门时，补全不另开连接、不抢写锁
// ---------------------------------------------------------------------------

#[test]
fn backfill_refuses_while_sync_owns_the_folder() {
    let (_temp, store) = store_for_test();
    let account = fixture_account("preview-concurrent");
    store.save_account(&account).unwrap();
    let mails = vec![text_mail(
        1,
        "text/plain; charset=utf-8",
        b"Please quote 2x20GP IZMIT.",
    )];
    store
        .ingest(&account, "INBOX", "7:1", &raw_message(&mails[0]), false)
        .unwrap();
    clear_previews(&store);

    // 监听器只数连接：同步并发时补全连一条连接都不该开。
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = connections.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_flag = stop.clone();
    let watcher = std::thread::spawn(move || {
        while !stop_flag.load(Ordering::Acquire) {
            match listener.accept() {
                Ok(_) => {
                    counter.fetch_add(1, Ordering::AcqRel);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });

    let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
    let guard = gate.lock().unwrap();
    let folder_result = crate::network::backfill_previews(&store, &account, "INBOX", 10);
    let recent_result = crate::network::backfill_recent_previews(&store, &account, 10);
    drop(guard);
    stop.store(true, Ordering::Release);
    watcher.join().unwrap();
    let opened = connections.load(Ordering::Acquire);
    println!(
        "[preview-concurrent] folder={folder_result:?} recent={recent_result:?} imap_connections={opened}"
    );
    assert_eq!(folder_result.unwrap(), 0, "同步持锁时补全不应执行");
    assert_eq!(recent_result.unwrap(), 0, "同步持锁时补全不应执行");
    assert_eq!(opened, 0, "同步持锁时补全仍开了 IMAP 连接");

    // 锁释放后，同一批历史空预照常补上（证明拒绝的是并发，而不是整条功能）。
    let state = fixture_state(mails.clone());
    let (outcome, _) = with_server(state, |session| {
        crate::network::examine_verified(session, "INBOX").unwrap();
        let pending = store.pending_previews(&account.id, "INBOX", 10).unwrap();
        crate::network::backfill_pending_with_session(&store, &account, session, "INBOX", &pending)
            .unwrap()
    });
    assert_eq!(outcome.filled, 1);
    assert_eq!(
        preview_of(&store, "INBOX", "7:1"),
        "Please quote 2x20GP IZMIT."
    );
}

/// 真实同步执行期间闸门确实被持有：用 EXAMINE 处理完的信号拿准时机。
#[test]
fn a_running_sync_holds_the_folder_gate_for_the_whole_folder() {
    let (_temp, store) = store_for_test();
    let account = fixture_account("preview-sync-gate");
    store.save_account(&account).unwrap();
    let state = fixture_state(vec![text_mail(
        1,
        "text/plain; charset=utf-8",
        b"Please quote 2x20GP IZMIT.",
    )]);
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    state.lock().unwrap().examined = Some(started_tx);
    let sync_state = state.clone();
    let sync_store = store.clone();
    let sync_account = account.clone();
    let sync = std::thread::spawn(move || {
        with_server(sync_state, |session| {
            crate::network::sync_imap_scope(
                &sync_store,
                &sync_account,
                session,
                &|| {},
                Some("INBOX"),
            )
        })
    });
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("同步没有进入 EXAMINE");
    let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
    let busy = gate.try_lock().is_err();
    println!("[preview-sync-gate] gate_held_during_sync={busy}");
    assert!(busy, "同步期间没有持有文件夹闸门");
    let refused = crate::network::backfill_previews(&store, &account, "INBOX", 10).unwrap();
    let (result, _) = sync.join().unwrap();
    assert_eq!(result.unwrap(), 1, "同步没有把夹具邮件收下来");
    assert_eq!(refused, 0, "同步进行中仍执行了预览补全");
    assert!(
        !preview_of(&store, "INBOX", "7:1").is_empty(),
        "同步自己应写入预览"
    );
}

/// R27 细粒度状态区分：忙跳过（busy_skipped）、无待补（no_pending）、账号停用（disabled）
/// 必须返回明确状态，前端据此决定是否加入已补齐集合，避免首次因同步忙跳过后永久锁死。
#[test]
fn backfill_previews_detailed_distinguishes_busy_empty_and_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().into()).unwrap();
    let mut account = crate::tests::account();
    account.id = "preview-detailed-status".into();
    account.email = "preview-detailed@example.com".into();
    account.enabled = true;
    store.save_account(&account).unwrap();

    // 1) 文件夹锁被同步占用 → 必须返回 busy_skipped（不碰 Keychain、不连 IMAP）。
    let gate = crate::sync_control::folder_gate(&store.root, &account.id, "INBOX").unwrap();
    let _guard = gate.lock().unwrap();
    let busy = crate::network::backfill_previews_detailed(&store, &account, "INBOX", 10).unwrap();
    assert_eq!(busy.status, "busy_skipped");
    assert_eq!(busy.filled, 0);
    drop(_guard);

    // 2) 全夹扫描活跃期间 → 同样返回 busy_skipped。
    crate::network::set_sweep_active(true);
    let sweep_busy =
        crate::network::backfill_previews_detailed(&store, &account, "INBOX", 10).unwrap();
    crate::network::set_sweep_active(false);
    assert_eq!(sweep_busy.status, "busy_skipped");
    assert_eq!(sweep_busy.filled, 0);

    // 3) 空闲且无待补预览 → 返回 no_pending。
    let empty = crate::network::backfill_previews_detailed(&store, &account, "INBOX", 10).unwrap();
    assert_eq!(empty.status, "no_pending");
    assert_eq!(empty.filled, 0);

    // 4) 停用账号 → 返回 disabled。
    account.enabled = false;
    let disabled =
        crate::network::backfill_previews_detailed(&store, &account, "INBOX", 10).unwrap();
    assert_eq!(disabled.status, "disabled");
    assert_eq!(disabled.filled, 0);
}
