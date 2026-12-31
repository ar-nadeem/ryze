use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use md5::{Digest, Md5};
use reqwest::blocking::Client;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const AUTH_API_BASE: &str = "https://auth-prod.api.wyze.com";
/// Where people make the key that signing in takes.
pub const KEY_PAGE: &str = "https://developer-api-console.wyze.com/#/apikey/view";
pub const API_BASE: &str = "https://api.wyzecam.com";
/// What Wyze has programs with an API key send in place of an app's own values.
const DEVELOPER: &str = "wyze_developer_api";
/// Ryze says who it is.
pub const USER_AGENT: &str = concat!("ryze/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: String,
}

#[derive(Clone, Debug)]
pub struct TokenClaims {
    pub user_id: String,
    pub email: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Camera {
    pub mac: String,
    pub nickname: String,
    pub product_model: String,
    pub product_type: String,
    pub firmware_ver: String,
    pub ip: String,
    pub p2p_id: String,
    pub p2p_type: String,
    pub enr: String,
    pub online: bool,
    pub conn_state: String,
    pub thumbnail_url: String,
    pub thumbnail_ts: i64,
    pub dtls: bool,
    /// Whether the owner switched the camera off, if the cloud said so. The
    /// list that offline mode kept may not have it yet.
    #[serde(default)]
    pub switched_off: Option<bool>,
}

pub enum FetchError {
    TokenExpired(String),
    Other(String),
}

pub fn now_ms() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}

pub fn value_as_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub fn value_as_i64(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

/// Everything that talks to Wyze gets its client here, so this is where
/// offline mode says no.
pub fn make_client() -> Result<Client, String> {
    crate::offline::allow_internet()?;
    Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

fn parse_login_response(response: reqwest::blocking::Response) -> Result<Value, String> {
    let status = response.status();
    let text = response.text().map_err(|e| e.to_string())?;
    let parsed = serde_json::from_str::<Value>(&text).ok();
    if status.is_success() {
        return parsed.ok_or_else(|| format!("HTTP {} returned invalid JSON", status.as_u16()));
    }
    if let Some(value) = parsed {
        let error = value_as_string(value.get("error"));
        let description = value_as_string(value.get("error_description"));
        if !error.is_empty() && !description.is_empty() {
            return Err(format!("{}: {}", error, description));
        }
        if !description.is_empty() {
            return Err(description);
        }
        if !error.is_empty() {
            return Err(error);
        }
        let msg = value_as_string(value.get("description"));
        if !msg.is_empty() {
            return Err(msg);
        }
    }
    Err(format!("HTTP {}: {}", status.as_u16(), text.chars().take(300).collect::<String>()))
}

fn tokens_from_value(value: &Value) -> Option<Tokens> {
    let source = value
        .get("data")
        .filter(|d| d.get("access_token").is_some())
        .unwrap_or(value);
    let access = value_as_string(source.get("access_token"));
    if access.is_empty() {
        return None;
    }
    let refresh = value_as_string(source.get("refresh_token"));
    let user_id = value_as_string(source.get("user_id"));
    Some(Tokens {
        access_token: access,
        refresh_token: refresh,
        user_id,
    })
}

/// What signing in takes. Never saved: only the tokens it leads to are.
#[derive(Clone)]
pub struct KeyLogin {
    pub email: String,
    password_hash: String,
    key_id: String,
    api_key: String,
}

impl KeyLogin {
    pub fn new(email: &str, password: &str, key_id: &str, api_key: &str) -> Self {
        Self {
            email: email.trim().to_string(),
            password_hash: hash_password(password),
            key_id: key_id.trim().to_string(),
            api_key: api_key.trim().to_string(),
        }
    }

    fn post(&self, client: &Client, url: String, body: &Value) -> Result<Value, String> {
        let response = client
            .post(url)
            .header("keyid", &self.key_id)
            .header("apikey", &self.api_key)
            .header("User-Agent", USER_AGENT)
            .json(body)
            .send()
            .map_err(|e| format!("Network error: {}", e.without_url()))?;
        parse_login_response(response)
    }
}

fn md5_hex(text: &str) -> String {
    format!("{:x}", Md5::digest(text.as_bytes()))
}

/// Wyze only takes the password hashed three times over.
fn hash_password(password: &str) -> String {
    (0..3).fold(password.to_string(), |text, _| md5_hex(&text))
}

/// Where the code of an account with two-step verification comes from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeFrom {
    App,
    Sms,
    Email,
}

impl CodeFrom {
    const ALL: [Self; 3] = [Self::App, Self::Sms, Self::Email];

    fn wyze_name(self) -> &'static str {
        match self {
            Self::App => "TotpVerificationCode",
            Self::Sms => "PrimaryPhone",
            Self::Email => "Email",
        }
    }
}

