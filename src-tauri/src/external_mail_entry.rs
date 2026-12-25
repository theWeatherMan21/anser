use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};

const MAX_PENDING: usize = 8;
const MAX_LENGTH: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalMailRequest {
    pub mail_id: String,
    pub query: String,
}

#[derive(Clone, Default)]
pub struct ExternalMailLinks(Arc<Mutex<VecDeque<ExternalMailRequest>>>);

fn parse_anser_mail_url(value: &str) -> Option<ExternalMailRequest> {
    let trimmed = value.trim();
    if trimmed.len() > MAX_LENGTH {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if !parsed.scheme().eq_ignore_ascii_case("anser") {
        return None;
    }
    let host = parsed.host_str().unwrap_or("");
    if !host.eq_ignore_ascii_case("mail") && !parsed.path().eq_ignore_ascii_case("/mail") {
        return None;
    }
    let mut mail_id = String::new();
    let mut query = String::new();
    for (k, v) in parsed.query_pairs() {
        if k == "id" || k == "mailId" {
            mail_id = v.trim().to_string();
        } else if k == "q" || k == "query" {
            query = v.trim().to_string();
        }
    }
    if mail_id.is_empty() && query.is_empty() {
        return None;
    }
    Some(ExternalMailRequest { mail_id, query })
}

impl ExternalMailLinks {
    pub fn queue(&self, value: &str) -> bool {
        let Some(req) = parse_anser_mail_url(value) else {
            return false;
        };
        let Ok(mut pending) = self.0.lock() else {
            return false;
        };
        if pending.len() >= MAX_PENDING {
            pending.pop_front();
        }
        pending.push_back(req);
        true
    }

    pub fn queue_arguments(&self, args: impl IntoIterator<Item = String>) -> bool {
        let mut accepted = false;
        for value in args {
            accepted |= self.queue(&value);
        }
        accepted
    }

    pub fn take_pending(&self) -> Result<Vec<ExternalMailRequest>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .drain(..)
            .collect())
    }
}

pub fn queue_arguments(app: &tauri::AppHandle, args: &[String]) -> bool {
    let queued = app
        .try_state::<ExternalMailLinks>()
        .is_some_and(|links| links.queue_arguments(args.iter().cloned()));
    if queued {
        let _ = app.emit("external-mail-open", ());
    }
    queued
}

pub fn queue_value(app: &tauri::AppHandle, value: &str) -> bool {
    let queued = app
        .try_state::<ExternalMailLinks>()
        .is_some_and(|links| links.queue(value));
    if queued {
        let _ = app.emit("external-mail-open", ());
    }
    queued
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_anser_mail_deep_links() {
        let links = ExternalMailLinks::default();
        assert!(links.queue("anser://mail?id=abc-123&q=WPSE26092218"));
        assert!(!links.queue("mailto:user@example.com"));
        assert!(!links.queue("anser://other?id=123"));
        assert_eq!(
            links.take_pending().unwrap(),
            vec![ExternalMailRequest {
                mail_id: "abc-123".into(),
                query: "WPSE26092218".into(),
            }]
        );
    }
}
