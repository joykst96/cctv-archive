//! 알림. 정해진 주소로 글을 POST한다(ntfy, Discord, Slack 등).
//!
//! 전송은 `curl`에 맡긴다. TLS 라이브러리를 들이면 지금 있는 의존성을 다 합친 것보다 크다.
//! 주소를 아는 사람은 누구나 알림을 보낼 수 있으므로 인자로 넘기지 않는다(`ps`에 보인다).

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

pub struct Target {
    pub url: String,
    /// 있으면 `{"이 이름": "글"}`로, 없으면 글 그대로 보낸다.
    pub json_key: Option<String>,
}

#[derive(Clone)]
pub struct Notifier(Option<Arc<Target>>);

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn curl_config(target: &Target, message: &str) -> String {
    let (mime, body) = match &target.json_key {
        Some(key) => ("application/json", serde_json::json!({ key: message }).to_string()),
        None => ("text/plain; charset=utf-8", message.to_string()),
    };
    // data-raw는 맨 앞의 `@`를 파일 이름으로 읽지 않는다.
    format!(
        "url = {}\nheader = {}\ndata-raw = {}\n",
        quote(&target.url),
        quote(&format!("Content-Type: {mime}")),
        quote(&body)
    )
}

impl Notifier {
    pub fn new(target: Option<Target>) -> Self {
        Notifier(target.map(Arc::new))
    }

    /// 로그에는 항상 남기고, 받을 곳이 있으면 보낸다. 기다리지 않는다.
    pub fn send(&self, message: &str) {
        eprintln!("[알림] {message}");
        if self.0.is_some() {
            let (this, message) = (self.clone(), message.to_string());
            std::thread::spawn(move || {
                if let Err(e) = this.deliver(&message) {
                    eprintln!("알림을 보내지 못했다: {e}");
                }
            });
        }
    }

    pub fn deliver(&self, message: &str) -> Result<(), String> {
        let target = self.0.as_ref().ok_or("CCTV_NOTIFY_URL_FILE이 없다")?;
        let mut curl = Command::new("curl")
            .args(["--disable", "--silent", "--show-error", "--fail", "--globoff"])
            .args(["--proto", "=http,https", "--max-time", "20", "--retry", "3"])
            .args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }, "--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl: {e}"))?;
        let config = curl_config(target, &format!("CCTV: {message}"));
        curl.stdin.take().unwrap().write_all(config.as_bytes()).map_err(|e| e.to_string())?;
        let out = curl.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 글에 섞인 따옴표나 줄바꿈이 curl의 다른 옵션으로 읽히면 안 된다.
    #[test]
    fn message_cannot_add_curl_options() {
        let t = Target { url: "https://example.test/x".into(), json_key: None };
        let config = curl_config(&t, "a\"\noutput = \"/etc/passwd\\");
        assert_eq!(config.lines().count(), 3, "{config}");
        assert!(config.ends_with("data-raw = \"a\\\"\\noutput = \\\"/etc/passwd\\\\\"\n"), "{config}");
    }
}
