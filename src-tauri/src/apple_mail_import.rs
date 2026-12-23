//! 只读解析 macOS Apple Mail 的签名（.mailsignature / AllSignatures.plist）与规则
//! （SyncedRules.plist / RulesActiveState.plist），支持导入前预览、去重与保持优先级顺序。
//!
//! 安全边界：
//! - 绝不自动扫描 ~/Library/Mail，仅在用户主动触发命令时读取；
//! - 严格只读，不修改任何 Apple Mail 源目录文件；
//! - 内嵌图片以 data URI 形式随签名内容保存（受 2 MB 体积上限保护），绝不暴露本地文件路径；
//! - 规则导入仅写入本地规则列表并保持原优先级与 stop-on-match，不自动触发远端 serverMove。

use crate::{models::*, rules, store::Store};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const MAX_SIGNATURE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppleMailSignaturePreview {
    pub id: String,
    pub name: String,
    pub html: String,
    pub text: String,
    pub has_images: bool,
    pub file_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppleMailRuleCandidate {
    pub source_id: String,
    pub order: usize,
    pub rule: Rule,
    pub already_exists: bool,
    pub warnings: Vec<String>,
    pub importable: bool,
}

fn default_mail_root() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "无法定位用户主目录".to_string())?;
    Ok(home.join("Library").join("Mail"))
}

/// 查找最高版本的 `V<N>` 目录（如 V10 > V9），返回其中的 `MailData` 目录。
fn latest_mail_data_dir(mail_root: &Path) -> Option<PathBuf> {
    if mail_root.join("Signatures").is_dir()
        || mail_root.join("SyncedRules.plist").is_file()
        || mail_root.join("MessageRules.plist").is_file()
    {
        return Some(mail_root.to_path_buf());
    }
    let mut best: Option<(u32, PathBuf)> = None;
    let entries = fs::read_dir(mail_root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(rest) = name.strip_prefix('V') else {
            continue;
        };
        let Ok(version) = rest.parse::<u32>() else {
            continue;
        };
        let candidate = entry.path().join("MailData");
        if candidate.is_dir() && best.as_ref().is_none_or(|(v, _)| version > *v) {
            best = Some((version, candidate));
        }
    }
    best.map(|(_, path)| path)
}