/// A sign-in that needs a code to go on.
#[derive(Clone, Debug)]
pub struct CodeRequest {
    pub from: CodeFrom,
    /// The authenticator app, or the session that messages are sent for.
    session: String,
    user_id: String,
    /// What the code belongs to: the app, or the message that was sent last.
    verification_id: String,
}

pub enum Login {
    Done(Tokens),
    NeedsCode(CodeRequest),
}

/// Signs in with a key from Wyze's developer console, which goes along with
/// the email address and password and does not replace them. If the account
/// wants a code that has to be sent, `send_code` comes next.
pub fn login_with_key(client: &Client, login: &KeyLogin) -> Result<Login, String> {
    login_at(client, AUTH_API_BASE, login, None)
}

/// The same with the code that was asked for.
pub fn login_with_code(client: &Client, login: &KeyLogin, request: &CodeRequest, code: &str) -> Result<Tokens, String> {
    match login_at(client, AUTH_API_BASE, login, Some((request, code)))? {
        Login::Done(tokens) => Ok(tokens),
        Login::NeedsCode(_) => Err("That code was not accepted".to_string()),
    }
}

fn login_at(client: &Client, base: &str, login: &KeyLogin, code: Option<(&CodeRequest, &str)>) -> Result<Login, String> {
    let mut body = serde_json::json!({ "email": login.email, "password": login.password_hash });
    if let Some((request, code)) = code {
        body["mfa_type"] = request.from.wyze_name().into();
        body["verification_id"] = request.verification_id.as_str().into();
        body["verification_code"] = code.trim().into();
    }
    read_login(&login.post(client, format!("{base}/api/user/login"), &body)?)
}

fn read_login(value: &Value) -> Result<Login, String> {
    if let Some(mut tokens) = tokens_from_value(value) {
        if tokens.user_id.is_empty()
            && let Some(claims) = decode_token_claims(&tokens.access_token)
        {
            tokens.user_id = claims.user_id;
        }
        return Ok(Login::Done(tokens));
    }
    let names = |value: Option<&Value>| -> Vec<String> {
        value.and_then(Value::as_array).into_iter().flatten().map(|v| value_as_string(Some(v))).collect()
    };
    let options = names(value.get("mfa_options"));
    if options.is_empty() {
        return Err("The reply did not contain an access token".to_string());
    }
    let offered = |from: &CodeFrom| options.iter().any(|name| name.eq_ignore_ascii_case(from.wyze_name()));
    let details = value.get("mfa_details");
    let preferred = value_as_string(details.and_then(|d| d.get("primary_option")));
    let from = CodeFrom::ALL
        .into_iter()
        .filter(offered)
        .min_by_key(|from| !preferred.eq_ignore_ascii_case(from.wyze_name()))
        .ok_or_else(|| format!("This account asks for a kind of verification that Ryze doesn't know: {}", options.join(", ")))?;
    let session = match from {
        CodeFrom::App => value_as_string(value.pointer("/mfa_details/totp_apps/0/app_id")),
        CodeFrom::Sms => value_as_string(value.get("sms_session_id")),
        CodeFrom::Email => value_as_string(value.get("email_session_id")),
    };
    Ok(Login::NeedsCode(CodeRequest {
        from,
        verification_id: session.clone(),
        session,
        user_id: value_as_string(value.get("user_id")),
    }))
}

/// Has a code sent by text message or email. An app makes its own.
pub fn send_code(client: &Client, login: &KeyLogin, request: &mut CodeRequest) -> Result<(), String> {
    send_code_at(client, AUTH_API_BASE, login, request)
}

