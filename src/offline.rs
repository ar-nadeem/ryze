//! Local-network-only mode.
//!
//! Video never needs the internet: only signing in, the camera list and cloud
//! events do. So the last camera list is kept here, closed to other users of
//! the computer (on Windows also encrypted) because it holds the stream keys,
//! and while the mode is on `allow_internet` stops every request to Wyze before it is made.

use crate::platform::{data_folder, secret, write_private};
use crate::wyze::Camera;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn set(on: bool) {
    OFFLINE.store(on, Ordering::SeqCst);
}

pub fn is_on() -> bool {
    OFFLINE.load(Ordering::SeqCst)
}

/// Every internet request asks here first.
pub fn allow_internet() -> Result<(), String> {
    if is_on() {
        return Err("Offline mode is on, so this isn't available".to_string());
    }
    Ok(())
}

pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_local(IpAddr::V4(v4)),
            None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}

fn cache_path() -> PathBuf {
    data_folder().join("cameras.dat")
}

pub fn remember(cameras: &[Camera]) -> Result<(), String> {
    write(&cache_path(), cameras)
}

pub fn recall() -> Option<Vec<Camera>> {
    read(&cache_path())
}

/// Signing out removes the keys too.
pub fn forget() {
    let _ = std::fs::remove_file(cache_path());
}

fn write(path: &Path, cameras: &[Camera]) -> Result<(), String> {
    let mut cameras = cameras.to_vec();
    for camera in &mut cameras {
        // Signed links to pictures expire, and offline they can't be opened.
        camera.thumbnail_url.clear();
    }
    let plain = serde_json::to_vec(&cameras).map_err(|e| e.to_string())?;
    let sealed = secret::protect(&plain).ok_or("This computer could not encrypt the camera list")?;
    write_private(path, &sealed)
}

fn read(path: &Path) -> Option<Vec<Camera>> {
    let plain = secret::unprotect(&std::fs::read(path).ok()?)?;
    let mut cameras: Vec<Camera> = serde_json::from_slice(&plain).ok()?;
    for camera in &mut cameras {
        // Only the video connection can tell now, so let it try.
        camera.online = true;
    }
    (!cameras.is_empty()).then_some(cameras)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_list_survives_encrypted() {
        let path = std::env::temp_dir().join(format!("ryze-offline-{}.dat", std::process::id()));
        let camera: Camera = serde_json::from_value(serde_json::json!({
            "mac": "M", "nickname": "Porch", "product_model": "X", "product_type": "Camera",
            "firmware_ver": "1", "ip": "192.168.1.9", "p2p_id": "UID", "p2p_type": "4",
            "enr": "made-up-key", "online": false, "conn_state": "0",
            "thumbnail_url": "https://x/y", "thumbnail_ts": 0, "dtls": true,
        }))
        .unwrap();
        write(&path, &[camera]).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(cfg!(unix) || !raw.windows(11).any(|w| w == b"made-up-key"));
        let back = read(&path).unwrap();
        assert_eq!((back[0].enr.as_str(), back[0].online), ("made-up-key", true));
        assert!(back[0].thumbnail_url.is_empty());
        std::fs::write(&path, b"damaged").unwrap();
        assert!(read(&path).is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn only_home_addresses_are_local() {
        let local = |s: &str| is_local(s.parse().unwrap());
        for ip in ["192.168.1.2", "10.0.0.1", "172.16.9.9", "169.254.1.1", "127.0.0.1", "fd00::1", "fe80::1"] {
            assert!(local(ip), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!local(ip), "{ip}");
        }
    }
}
