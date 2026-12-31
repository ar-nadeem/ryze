//! Notifications on Windows.

use crate::live::lock;
use crate::{settings, startup};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// Identifies the app to Windows, which ignores toasts from unknown senders.
const APP_ID: &str = "Ryze.Desktop";

/// Tells Windows the name and icon to put on this app's toasts. A Start menu
/// shortcut would do this too, but there may be none.
fn register_sender() -> std::io::Result<()> {
    let icon = settings::data_folder().join("icon.png");
    let picture = include_bytes!("../../icons/128x128@2x.png");
    if !std::fs::read(&icon).is_ok_and(|there| there == picture) {
        std::fs::create_dir_all(settings::data_folder())?;
        std::fs::write(&icon, picture)?;
    }
    let path = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?;
    key.set_value("DisplayName", &"Ryze")?;
    key.set_value("IconUri", &icon.as_os_str())
}

/// Escapes text for XML and drops the control characters it cannot hold.
fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\t' => out.push(' '),
            c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

fn toast_xml(title: &str, body: &str, sound: bool) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"{}\"/></toast>",
        xml_text(title),
        xml_text(body),
        !sound,
    )
}

pub fn show_toast(app: &AppHandle, title: &str, body: &str, sound: bool) -> Result<(), String> {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        if let Err(err) = register_sender() {
            eprintln!("failed to register for notifications: {err}");
        }
    });
    let app = app.clone();
    let show = || -> windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, body, sound)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            startup::show_window(&app);
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
        keep(toast);
        Ok(())
    };
    show().map_err(|err| err.message())
}

/// Holds on to recent toasts, because a dropped one may stop reporting clicks.
fn keep(toast: ToastNotification) {
    static RECENT: Mutex<VecDeque<ToastNotification>> = Mutex::new(VecDeque::new());
    let mut recent = lock(&RECENT);
    recent.push_back(toast);
    if recent.len() > 20 {
        recent.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_text_is_escaped() {
        let xml = toast_xml("Tom & <Jerry>", "a\u{7}b\nc", false);
        assert!(xml.contains("<text>Tom &amp; &lt;Jerry&gt;</text><text>ab c</text>"));
        assert!(xml.contains("silent=\"true\""));
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(xml)).unwrap();
    }
}
