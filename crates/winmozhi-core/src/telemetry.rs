use crate::models::LocalPreferences;
use serde::Serialize;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;
use ureq::Agent;

const HEARTBEAT_URL: &str = "https://winmozhi.com/api/heartbeat";

#[derive(Serialize)]
struct HeartbeatPayload<'a> {
    id: &'a str,
    version: &'a str,
    os: &'a str,
}

/// Starts a lightweight background thread that pings `winmozhi.com/api/heartbeat`
/// on startup and every 5 minutes using only an anonymous random install UUID.
pub fn start_heartbeat_loop(prefs: Arc<RwLock<LocalPreferences>>) {
    thread::Builder::new()
        .name("winmozhi-heartbeat".to_string())
        .spawn(move || {
            let config = Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(3)))
                .build();
            let agent: Agent = config.into();

            loop {
                let (allowed, id) = prefs
                    .read()
                    .map(|p| (p.allow_telemetry, p.install_id.clone()))
                    .unwrap_or((false, String::new()));

                if allowed && !id.is_empty() {
                    let payload = HeartbeatPayload {
                        id: &id,
                        version: env!("CARGO_PKG_VERSION"),
                        os: "windows",
                    };
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = agent
                            .post(HEARTBEAT_URL)
                            .header("Content-Type", "application/json")
                            .header("User-Agent", "Winmozhi/2.0 (Windows)")
                            .send(json.as_str());
                    }
                }

                thread::sleep(Duration::from_secs(300)); // Every 5 minutes
            }
        })
        .ok();
}