fn send_code_at(client: &Client, base: &str, login: &KeyLogin, request: &mut CodeRequest) -> Result<(), String> {
    let path = match request.from {
        CodeFrom::App => return Ok(()),
        CodeFrom::Sms => "/user/login/sendSmsCode?mfaPhoneType=Primary&",
        CodeFrom::Email => "/v2/user/login/sendEmailCode?",
    };
    let url = format!("{base}{path}sessionId={}&userId={}", request.session, request.user_id);
    let reply = login
        .post(client, url, &serde_json::json!({}))
        .map_err(|e| format!("The code could not be sent: {e}"))?;
    let id = value_as_string(reply.get("session_id"));
    if id.is_empty() {
        return Err("The code could not be sent".to_string());
    }
    request.verification_id = id;
    Ok(())
}

pub fn decode_token_claims(access_token: &str) -> Option<TokenClaims> {
    let parts: Vec<&str> = access_token.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let mut payload = parts[1].to_string();
    while payload.len() % 4 != 0 {
        payload.push('=');
    }
    let bytes = STANDARD
        .decode(payload.as_bytes())
        .or_else(|_| URL_SAFE_NO_PAD.decode(parts[1].as_bytes()))
        .ok()?;
    let value = serde_json::from_slice::<Value>(&bytes).ok()?;
    let user_id = value_as_string(value.get("user_id"));
    let mut email = value_as_string(value.get("user_name"));
    if email.is_empty() {
        email = value_as_string(value.get("email"));
    }
    Some(TokenClaims { user_id, email })
}

/// What every request holds.
fn developer_payload() -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for name in ["app_ver", "app_version", "phone_id", "sc", "sv"] {
        map.insert(name.to_string(), Value::String(DEVELOPER.to_string()));
    }
    map.insert("ts".to_string(), Value::Number(now_ms().parse::<i64>().unwrap_or_default().into()));
    map
}

pub(crate) fn api_payload(access_token: &str) -> serde_json::Map<String, Value> {
    let mut map = developer_payload();
    map.insert("access_token".to_string(), Value::String(access_token.to_string()));
    map
}

fn parse_legacy_response(response: reqwest::blocking::Response) -> Result<Value, String> {
    let status = response.status();
    let text = response.text().map_err(|e| e.to_string())?;
    let parsed = serde_json::from_str::<Value>(&text).ok();
    if status.is_success() {
        return parsed.ok_or_else(|| format!("HTTP {} returned invalid JSON", status.as_u16()));
    }
    if let Some(value) = parsed {
        let msg = value_as_string(value.get("msg"));
        let code = value_as_string(value.get("code"));
        let error_code = value_as_string(value.get("errorCode"));
        let detail = [msg, value_as_string(value.get("description"))]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| text.chars().take(300).collect());
        if !error_code.is_empty() {
            return Err(format!("{} (errorCode {})", detail, error_code));
        }
        if !code.is_empty() {
            return Err(format!("{} (code {})", detail, code));
        }
        return Err(detail);
    }
    Err(format!("HTTP {}: {}", status.as_u16(), text.chars().take(300).collect::<String>()))
}

pub(crate) fn api_post(client: &Client, path: &str, payload: &serde_json::Map<String, Value>) -> Result<Value, FetchError> {
    api_post_to(client, &format!("{}{}", API_BASE, path), payload)
}

pub(crate) fn api_post_to(client: &Client, url: &str, payload: &serde_json::Map<String, Value>) -> Result<Value, FetchError> {
    let request = client
        .post(url)
        .header("Content-Type", "application/json;charset=utf-8")
        .header("Connection", "keep-alive")
        .header("User-Agent", USER_AGENT);
    let response = request
        .json(payload)
        .send()
        .map_err(|e| FetchError::Other(format!("Network error: {}", e)))?;
    if response.status() == StatusCode::UNAUTHORIZED {
        return Err(FetchError::TokenExpired("HTTP 401".to_string()));
    }
    let value = parse_legacy_response(response).map_err(FetchError::Other)?;
    let code = value_as_string(value.get("code"));
    let msg = value_as_string(value.get("msg"));
    if code == "2001" || msg.to_lowercase().contains("access token") || msg.to_lowercase().contains("token is error") {
        return Err(FetchError::TokenExpired(if msg.is_empty() { code } else { msg }));
    }
    if !code.is_empty() && code != "1" && code != "200" {
        return Err(FetchError::Other(if msg.is_empty() {
            format!("API error code {}", code)
        } else {
            format!("{} (code {})", msg, code)
        }));
    }
    Ok(value)
}

