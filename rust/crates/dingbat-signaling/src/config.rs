//! Settings from the environment, read once at start.

use std::collections::HashSet;
use std::time::Duration;

pub struct OAuth {
    pub client_id: String,
    pub secret: String,
    pub token_url: String,
}

pub struct Config {
    /// SIGNAL_STATS=1: the live room count in the health line (tests only:
    /// a live count is a gift to anyone probing).
    pub stats: bool,
    /// SIGNAL_MIN_CLIENT: the oldest rendezvous `v` served; 0 serves all.
    pub min_client: i64,
    /// SIGNAL_NOTE_TTL_MS: how long a goodbye note is kept.
    pub note_ttl: Duration,
    /// SIGNAL_ALLOWED_ORIGINS, lower-cased; empty allows every Origin.
    pub allowed_origins: HashSet<Vec<u8>>,
    /// The Drive token broker, when GOOGLE_OAUTH_CLIENT_ID and a secret are set.
    pub oauth: Option<OAuth>,
}

fn env(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.to_string_lossy().into_owned())
}

impl Config {
    pub fn from_env() -> Config {
        let int = |key: &str| env(key).and_then(|v| v.parse::<i64>().ok());
        // Ten years stands in for "for good" without overflowing an Instant.
        let note_ttl = Duration::from_millis(int("SIGNAL_NOTE_TTL_MS").unwrap_or(600_000).clamp(0, 315_360_000_000) as u64);
        let allowed_origins = env("SIGNAL_ALLOWED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|p| p.trim().to_ascii_lowercase().into_bytes())
            .filter(|p| !p.is_empty())
            .collect();
        let client_id = env("GOOGLE_OAUTH_CLIENT_ID").unwrap_or_default();
        let mut secret = env("GOOGLE_OAUTH_CLIENT_SECRET").unwrap_or_default();
        if secret.is_empty() {
            if let Some(Ok(s)) = env("GOOGLE_OAUTH_CLIENT_SECRET_FILE").filter(|f| !f.is_empty()).map(std::fs::read) {
                secret = String::from_utf8_lossy(s.trim_ascii()).into_owned();
            }
        }
        let token_url = env("GOOGLE_OAUTH_TOKEN_URL").unwrap_or_else(|| "https://oauth2.googleapis.com/token".into());
        let oauth = (!client_id.is_empty() && !secret.is_empty()).then_some(OAuth { client_id, secret, token_url });
        Config {
            stats: env("SIGNAL_STATS").as_deref() == Some("1"),
            min_client: int("SIGNAL_MIN_CLIENT").unwrap_or(0),
            note_ttl,
            allowed_origins,
            oauth,
        }
    }

    /// An Origin header may proceed (an empty list allows every one).
    pub fn origin_allowed(&self, origin: &[u8]) -> bool {
        self.allowed_origins.is_empty() || self.allowed_origins.contains(&origin.to_ascii_lowercase())
    }
}
