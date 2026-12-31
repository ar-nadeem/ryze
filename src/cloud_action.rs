//! Switching a camera off and on and restarting it, which goes through the
//! cloud: the cameras themselves have no command for it.

use crate::controls::CloudAction;
use crate::offline;
use crate::wyze::{FetchError, Tokens, api_payload, api_post_to};
use reqwest::blocking::Client;
use serde_json::{Map, Value, json};

const RUN_ACTION_URL: &str = "https://api.wyzecam.com/app/v2/auto/run_action";

/// `client` has to come from `make_client`. Success means that the cloud took
/// the order; the camera follows some seconds later. After `TokenExpired`,
/// refresh the tokens and try once more.
pub fn run_action(
    client: &Client,
    tokens: &Tokens,
    mac: &str,
    model: &str,
    action: CloudAction,
) -> Result<(), FetchError> {
    // Offline mode may have been switched on since the client was made.
    offline::allow_internet().map_err(FetchError::Other)?;
    run_action_at(RUN_ACTION_URL, client, tokens, mac, model, action)
}

fn run_action_at(
    url: &str,
    client: &Client,
    tokens: &Tokens,
    mac: &str,
    model: &str,
    action: CloudAction,
) -> Result<(), FetchError> {
    let body = body(tokens, mac, model, action);
    api_post_to(client, url, &body).map(|_| ())
}

fn body(
    tokens: &Tokens,
    mac: &str,
    model: &str,
    action: CloudAction,
) -> Map<String, Value> {
    let mut body = api_payload(&tokens.access_token);
    for (key, value) in [
        ("provider_key", json!(model)),
        ("action_key", json!(action.name())),
        ("instance_id", json!(mac)),
        ("action_params", json!({})),
        ("custom_string", json!("")),
    ] {
        body.insert(key.to_string(), value);
    }
    body
}