/// Renews the sign-in, the way Wyze documents it for API keys. Tokens last two
/// days, and can be renewed for thirty.
pub fn refresh_tokens(client: &Client, tokens: &Tokens) -> Result<Tokens, String> {
    let mut payload = developer_payload();
    payload.insert("refresh_token".to_string(), Value::String(tokens.refresh_token.clone()));
    match api_post(client, "/app/user/refresh_token", &payload) {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            let access = value_as_string(data.get("access_token"));
            let refresh = value_as_string(data.get("refresh_token"));
            let user_id = {
                let id = value_as_string(data.get("user_id"));
                if id.is_empty() { tokens.user_id.clone() } else { id }
            };
            if access.is_empty() {
                return Err("Refresh response did not include an access token".to_string());
            }
            Ok(Tokens {
                access_token: access,
                refresh_token: if refresh.is_empty() { tokens.refresh_token.clone() } else { refresh },
                user_id,
            })
        }
        Err(FetchError::TokenExpired(msg)) => Err(format!("Refresh token expired: {}", msg)),
        Err(FetchError::Other(msg)) => Err(msg),
    }
}

fn is_camera(model: &str, product_type: &str) -> bool {
    let model_upper = model.to_uppercase();
    let type_lower = product_type.to_lowercase();
    if type_lower.contains("camera") || type_lower.contains("doorbell") {
        return true;
    }
    const CAMERA_MODELS: &[&str] = &[
        "WYZEC1", "WYZEC1-JZ", "WYZE_CAKP2JFUS", "WVOD1", "GW_GC1", "WYZEDB3",
        "WYZECP1_JEF", "HL_CAM4", "HL_CAM3", "HL_CAM3P", "HL_CG6", "HL_CG7",
        "WVOD2", "GW_BP1", "GW_CAM", "HD_DBC", "LD_DBC",
    ];
    if CAMERA_MODELS.iter().any(|m| *m == model_upper) {
        return true;
    }
    model_upper.starts_with("HL_CAM")
        || model_upper.starts_with("WYZEC")
        || model_upper.starts_with("WVOD")
        || model_upper.starts_with("GW_GC")
        || model_upper.starts_with("GW_BP")
        || model_upper.starts_with("GW_BC")
        || model_upper.starts_with("WYZEDB")
}

fn parse_camera(value: &Value) -> Camera {
    let mac = value_as_string(value.get("mac"));
    let nickname = {
        let n = value_as_string(value.get("nickname"));
        if n.is_empty() { "Unnamed camera".to_string() } else { n }
    };
    let product_model = value_as_string(value.get("product_model"));
    let product_type = value_as_string(value.get("product_type"));
    let firmware_ver = value_as_string(value.get("firmware_ver"));
    let conn_state_value = value.get("conn_state");
    let conn_state = value_as_string(conn_state_value);
    let params = value.get("device_params");
    let param_string = |key: &str| -> String {
        let top = value_as_string(value.get(key));
        if top.is_empty() {
            value_as_string(params.and_then(|p| p.get(key)))
        } else {
            top
        }
    };
    let ip = param_string("ip");
    let p2p_id = param_string("p2p_id");
    let p2p_type = param_string("p2p_type");
    let enr = value_as_string(value.get("enr"));
    let thumbnails = params.and_then(|p| p.get("camera_thumbnails"));
    let thumbnail_url = value_as_string(thumbnails.and_then(|t| t.get("thumbnails_url")));
    let thumbnail_ts = value_as_i64(thumbnails.and_then(|t| t.get("thumbnails_ts"))).unwrap_or(0);
    let dtls = value_as_i64(value.get("dtls")) == Some(1)
        || value_as_i64(params.and_then(|p| p.get("dtls"))) == Some(1);
    let p5 = params.and_then(|p| p.get("P5"));
    let online = value_as_i64(conn_state_value) == Some(1)
        || value_as_i64(p5) == Some(1)
        || value_as_string(p5) == "1"
        || conn_state.eq_ignore_ascii_case("true");
    Camera {
        mac,
        nickname,
        product_model,
        product_type,
        firmware_ver,
        ip,
        p2p_id,
        p2p_type,
        enr,
        online,
        conn_state,
        thumbnail_url,
        thumbnail_ts,
        dtls,
        switched_off: crate::cloud_action::is_off(value),
    }
}

