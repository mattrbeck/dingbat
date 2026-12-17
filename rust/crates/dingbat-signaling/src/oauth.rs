//! The Drive token broker's calls to Google, through the system curl so the
//! binary stays TLS-free. Stateless: the refresh token lives on the client.
//! The secret lives only here, but this broker refreshes any token sent with
//! an allowed Origin (a header any non-browser can set): a stolen one works.

use crate::config::OAuth;
use crate::hub::{get_int, get_str, json_string};
use serde_json::Value;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const CURL_TIMEOUT_SECS: u64 = 10;

/// What curl may speak: https, or plain http to a token URL on this host
/// (the tests' stand-in for Google).
fn proto(url: &str) -> &'static str {
    if url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:") { "=http" } else { "=https" }
}

pub async fn refresh(g: &OAuth, refresh_token: &str) -> (&'static str, String) {
    let form = form_encode(&[
        ("grant_type", "refresh_token"),
        ("client_id", &g.client_id),
        ("client_secret", &g.secret),
        ("refresh_token", refresh_token),
    ]);
    broker(g, form, false).await
}

pub async fn exchange(g: &OAuth, code: &str, verifier: &str, redirect: &str) -> (&'static str, String) {
    let mut fields = vec![
        ("grant_type", "authorization_code"),
        ("client_id", &g.client_id),
        ("client_secret", &g.secret),
        ("code", code),
        ("redirect_uri", redirect),
    ];
    if !verifier.is_empty() {
        fields.push(("code_verifier", verifier));
    }
    broker(g, form_encode(&fields), true).await
}

/// Google's reply cut down to what the client needs, under the status the
/// client acts on: 200, 400 (the grant is dead: drop the refresh token) or 502.
async fn broker(g: &OAuth, form: String, keep_refresh: bool) -> (&'static str, String) {
    let raw = curl_post(&g.token_url, &form).await;
    let (body, status) = raw.rsplit_once('\n').unwrap_or(("", "000"));
    let j = serde_json::from_str::<Value>(body).ok().filter(Value::is_object);
    match (status.trim(), &j) {
        ("200", Some(j)) if !get_str(j, "access_token").is_empty() => {
            let mut o = format!(
                r#"{{"access_token":{},"expires_in":{}"#,
                json_string(get_str(j, "access_token")),
                get_int(j, "expires_in", 3600)
            );
            if keep_refresh && !get_str(j, "refresh_token").is_empty() {
                o.push_str(&format!(r#","refresh_token":{}"#, json_string(get_str(j, "refresh_token"))));
            }
            o.push('}');
            ("200 OK", o)
        }
        ("400" | "401", Some(j)) => {
            let err = j.get("error").and_then(Value::as_str).unwrap_or("invalid_grant");
            ("400 Bad Request", format!(r#"{{"error":{}}}"#, json_string(err)))
        }
        _ => ("502 Bad Gateway", r#"{"error":"upstream"}"#.to_string()),
    }
}

/// %-encodes all but the unreserved characters.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn form_encode(fields: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = fields.iter().map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v))).collect();
    pairs.join("&")
}

/// Killed if the request is dropped (the connection's deadline) while curl runs.
struct Curl(Child);

impl Drop for Curl {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// POSTs a form; the secret goes in on stdin, never on the command line
/// (argv is world-readable). curl's output with the HTTP status on the last
/// line ("000" when Google was never reached).
async fn curl_post(url: &str, form: &str) -> String {
    let run = async {
        let (mut reader, writer) = io::pipe()?;
        let mut curl = Curl(
            // -q first: no ~/.curlrc; https only, redirects included; none
            // of the server's environment (the secret may be in it, and
            // proxy settings would reroute the call).
            Command::new("curl")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()))
                .args(["-q", "--proto", proto(url), "--proto-redir", proto(url)])
                .args(["-sS", "--max-time", &CURL_TIMEOUT_SECS.to_string()])
                .args(["-H", "Content-Type: application/x-www-form-urlencoded", "--data-binary", "@-"])
                .args(["-w", "\n%{http_code}", url])
                .stdin(Stdio::piped())
                .stdout(writer.try_clone()?)
                .stderr(writer)
                .spawn()?,
        );
        let mut stdin = curl.0.stdin.take().expect("piped");
        stdin.write_all(form.as_bytes())?;
        drop(stdin);
        // Polled, not waited on: the server keeps serving while curl runs.
        let mut waited = Duration::ZERO;
        while curl.0.try_wait()?.is_none() {
            if waited > Duration::from_secs(CURL_TIMEOUT_SECS + 5) {
                break; // dropping `curl` kills it
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            waited += Duration::from_millis(20);
        }
        drop(curl);
        let mut out = Vec::new();
        reader.read_to_end(&mut out)?;
        io::Result::Ok(String::from_utf8_lossy(&out).into_owned())
    };
    run.await.unwrap_or_else(|_| "\n000".to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn curl_speaks_https_except_to_this_host() {
        assert_eq!(super::proto("https://oauth2.googleapis.com/token"), "=https");
        assert_eq!(super::proto("http://oauth2.googleapis.com/token"), "=https");
        assert_eq!(super::proto("http://127.0.0.1:9/token"), "=http");
        assert_eq!(super::proto("http://127.0.0.1.evil.example/token"), "=https");
    }

    use super::*;

    #[test]
    fn form() {
        assert_eq!(form_encode(&[("a b", "x/y=1&é"), ("k", "~._-")]), "a%20b=x%2Fy%3D1%26%C3%A9&k=~._-");
    }
}