/// Whether a camera in the answer of get_object_list is switched off, which is
/// `device_params.power_switch`: 1 is on and 0 is off.
pub fn is_off(device: &Value) -> Option<bool> {
    let power = device.get("device_params")?.get("power_switch")?;
    match power.as_i64().or_else(|| power.as_str()?.trim().parse().ok())? {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// Answers one request, and gives back its first line, headers and body.
    fn serve(status: &str, answer: &str) -> (String, thread::JoinHandle<(String, String, Value)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/app/v2/auto/run_action", listener.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        );
        let server = thread::spawn(move || {
            let mut stream = BufReader::new(listener.accept().unwrap().0);
            let mut first = String::new();
            stream.read_line(&mut first).unwrap();
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                stream.read_line(&mut headers).unwrap();
            }
            let headers = headers.to_lowercase();
            let length = headers.split("content-length: ").nth(1).unwrap().lines().next().unwrap();
            let mut body = vec![0; length.parse().unwrap()];
            stream.read_exact(&mut body).unwrap();
            stream.get_mut().write_all(answer.as_bytes()).unwrap();
            (first.trim().to_string(), headers, serde_json::from_slice(&body).unwrap())
        });
        (url, server)
    }

    fn run(url: &str, action: CloudAction) -> Result<(), FetchError> {
        let tokens = Tokens {
            access_token: "made-up-token".to_string(),
            refresh_token: String::new(),
            user_id: String::new(),
        };
        // Not `make_client`, so that nothing depends on the mode of the app.
        let client = Client::builder().no_proxy().build().unwrap();
        run_action_at(url, &client, &tokens, "AABB01", "HL_CAM4", action)
    }

    #[test]
    fn sends_the_order() {
        for (action, name) in [
            (CloudAction::PowerOff, "power_off"),
            (CloudAction::PowerOn, "power_on"),
            (CloudAction::Restart, "restart"),
        ] {
            let (url, server) = serve("200 OK", r#"{"code":"1","msg":"SUCCESS","data":{}}"#);
            assert!(run(&url, action).is_ok());
            let (first, headers, mut body) = server.join().unwrap();
            assert_eq!(first, "POST /app/v2/auto/run_action HTTP/1.1");
            assert!(headers.contains("content-type: application/json"));
            assert!(headers.contains("user-agent: ryze/"));
            let time = body.as_object_mut().unwrap().remove("ts").unwrap();
            assert!(time.as_i64().unwrap() > 1_600_000_000_000);
            assert_eq!(
                body,
                json!({
                    "sc": "wyze_developer_api",
                    "sv": "wyze_developer_api",
                    "app_ver": "wyze_developer_api",
                    "app_version": "wyze_developer_api",
                    "access_token": "made-up-token",
                    "phone_id": "wyze_developer_api",
                    "provider_key": "HL_CAM4",
                    "action_key": name,
                    "instance_id": "AABB01",
                    "action_params": {},
                    "custom_string": "",
                })
            );
        }
        assert_eq!(RUN_ACTION_URL, "https://api.wyzecam.com/app/v2/auto/run_action");
    }

    #[test]
    fn tells_an_old_token_from_a_refusal() {
        for (status, answer, expired) in [
            ("200 OK", r#"{"code":"2001","msg":"AccessTokenError"}"#, true),
            ("401 Unauthorized", "{}", true),
            ("200 OK", r#"{"code":"3019","msg":"DeviceIsOffline"}"#, false),
            ("500 Internal Server Error", "oops", false),
            ("200 OK", "not json", false),
        ] {
            let (url, server) = serve(status, answer);
            match run(&url, CloudAction::Restart) {
                Err(FetchError::TokenExpired(_)) => assert!(expired, "{answer}"),
                Err(FetchError::Other(why)) => assert!(!expired && !why.is_empty(), "{answer}"),
                Ok(()) => panic!("{answer}"),
            }
            server.join().unwrap();
        }
    }

    /// The only test that touches the switch, which all tests share.
    #[test]
    fn offline_mode_refuses() {
        // Wyze's name leads to this PC here, whatever happens.
        let nowhere = ([127, 0, 0, 1], 1).into();
        let client = Client::builder().no_proxy().resolve("api.wyzecam.com", nowhere);
        let client = client.build().unwrap();
        let tokens = Tokens {
            access_token: String::new(),
            refresh_token: String::new(),
            user_id: String::new(),
        };
        offline::set(true);
        let made = crate::wyze::make_client();
        let run = run_action(&client, &tokens, "M", "HL_CAM4", CloudAction::PowerOff);
        offline::set(false);
        assert!(made.is_err());
        assert!(matches!(run, Err(FetchError::Other(why)) if why.contains("Offline mode")));
    }

    #[test]
    fn reads_the_power_switch() {
        let device = |power: Value| json!({ "device_params": { "power_switch": power } });
        assert_eq!(is_off(&device(json!(0))), Some(true));
        assert_eq!(is_off(&device(json!(1))), Some(false));
        assert_eq!(is_off(&device(json!("0"))), Some(true));
        for unknown in [device(json!(7)), device(Value::Null), json!({ "device_params": {} }), json!({})] {
            assert_eq!(is_off(&unknown), None);
        }
    }

    /// Restarts the one camera with the name in `RYZE_PROBE_CAMERA`.
    #[test]
    #[ignore = "restarts a real camera"]
    fn probe_restart() {
        let name = std::env::var("RYZE_PROBE_CAMERA").expect("no camera named");
        let saved = crate::session::load().expect("not signed in");
        let tokens = Tokens {
            access_token: saved.access_token,
            refresh_token: String::new(),
            user_id: saved.user_id,
        };
        let client = crate::wyze::make_client().unwrap();
        let cameras = crate::wyze::fetch_cameras(&client, &tokens).ok().unwrap();
        let named: Vec<_> = cameras.iter().filter(|c| c.nickname.trim() == name).collect();
        let [camera] = named[..] else { panic!("{} cameras have that name", named.len()) };
        let model = &camera.product_model;
        let result = run_action(&client, &tokens, &camera.mac, model, CloudAction::Restart);
        println!("{model}: taken {}", result.is_ok());
        assert!(result.is_ok());
    }
}