pub fn fetch_cameras(client: &Client, tokens: &Tokens) -> Result<Vec<Camera>, FetchError> {
    let value = api_post(client, "/app/v2/home_page/get_object_list", &api_payload(&tokens.access_token))?;
    let device_list = value
        .get("data")
        .and_then(|d| d.get("device_list"))
        .and_then(|l| l.as_array())
        .cloned()
        .unwrap_or_default();
    let mut cameras = Vec::new();
    for item in device_list {
        let model = value_as_string(item.get("product_model"));
        let product_type = value_as_string(item.get("product_type"));
        if is_camera(&model, &product_type) {
            cameras.push(parse_camera(&item));
        }
    }
    cameras.sort_by_key(|camera| camera.nickname.to_lowercase());
    Ok(cameras)
}

pub fn fetch_thumbnail(client: &Client, access_token: &str, url: &str) -> Result<Vec<u8>, String> {
    if url.is_empty() {
        return Err("No thumbnail URL".to_string());
    }
    let response = client
        .get(url)
        .header("Wyze-Authorization", access_token)
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(20))
        .send()
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let bytes = response.bytes().map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_parser_accepts_flat_and_nested_payloads() {
        let flat = serde_json::json!({"access_token": "a", "refresh_token": "r", "user_id": "u"});
        let nested = serde_json::json!({"data": {"access_token": "a", "refresh_token": "r", "user_id": "u"}});
        assert_eq!(tokens_from_value(&flat).unwrap().access_token, "a");
        assert_eq!(tokens_from_value(&nested).unwrap().user_id, "u");
    }

    #[test]
    fn reads_the_login_reply() {
        // md5 of "password" is 5f4dcc3b5aa765d61d8327deb882cf99, and so on
        let twice = md5_hex("5f4dcc3b5aa765d61d8327deb882cf99");
        assert_eq!(hash_password("password"), md5_hex(&twice));
        let code = |value: Value| match read_login(&value) {
            Ok(Login::NeedsCode(request)) => (request.from, request.session),
            Ok(Login::Done(_)) => panic!("signed in"),
            Err(err) => panic!("{err}"),
        };
        let good = serde_json::json!({"access_token": "a", "refresh_token": "r", "user_id": "u", "mfa_options": null});
        assert!(matches!(read_login(&good), Ok(Login::Done(tokens)) if tokens.refresh_token == "r"));
        let mut both = serde_json::json!({
            "access_token": null, "user_id": "u", "sms_session_id": "s", "email_session_id": "e",
            "mfa_options": ["PrimaryPhone", "TotpVerificationCode", "Email"],
            "mfa_details": {"totp_apps": [{"app_id": "t"}]}
        });
        assert_eq!(code(both.clone()), (CodeFrom::App, "t".to_string()));
        both["mfa_details"]["primary_option"] = "PrimaryPhone".into();
        assert_eq!(code(both.clone()), (CodeFrom::Sms, "s".to_string()));
        both["mfa_options"] = serde_json::json!(["Email"]);
        assert_eq!(code(both.clone()), (CodeFrom::Email, "e".to_string()));
        both["mfa_options"] = serde_json::json!(["Pigeon"]);
        assert!(read_login(&both).err().unwrap().contains("Pigeon"));
        assert!(read_login(&serde_json::json!({})).err().unwrap().contains("access token"));
    }

    /// Answers one request after the other, and gives back what was asked.
    fn fake_wyze(replies: Vec<(u16, Value)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let serve = move || {
            let answer = |(status, reply): (u16, Value)| {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let (mut asked, mut part) = (String::new(), [0; 4096]);
                loop {
                    let n = stream.read(&mut part).unwrap();
                    asked += std::str::from_utf8(&part[..n]).unwrap();
                    let Some((head, body)) = asked.split_once("\r\n\r\n") else { continue };
                    let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse::<usize>().ok());
                    if n == 0 || body.len() >= length.unwrap() {
                        break;
                    }
                }
                let reply = reply.to_string();
                write!(stream, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len()).unwrap();
                asked
            };
            replies.into_iter().map(answer).collect()
        };
        (base, std::thread::spawn(serve))
    }

    #[test]
    fn signs_in_with_a_text_message() {
        let (base, server) = fake_wyze(vec![
            (200, serde_json::json!({"access_token": null, "user_id": "u1", "mfa_options": ["PrimaryPhone"], "sms_session_id": "s1"})),
            (200, serde_json::json!({"session_id": "v1"})),
            (400, serde_json::json!({"description": "Wrong code", "errorCode": 1000})),
            (200, serde_json::json!({"access_token": "a", "refresh_token": "r", "user_id": "u1"})),
        ]);
        let client = Client::new();
        let login = KeyLogin::new(" sam@example.com ", "password", " id ", " key ");
        let Ok(Login::NeedsCode(mut request)) = login_at(&client, &base, &login, None) else { panic!("no code asked") };
        send_code_at(&client, &base, &login, &mut request).unwrap();
        assert_eq!(login_at(&client, &base, &login, Some((&request, "000000"))).err().unwrap(), "Wrong code");
        assert!(matches!(login_at(&client, &base, &login, Some((&request, " 123456 "))), Ok(Login::Done(_))));

        let asked = server.join().unwrap();
        for request in &asked {
            assert!(request.contains("keyid: id\r\n") && request.contains("apikey: key\r\n"), "{request}");
        }
        assert!(asked[0].starts_with("POST /api/user/login ") && !asked[0].contains("mfa_type"));
        assert!(asked[1].starts_with("POST /user/login/sendSmsCode?mfaPhoneType=Primary&sessionId=s1&userId=u1 "));
        let body: Value = serde_json::from_str(asked[3].split_once("\r\n\r\n").unwrap().1).unwrap();
        let hash = hash_password("password");
        assert_eq!(body, serde_json::json!({
            "email": "sam@example.com", "password": hash,
            "mfa_type": "PrimaryPhone", "verification_id": "v1", "verification_code": "123456"
        }));
    }

    /// Renews the test copy's sign-in and keeps the result, as the old tokens
    /// may stop working. Needs
    /// RYZE_TEST_COPY, so that it never touches the installed app.
    #[test]
    #[ignore]
    fn probe_renewal() {
        assert!(crate::platform::TEST_COPY, "only for the test copy");
        let mut saved = crate::session::load().expect("the test copy is not signed in");
        let old = Tokens {
            access_token: saved.access_token.clone(),
            refresh_token: saved.refresh_token.clone(),
            user_id: saved.user_id.clone(),
        };
        let client = make_client().unwrap();
        let new = refresh_tokens(&client, &old).unwrap();
        (saved.access_token, saved.refresh_token) = (new.access_token.clone(), new.refresh_token.clone());
        crate::session::save(&saved).unwrap();
        println!("new access token: {}, new refresh token: {}", new.access_token != old.access_token, new.refresh_token != old.refresh_token);
        let count = |tokens: &Tokens| match fetch_cameras(&client, tokens) {
            Ok(cameras) => format!("{} cameras", cameras.len()),
            Err(FetchError::TokenExpired(e) | FetchError::Other(e)) => format!("refused: {e}"),
        };
        println!("with the new token: {}", count(&new));
        println!("with the old token: {}", count(&old));
    }

    #[test]
    fn camera_detection_and_online_state() {
        let value = serde_json::json!({
            "mac": "AABBCCDDEEFF",
            "nickname": "Front Door",
            "product_model": "HL_CAM4",
            "product_type": "Camera",
            "conn_state": "1"
        });
        let camera = parse_camera(&value);
        assert!(camera.online);
        assert_eq!(camera.nickname, "Front Door");
        assert!(is_camera("HL_CAM4", ""));
        assert!(is_camera("WYZE_CAKP2JFUS", ""));
        assert!(!is_camera("WLPP1", "Plug"));
    }
}
