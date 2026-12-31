//! "Why is there no video?": the checks behind the troubleshooting screen.

use crate::live::{self, LiveRuntime};
use crate::offline;
use crate::station::State;
use crate::wyze::Camera;
use serde::Serialize;
use std::net::IpAddr;
use std::time::Duration;

#[derive(Serialize)]
pub struct Check {
    label: &'static str,
    /// Nothing for facts that are neither good nor bad.
    ok: Option<bool>,
    detail: String,
}

fn check(label: &'static str, ok: impl Into<Option<bool>>, detail: impl Into<String>) -> Check {
    Check { label, ok: ok.into(), detail: detail.into() }
}

pub fn run(camera: &Camera, runtime: Option<&LiveRuntime>) -> Vec<Check> {
    let mut checks = Vec::new();
    let address: Option<IpAddr> = camera.ip.parse().ok();
    checks.push(match address {
        Some(ip) if offline::is_local(ip) => check("Address", true, format!("{ip}, on a local network")),
        Some(ip) => check("Address", false, format!("{ip} is not on a local network")),
        None => check("Address", false, "The account has no address for this camera"),
    });
    if camera.p2p_id.is_empty() || camera.enr.is_empty() {
        let detail = "There is no key for this camera, so this app can't connect to it";
        checks.push(check("Connection key", false, detail));
        return checks;
    }
    checks.push(check("Connection key", true, "Available"));
    if !offline::is_on() {
        let detail = if camera.online { "Online" } else { "Offline" };
        checks.push(check("Status from the cloud", camera.online, detail));
    }
    let health = runtime.and_then(|r| r.health().into_iter().find(|h| h.mac == camera.mac));
    let Some(health) = health else {
        checks.push(check("Video", false, "Live video is not running"));
        return checks;
    };
    if health.state != State::Live {
        // A camera answers this even when it refuses another viewer.
        let found = wyze_p2p::tutk::find_on_lan(&live::target_of(camera), Duration::from_secs(4));
        checks.push(match found {
            Ok(at) if Some(at.ip()) == address => check("Answers on your network", true, "Yes"),
            Ok(at) => check("Answers on your network", true, format!("Yes, at {}", at.ip())),
            Err(_) => check(
                "Answers on your network",
                false,
                "No. Check that it has power and is on the same network as this computer",
            ),
        });
    }
    checks.push(match (health.state, health.retry_in_ms) {
        (State::Live, _) => {
            let detail = format!(
                "{} × {}, {:.0} pictures a second, {:.0} kbit/s",
                health.width, health.height, health.fps, health.kbps
            );
            check("Video", true, detail)
        }
        (State::Connecting, _) => check("Video", None, "Connecting"),
        (State::Retrying, wait) => {
            let seconds = wait.unwrap_or(0).div_ceil(1000);
            check("Video", false, format!("Trying again in {seconds} s"))
        }
    });
    if let Some(err) = health.last_error {
        checks.push(check("Last problem", None, err));
    }
    checks.push(check("Reconnections", None, health.reconnects.to_string()));
    checks
}
