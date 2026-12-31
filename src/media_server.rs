//! WebKit on Linux plays no video from the app's own protocol, so there it
//! comes over HTTP. Only this computer can connect, and only with the secret
//! that is part of the address.

use crate::library::Library;
use crate::media::{self, Cache};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use tauri::http::{Request, Response, header};
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Wry};

const LONGEST_HEAD: u64 = 16 * 1024;

/// Starts serving, and tells the page where.
pub fn plugin() -> std::io::Result<TauriPlugin<Wry>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let secret = format!("/{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let base = format!("http://{}{secret}", listener.local_addr()?);
    Ok(tauri::plugin::Builder::new("media-server")
        .js_init_script(format!("window.__RYZE_MEDIA__ = {base:?};"))
        .setup(move |app, _| {
            let app = app.clone();
            thread::spawn(move || accept(&listener, &app, &secret));
            Ok(())
        })
        .build())
}

fn accept(listener: &TcpListener, app: &AppHandle, secret: &str) {
    for stream in listener.incoming().flatten() {
        let (app, secret) = (app.clone(), secret.to_string());
        thread::spawn(move || {
            // The player breaks connections off all the time.
            let _ = serve(stream, &secret, |request| {
                media::respond(&app.state::<Library>(), &app.state::<Cache>(), request)
            });
        });
    }
}

/// Answers requests until the other side has had enough.
fn serve(
    stream: TcpStream,
    secret: &str,
    respond: impl Fn(&Request<()>) -> Response<Vec<u8>>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader, secret)? {
        let reply = match request {
            Some(request) => respond(&request),
            None => {
                let mut refused = Response::new(Vec::new());
                *refused.status_mut() = tauri::http::StatusCode::NOT_FOUND;
                refused
            }
        };
        let mut head = format!("HTTP/1.1 {}\r\n", reply.status());
        for (name, value) in reply.headers() {
            if name != header::CONTENT_LENGTH {
                head.push_str(&format!("{name}: {}\r\n", value.to_str().unwrap_or_default()));
            }
        }
        let length = reply.headers().get(header::CONTENT_LENGTH);
        let length = length.and_then(|v| v.to_str().ok()).map_or(reply.body().len().to_string(), str::to_string);
        head.push_str(&format!("content-length: {length}\r\n\r\n"));
        writer.write_all(head.as_bytes())?;
        writer.write_all(reply.body())?;
    }
    Ok(())
}

/// The next request. `Some(None)` is one that is not for us.
#[allow(clippy::option_option)]
fn read_request(reader: &mut impl BufRead, secret: &str) -> std::io::Result<Option<Option<Request<()>>>> {
    let mut head = reader.take(LONGEST_HEAD);
    let mut first = String::new();
    if head.read_line(&mut first)? == 0 {
        return Ok(None);
    }
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let path = path.strip_prefix(secret).filter(|path| path.starts_with('/'));
    let mut request = Request::builder().method(method).uri(path.unwrap_or("/"));
    loop {
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        match line.trim_end().split_once(':') {
            Some((name, value)) => request = request.header(name, value.trim()),
            None if line.trim_end().is_empty() => break,
            None => {}
        }
    }
    Ok(Some(path.and_then(|_| request.body(()).ok())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_the_secret_and_passes_ranges_on() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let worker = thread::spawn(move || {
            serve(server, "/secret", |request| {
                assert_eq!(request.uri().path(), "/file/a");
                let range = request.headers()["range"].to_str().unwrap().to_string();
                Response::builder().status(206).header("content-range", "x").body(range.into_bytes()).unwrap()
            })
        });
        for path in ["/file/a", "/secre/file/a", "/secret/file/a"] {
            write!(client, "GET {path} HTTP/1.1\r\nHost: x\r\nRange: bytes=0-1\r\n\r\n").unwrap();
        }
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut got = String::new();
        client.read_to_string(&mut got).unwrap();
        assert_eq!(got.matches("HTTP/1.1 404").count(), 2, "{got}");
        assert!(got.ends_with("content-range: x\r\ncontent-length: 9\r\n\r\nbytes=0-1"), "{got}");
        worker.join().unwrap().unwrap();
    }
}
