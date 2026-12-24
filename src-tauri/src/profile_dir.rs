//! 隔离数据目录与界面取样开关：只由环境变量驱动，默认行为与线上完全一致。
//!
//! - `ANSER_PROFILE_DIR`：数据根目录覆盖。必须是绝对路径，用于拿合成/副本库
//!   起一个不碰真实邮箱的实例。未设置时返回默认 app_data_dir。
//! - `ANSER_HIDDEN_UI`：置位时窗口保持隐藏（配合取样探针做无屏验证）。
//! - `ANSER_UI_PROBE`：取样日志文件路径。置位才落盘，平时一行不写。

use std::path::{Path, PathBuf};

/// 解析数据根目录：`ANSER_PROFILE_DIR` 绝对路径优先，否则用宿主给的默认目录。
pub fn resolve(default_root: PathBuf, from_env: Option<String>) -> std::io::Result<PathBuf> {
    match from_env {
        None => Ok(default_root),
        Some(raw) if raw.trim().is_empty() => Ok(default_root),
        Some(raw) => {
            let path = PathBuf::from(raw.trim());
            if !path.is_absolute() {
                return Err(std::io::Error::other(format!(
                    "ANSER_PROFILE_DIR 必须是绝对路径：{}",
                    path.display()
                )));
            }
            std::fs::create_dir_all(&path)?;
            Ok(path)
        }
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn hidden_ui() -> bool {
    env("ANSER_HIDDEN_UI").is_some_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

#[allow(dead_code)]
pub fn probe_path() -> Option<PathBuf> {
    #[cfg(not(debug_assertions))]
    {
        // release 构建不认任何探针路径环境变量。
        return None;
    }
    #[cfg(debug_assertions)]
    env("ANSER_UI_PROBE")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 追加一行取样记录。文件不存在就建，父目录不存在就报错——失败不 panic，
/// 取样是诊断，不是主流程。
#[allow(dead_code)]
pub fn append_probe(line: &str) -> std::io::Result<()> {
    let Some(path) = probe_path() else {
        return Ok(());
    };
    append_line(&path, line)
}

#[allow(dead_code)]
fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_missing_env_keeps_the_host_default() {
        let default = PathBuf::from("/tmp/anser-default");
        assert_eq!(resolve(default.clone(), None).unwrap(), default);
        assert_eq!(
            resolve(default.clone(), Some("   ".into())).unwrap(),
            default
        );
    }

    #[test]
    fn absolute_env_wins_and_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("profile-x");
        let got = resolve(
            PathBuf::from("/tmp/ignored"),
            Some(target.to_string_lossy().into_owned()),
        )
        .unwrap();
        assert_eq!(got, target);
        assert!(target.is_dir());
    }

    #[test]
    fn relative_env_is_rejected() {
        let err = resolve(PathBuf::from("/tmp/x"), Some("relative/profile".into()));
        assert!(err.is_err());
    }

    #[test]
    fn probe_lines_append_without_truncating() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/probe.log");
        append_line(&path, "one").unwrap();
        append_line(&path, "two").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "one\ntwo\n");
    }
}