/// 将 XML 或二进制 plist 读成 serde_json::Value。
/// 优先使用纯 Rust 解析 XML plist（无外部进程依赖，沙箱与单元测试可直接运行）；
/// 二进制 plist（`bplist`）在 macOS 上通过 `/usr/bin/plutil -convert json -o -` 只读转换。
fn read_plist_as_json(path: &Path) -> Result<serde_json::Value> {
    let bytes = fs::read(path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    if bytes.starts_with(b"bplist") {
        #[cfg(target_os = "macos")]
        {
            let output = std::process::Command::new("/usr/bin/plutil")
                .args(["-convert", "json", "-o", "-"])
                .arg(path)
                .output()
                .map_err(|e| format!("调用 plutil 转换失败：{e}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("解析二进制 plist 失败：{}", stderr.trim()));
            }
            return serde_json::from_slice(&output.stdout).map_err(err);
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Err("当前平台不支持解析二进制 Apple Mail plist".into());
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    parse_xml_plist(&text)
}

/// 轻量级 XML Plist 解析器，覆盖 Apple Mail 的 dict / array / string / integer / real / true / false / date / data。
fn parse_xml_plist(xml: &str) -> Result<serde_json::Value> {
    let start = xml
        .find("<plist")
        .ok_or_else(|| "文件不是有效的 XML plist".to_string())?;
    let body_start = xml[start..]
        .find('>')
        .map(|i| start + i + 1)
        .ok_or_else(|| "XML plist 头部格式错误".to_string())?;
    let mut cursor = XmlCursor::new(&xml[body_start..]);
    cursor.skip_ws_and_comments();
    cursor.parse_value()
}

struct XmlCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while let Some(ch) = self.rest().chars().next() {
                if ch.is_whitespace() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if self.rest().starts_with("<!--") {
                if let Some(end) = self.rest().find("-->") {
                    self.pos += end + 3;
                    continue;
                }
            }
            break;
        }
    }

    fn read_tag(&mut self) -> Result<(String, bool, bool)> {
        self.skip_ws_and_comments();
        if !self.rest().starts_with('<') {
            return Err("XML plist 缺少预期标签".into());
        }
        let end = self
            .rest()
            .find('>')
            .ok_or_else(|| "XML plist 标签未闭合".to_string())?;
        let raw = &self.rest()[1..end];
        self.pos += end + 1;
        let closing = raw.starts_with('/');
        let self_closing = raw.ends_with('/');
        let inner = raw.trim_start_matches('/').trim_end_matches('/').trim();
        let name = inner.split_whitespace().next().unwrap_or("").to_string();
        Ok((name, closing, self_closing))
    }

    fn read_text_until_close(&mut self, tag: &str) -> Result<String> {
        let close = format!("</{tag}>");
        let end = self
            .rest()
            .find(&close)
            .ok_or_else(|| format!("XML plist 缺少闭合标签 </{tag}>"))?;
        let text = unescape_xml(&self.rest()[..end]);
        self.pos += end + close.len();
        Ok(text)
    }

    fn parse_value(&mut self) -> Result<serde_json::Value> {
        let (tag, closing, self_closing) = self.read_tag()?;
        if closing {
            return Err(format!("XML plist 出现意外闭合标签 </{tag}>"));
        }
        match tag.as_str() {
            "true" => Ok(serde_json::Value::Bool(true)),
            "false" => Ok(serde_json::Value::Bool(false)),
            "string" | "date" | "data" => {
                if self_closing {
                    Ok(serde_json::Value::String(String::new()))
                } else {
                    Ok(serde_json::Value::String(self.read_text_until_close(&tag)?))
                }
            }
            "integer" => {
                let text = self.read_text_until_close("integer")?;
                let n = text.trim().parse::<i64>().unwrap_or(0);
                Ok(serde_json::Value::Number(n.into()))
            }
            "real" => {
                let text = self.read_text_until_close("real")?;
                let n = text.trim().parse::<f64>().unwrap_or(0.0);
                Ok(serde_json::Number::from_f64(n)
                    .map(serde_json::Value::Number)
                    .unwrap_or(serde_json::Value::Null))
            }
            "array" => {
                if self_closing {
                    return Ok(serde_json::Value::Array(Vec::new()));
                }
                let mut items = Vec::new();
                loop {
                    self.skip_ws_and_comments();
                    if self.rest().starts_with("</array>") {
                        self.pos += "</array>".len();
                        break;
                    }
                    items.push(self.parse_value()?);
                }
                Ok(serde_json::Value::Array(items))
            }
            "dict" => {
                if self_closing {
                    return Ok(serde_json::Value::Object(serde_json::Map::new()));
                }
                let mut map = serde_json::Map::new();
                loop {
                    self.skip_ws_and_comments();
                    if self.rest().starts_with("</dict>") {
                        self.pos += "</dict>".len();
                        break;
                    }
                    let (key_tag, key_close, key_self) = self.read_tag()?;
                    if key_tag != "key" || key_close {
                        return Err("XML plist dict 中缺少 <key>".into());
                    }
                    let key = if key_self {
                        String::new()
                    } else {
                        self.read_text_until_close("key")?
                    };
                    let val = self.parse_value()?;
                    map.insert(key, val);
                }
                Ok(serde_json::Value::Object(map))
            }
            other => Err(format!("XML plist 出现不支持的元素 <{other}>")),
        }
    }
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn collect_signature_names(sig_dir: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let plist_path = sig_dir.join("AllSignatures.plist");
    let Ok(val) = read_plist_as_json(&plist_path) else {
        return names;
    };
    let Some(items) = val.as_array() else {
        return names;
    };
    for item in items {
        let id = item
            .get("SignatureUniqueId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let name = item
            .get("SignatureName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !id.is_empty() && !name.is_empty() {
            names.insert(id.to_string(), name.to_string());
        }
    }
    names
}

fn strip_html_tags(html: &str) -> String {
    let doc = scraper::Html::parse_fragment(html);
    let mut out = String::new();
    for text in doc.root_element().text() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(trimmed);
    }
    out
}

/// 解析单个 `.mailsignature` 文件：提取 HTML/纯文本，并把所有内嵌图片（cid / Content-Location）
/// 转为 `data:<mime>;base64,...` 内联图片，确保显示真实图片而不是本地路径。
fn parse_mailsignature_file(
    path: &Path,
    fallback_name: &str,
) -> Result<AppleMailSignaturePreview> {
    let raw = fs::read(path).map_err(|e| format!("读取签名文件失败：{e}"))?;
    if raw.len() > MAX_SIGNATURE_BYTES {
        return Err("签名文件超过 2 MB 上限".into());
    }
    // `.mailsignature` 顶部可能有一组元数据头 + 空行，再接真正 MIME 正文；
    // mailparse 直接解析时若顶层无正文且含嵌套 MIME，则剥离第一组头再解析。
    let parsed = mailparse::parse_mail(&raw)
        .ok()
        .filter(|m| !m.subparts.is_empty() || m.get_body().is_ok_and(|b| !b.trim().is_empty()))
        .or_else(|| {
            let split = raw
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|i| i + 4)
                .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2))?;
            mailparse::parse_mail(&raw[split..]).ok()
        })
        .ok_or_else(|| "无法解析 Apple Mail 签名 MIME 内容".to_string())?;

    let mut html_parts = Vec::new();
    let mut text_parts = Vec::new();
    let mut cid_images: HashMap<String, String> = HashMap::new();

    fn walk_part(
        part: &mailparse::ParsedMail<'_>,
        html_parts: &mut Vec<String>,
        text_parts: &mut Vec<String>,
        cid_images: &mut HashMap<String, String>,
    ) {
        let mime = part.ctype.mimetype.to_ascii_lowercase();
        if !part.subparts.is_empty() {
            for sub in &part.subparts {
                walk_part(sub, html_parts, text_parts, cid_images);
            }
            return;
        }
        if mime == "text/html" {
            if let Ok(body) = part.get_body() {
                if !body.trim().is_empty() {
                    html_parts.push(body);
                }
            }
        } else if mime == "text/plain" {
            if let Ok(body) = part.get_body() {
                if !body.trim().is_empty() {
                    text_parts.push(body);
                }
            }
        } else if matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp"
        ) {
            if let Ok(bytes) = part.get_body_raw() {
                if !bytes.is_empty() && bytes.len() <= MAX_SIGNATURE_BYTES {
                    let norm_mime = if mime == "image/jpg" {
                        "image/jpeg"
                    } else {
                        mime.as_str()
                    };
                    let data_uri = format!(
                        "data:{norm_mime};base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    );
                    for header in &part.headers {
                        let key = header.get_key_ref();
                        if key.eq_ignore_ascii_case("Content-ID") {
                            let cid = header
                                .get_value()
                                .trim()
                                .trim_start_matches('<')
                                .trim_end_matches('>')
                                .to_string();
                            if !cid.is_empty() {
                                cid_images.insert(format!("cid:{cid}"), data_uri.clone());
                            }
                        } else if key.eq_ignore_ascii_case("Content-Location") {
                            let loc = header.get_value().trim().to_string();
                            if !loc.is_empty() {
                                cid_images.insert(loc, data_uri.clone());
                            }
                        }
                    }
                    if let Some(name) = part.ctype.params.get("name") {
                        cid_images.insert(name.clone(), data_uri);
                    }
                }
            }
        }
    }

    walk_part(&parsed, &mut html_parts, &mut text_parts, &mut cid_images);

    let mut html = html_parts.join("\n");
    for (reference, data_uri) in &cid_images {
        html = html.replace(reference, data_uri);
    }
    let has_images = html.contains("data:image/") || !cid_images.is_empty();
    let text = if !text_parts.is_empty() {
        text_parts.join("\n").trim().to_string()
    } else if !html.is_empty() {
        strip_html_tags(&html)
    } else {
        String::new()
    };

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("signature")
        .to_string();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("signature.mailsignature")
        .to_string();

    Ok(AppleMailSignaturePreview {
        id: stem.clone(),
        name: if fallback_name.is_empty() {
            stem
        } else {
            fallback_name.to_string()
        },
        html,
        text,
        has_images,
        file_name,
    })
}

