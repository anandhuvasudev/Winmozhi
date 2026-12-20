use std::sync::OnceLock;
use std::time::Duration;
use ureq::Agent;

pub struct GoogleOnlineEngine {
    agent: OnceLock<Agent>,
}

impl GoogleOnlineEngine {
    pub fn new() -> Self {
        Self { agent: OnceLock::new() }
    }

    pub fn get_suggestions(&self, manglish: &str) -> Vec<String> {
        let trimmed = manglish.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }

        let encoded = percent_encode(trimmed);
        let url = format!(
            "https://inputtools.google.com/request?text={encoded}&itc=ml-t-i0-und&num=7&cp=0&cs=1&ie=utf-8&oe=utf-8"
        );

        // Avoid constructing a network/TLS client until the online engine is used.
        let agent = self.agent.get_or_init(|| {
            Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).build().into()
        });
        let Ok(mut resp) = agent
            .get(&url)
            .header("User-Agent", "Winmozhi/1.0 (Windows NT 10.0; Win64; x64)")
            .call()
        else {
            return Vec::new();
        };

        let Ok(body) = resp.body_mut().read_to_string() else {
            return Vec::new();
        };

        parse_google_input_tools_json(&body)
    }
}

impl Default for GoogleOnlineEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Parses `["SUCCESS", [["input", ["cand1", "cand2", ...], ...]]]`
pub fn parse_google_input_tools_json(body: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };

    if val.get(0).and_then(|v| v.as_str()) != Some("SUCCESS") {
        return Vec::new();
    }

    let Some(cands) = val
        .get(1)
        .and_then(|v| v.get(0))
        .and_then(|v| v.get(1))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    cands.iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