pub fn preview_signatures_from(mail_root: &Path) -> Result<Vec<AppleMailSignaturePreview>> {
    let Some(mail_data) = latest_mail_data_dir(mail_root) else {
        return Ok(Vec::new());
    };
    let sig_dir = mail_data.join("Signatures");
    if !sig_dir.is_dir() {
        return Ok(Vec::new());
    }
    let names = collect_signature_names(&sig_dir);
    let mut entries = fs::read_dir(&sig_dir)
        .map_err(|e| format!("读取 Apple Mail 签名目录失败：{e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mailsignature"))
        })
        .collect::<Vec<_>>();
    entries.sort();

    let mut out = Vec::new();
    for path in entries {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let display = names.get(stem).map(String::as_str).unwrap_or("");
        if let Ok(sig) = parse_mailsignature_file(&path, display) {
            if !sig.html.trim().is_empty() || !sig.text.trim().is_empty() {
                out.push(sig);
            }
        }
    }
    Ok(out)
}

pub fn preview_signatures() -> Result<Vec<AppleMailSignaturePreview>> {
    let root = default_mail_root()?;
    preview_signatures_from(&root)
}

fn decode_mailbox_destination(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // 形如 `imap://UUID/Work/Reports` 或 `ews://UUID/Archive`：取目录段并做百分号解码。
    let tail = if let Some((_, rest)) = trimmed.split_once("://") {
        rest.split_once('/').map(|(_, p)| p).unwrap_or(rest)
    } else {
        trimmed
    };
    let decoded = url::Url::parse(&format!("http://local/{tail}"))
        .ok()
        .map(|u| {
            percent_decode(u.path().trim_start_matches('/'))
        })
        .unwrap_or_else(|| tail.to_string());
    decoded
        .trim_end_matches(".mbox")
        .trim_matches('/')
        .to_string()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn map_criterion(item: &serde_json::Value) -> (Option<Condition>, Option<String>) {
    let header = item
        .get("Header")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let qualifier = item
        .get("Qualifier")
        .and_then(|v| v.as_str())
        .unwrap_or("Contains")
        .trim();
    let expr = item
        .get("Expression")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    let field = match header {
        "From" => "sender",
        "To" => "recipients",
        "Cc" => "cc",
        "AnyRecipient" | "ToOrCc" => "recipientsOrCc",
        "Subject" => "subject",
        "Body" => "body",
        "AnyAttachmentName" | "Attachment" => {
            return (
                Some(Condition {
                    field: "attachment".into(),
                    operator: "equals".into(),
                    value: "true".into(),
                }),
                None,
            );
        }
        other => {
            return (
                None,
                Some(format!("已跳过不支持的 Apple Mail 条件字段「{other}」")),
            );
        }
    };

    let operator = match qualifier {
        "" | "Contains" => "contains",
        "DoesNotContain" => "notContains",
        "BeginsWith" => "startsWith",
        "EndsWith" => "endsWith",
        "IsEqualTo" => "equals",
        other => {
            return (
                None,
                Some(format!("已跳过不支持的条件匹配方式「{other}」")),
            );
        }
    };

    if expr.is_empty() {
        return (
            None,
            Some(format!("条件「{header}」缺少匹配值，已跳过")),
        );
    }

    (
        Some(Condition {
            field: field.into(),
            operator: operator.into(),
            value: expr.to_string(),
        }),
        None,
    )
}

fn rule_fingerprint(rule: &Rule) -> String {
    let conds = rule
        .conditions
        .iter()
        .map(|c| {
            format!(
                "{}:{}:{}",
                c.field.to_lowercase(),
                c.operator.to_lowercase(),
                c.value.trim().to_lowercase()
            )
        })
        .collect::<Vec<_>>()
        .join("|");
    format!("{}::{}::{}", rule.name.trim().to_lowercase(), rule.mode, conds)
}

pub fn preview_rules_from(
    store: &Store,
    mail_root: &Path,
) -> Result<Vec<AppleMailRuleCandidate>> {
    let Some(mail_data) = latest_mail_data_dir(mail_root) else {
        return Ok(Vec::new());
    };
    let rules_path = if mail_data.join("SyncedRules.plist").is_file() {
        mail_data.join("SyncedRules.plist")
    } else if mail_data.join("MessageRules.plist").is_file() {
        mail_data.join("MessageRules.plist")
    } else {
        return Ok(Vec::new());
    };

    let raw_rules = read_plist_as_json(&rules_path)?;
    let list = raw_rules
        .as_array()
        .or_else(|| raw_rules.get("rules").and_then(|v| v.as_array()))
        .ok_or_else(|| "Apple Mail 规则列表格式无效".to_string())?;

    let active_map: HashMap<String, bool> = {
        let active_path = mail_data.join("RulesActiveState.plist");
        read_plist_as_json(&active_path)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .map(|obj| {
                obj.into_iter()
                    .filter_map(|(k, v)| v.as_bool().map(|b| (k, b)))
                    .collect()
            })
            .unwrap_or_default()
    };

    let existing_rules = store.rules().unwrap_or_default();
    let existing_ids: HashSet<String> = existing_rules.iter().map(|r| r.id.clone()).collect();
    let existing_fps: HashSet<String> = existing_rules.iter().map(rule_fingerprint).collect();

    let mut out = Vec::new();
    for (idx, item) in list.iter().enumerate() {
        let source_id = item
            .get("RuleId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("index-{idx}"));
        let name = item
            .get("RuleName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let enabled = active_map
            .get(&source_id)
            .copied()
            .or_else(|| item.get("Active").and_then(|v| v.as_bool()))
            .unwrap_or(true);
        let all_criteria = item
            .get("AllCriteriaMustBeSatisfied")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let stop = item
            .get("StopEvaluatingRules")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mut warnings = Vec::new();
        let mut conditions = Vec::new();
        if let Some(criteria) = item.get("Criteria").and_then(|v| v.as_array()) {
            for c in criteria {
                let (mapped, warn) = map_criterion(c);
                if let Some(cond) = mapped {
                    conditions.push(cond);
                }
                if let Some(w) = warn {
                    warnings.push(w);
                }
            }
        }

        // 映射动作：保持顺序；移动/复制邮件默认映射为本地文件夹动作，绝不自动触发服务器移动。
        let mut actions = Vec::new();
        if item
            .get("MarkRead")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            actions.push(RuleAction {
                action: "read".into(),
                destination: String::new(),
                source_folder: String::new(),
            });
        }
        if item
            .get("MarkFlagged")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            actions.push(RuleAction {
                action: "star".into(),
                destination: String::new(),
                source_folder: String::new(),
            });
        }
        if let Some(copy_dest) = item
            .get("CopyMessage")
            .and_then(|v| v.as_str())
            .map(decode_mailbox_destination)
            .filter(|s| !s.is_empty())
        {
            actions.push(RuleAction {
                action: "localCopy".into(),
                destination: copy_dest,
                source_folder: String::new(),
            });
        }
        if let Some(move_dest) = item
            .get("MoveMessage")
            .and_then(|v| v.as_str())
            .map(decode_mailbox_destination)
            .filter(|s| !s.is_empty())
        {
            actions.push(RuleAction {
                action: "folder".into(),
                destination: move_dest,
                source_folder: String::new(),
            });
            warnings.push("原「移动邮件」已安全映射为本地归类，不会自动移动服务器邮件".into());
        }
        if item
            .get("DeleteMessage")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            actions.push(RuleAction {
                action: "trash".into(),
                destination: String::new(),
                source_folder: String::new(),
            });
        }

        if conditions.is_empty() {
            warnings.push("没有可导入的条件".into());
        }
        if actions.is_empty() {
            warnings.push("没有可导入的动作".into());
        }

        let primary = actions.first().cloned().unwrap_or(RuleAction {
            action: "read".into(),
            destination: String::new(),
            source_folder: String::new(),
        });
        let rule = Rule {
            id: format!("apple-mail-{source_id}"),
            name,
            account_id: String::new(),
            enabled,
            mode: if all_criteria {
                "all".into()
            } else {
                "any".into()
            },
            conditions,
            actions,
            action: primary.action,
            destination: primary.destination,
            source_folder: String::new(),
            stop,
        };
        let already_exists =
            existing_ids.contains(&rule.id) || existing_fps.contains(&rule_fingerprint(&rule));
        let importable = rules::validate(&rule).is_ok();
        out.push(AppleMailRuleCandidate {
            source_id,
            order: idx + 1,
            rule,
            already_exists,
            warnings,
            importable,
        });
    }
    Ok(out)
}

pub fn preview_rules(store: &Store) -> Result<Vec<AppleMailRuleCandidate>> {
    let root = default_mail_root()?;
    preview_rules_from(store, &root)
}

/// 将用户勾选确认的规则按原优先级顺序追加写入规则表（自动跳过重复项，不触发远端操作）。
pub fn import_rules(store: &Store, incoming: Vec<Rule>) -> Result<u32> {
    let mut existing = store.rules()?;
    let mut existing_ids: HashSet<String> = existing.iter().map(|r| r.id.clone()).collect();
    let mut existing_fps: HashSet<String> = existing.iter().map(rule_fingerprint).collect();
    let mut imported = 0u32;
    for rule in incoming {
        rules::validate(&rule)?;
        let fp = rule_fingerprint(&rule);
        if existing_ids.contains(&rule.id) || existing_fps.contains(&fp) {
            continue;
        }
        existing_ids.insert(rule.id.clone());
        existing_fps.insert(fp);
        existing.push(rule);
        imported += 1;
    }
    if imported > 0 {
        store.save_rules(&existing)?;
    }
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_mailsignature_with_embedded_cid_image_as_data_uri() {
        let dir = tempfile::tempdir().unwrap();
        let sig_dir = dir.path().join("V10").join("MailData").join("Signatures");
        fs::create_dir_all(&sig_dir).unwrap();

        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>SignatureName</key>
    <string>Work Signature</string>
    <key>SignatureUniqueId</key>
    <string>SIG-UUID-1</string>
  </dict>
</array>
</plist>"#;
        fs::write(sig_dir.join("AllSignatures.plist"), plist).unwrap();

        // 1x1 透明 PNG
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let mailsig = format!(
            "Content-Transfer-Encoding: 7bit\r\n\
Content-Type: multipart/related; boundary=\"SIG-BOUNDARY\"\r\n\
Message-Id: <sig-1@local>\r\n\
Mime-Version: 1.0\r\n\
\r\n\
--SIG-BOUNDARY\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<div><p>Best regards,<br/>Spencer</p><img src=\"cid:logo@anser.local\" /></div>\r\n\
--SIG-BOUNDARY\r\n\
Content-Type: image/png; name=\"logo.png\"\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-ID: <logo@anser.local>\r\n\
\r\n\
{png_b64}\r\n\
--SIG-BOUNDARY--\r\n"
        );
        fs::write(sig_dir.join("SIG-UUID-1.mailsignature"), mailsig).unwrap();

        let previews = preview_signatures_from(dir.path()).unwrap();
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].name, "Work Signature");
        assert!(previews[0].has_images);
        assert!(
            previews[0].html.contains("data:image/png;base64,"),
            "内嵌图片必须转成 data URI 显示，不得保留裸 cid 或路径：{}",
            previews[0].html
        );
        assert!(!previews[0].html.contains("cid:logo@anser.local"));
        assert!(previews[0].text.contains("Spencer"));
    }

    #[test]
    fn parses_and_imports_synthetic_apple_mail_rules_preserving_order_stop_and_dedup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let mail_root = dir.path().join("mail");
        let mail_data = mail_root.join("V10").join("MailData");
        fs::create_dir_all(&mail_data).unwrap();

        let synced_rules = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<array>
  <dict>
    <key>RuleId</key><string>R-FIRST</string>
    <key>RuleName</key><string>VIP Quotes</string>
    <key>AllCriteriaMustBeSatisfied</key><true/>
    <key>StopEvaluatingRules</key><true/>
    <key>Criteria</key>
    <array>
      <dict>
        <key>Header</key><string>From</string>
        <key>Qualifier</key><string>Contains</string>
        <key>Expression</key><string>@vip.example.com</string>
      </dict>
      <dict>
        <key>Header</key><string>Subject</string>
        <key>Qualifier</key><string>BeginsWith</string>
        <key>Expression</key><string>RFQ</string>
      </dict>
    </array>
    <key>MarkFlagged</key><true/>
    <key>MoveMessage</key><string>imap://ACC-1/Quotes%202026</string>
  </dict>
  <dict>
    <key>RuleId</key><string>R-SECOND</string>
    <key>RuleName</key><string>Newsletters</string>
    <key>AllCriteriaMustBeSatisfied</key><false/>
    <key>StopEvaluatingRules</key><false/>
    <key>Criteria</key>
    <array>
      <dict>
        <key>Header</key><string>Subject</string>
        <key>Qualifier</key><string>Contains</string>
        <key>Expression</key><string>Digest</string>
      </dict>
    </array>
    <key>MarkRead</key><true/>
  </dict>
</array>
</plist>"#;
        let active_state = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>R-FIRST</key><true/>
  <key>R-SECOND</key><false/>
</dict>
</plist>"#;
        fs::write(mail_data.join("SyncedRules.plist"), synced_rules).unwrap();
        fs::write(mail_data.join("RulesActiveState.plist"), active_state).unwrap();

        let candidates = preview_rules_from(&store, &mail_root).unwrap();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].order, 1);
        assert_eq!(candidates[0].rule.name, "VIP Quotes");
        assert_eq!(candidates[0].rule.mode, "all");
        assert!(candidates[0].rule.stop);
        assert!(candidates[0].rule.enabled);
        assert!(candidates[0].importable);
        assert!(!candidates[0].already_exists);
        assert_eq!(candidates[0].rule.actions.len(), 2);
        assert_eq!(candidates[0].rule.actions[0].action, "star");
        assert_eq!(candidates[0].rule.actions[1].action, "folder");
        assert_eq!(candidates[0].rule.actions[1].destination, "Quotes 2026");

        assert_eq!(candidates[1].order, 2);
        assert_eq!(candidates[1].rule.name, "Newsletters");
        assert_eq!(candidates[1].rule.mode, "any");
        assert!(!candidates[1].rule.stop);
        assert!(!candidates[1].rule.enabled);

        // 首次导入：两条按原顺序落库。
        let imported = import_rules(
            &store,
            candidates.iter().map(|c| c.rule.clone()).collect(),
        )
        .unwrap();
        assert_eq!(imported, 2);
        let saved = store.rules().unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].name, "VIP Quotes");
        assert_eq!(saved[1].name, "Newsletters");

        // 重复预览与重复导入：自动识别已存在，不再重复插入。
        let again = preview_rules_from(&store, &mail_root).unwrap();
        assert!(again.iter().all(|c| c.already_exists));
        let imported_again = import_rules(
            &store,
            again.iter().map(|c| c.rule.clone()).collect(),
        )
        .unwrap();
        assert_eq!(imported_again, 0);
        assert_eq!(store.rules().unwrap().len(), 2);
    }
}
