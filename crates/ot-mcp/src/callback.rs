//! The page a browser comes back to after signing in: a small HTTP server on this machine only.

use crate::errors::Error;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use url::Url;

pub struct Callback {
    listener: TcpListener,
    pub port: u16,
}

pub fn redirect_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>OpenTrading</title><body style=\"font-family:system-ui;max-width:32rem;margin:4rem auto;line-height:1.5\"><h2>{title}</h2><p>{body}</p></body>"
    )
}

fn escape(text: &str) -> String {
    let one = |c: char| {
        if "&<>\"'".contains(c) {
            format!("&#{};", c as u32)
        } else {
            c.to_string()
        }
    };
    text.chars().map(one).collect()
}

/// The address a request asks for.
async fn asked(socket: &mut TcpStream) -> Option<Url> {
    let mut head = Vec::new();
    let mut chunk = [0; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 32 * 1024 {
        match socket.read(&mut chunk).await {
            Ok(n @ 1..) => head.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    let head = String::from_utf8_lossy(&head);
    let path = head.lines().next()?.split(' ').nth(1)?;
    Url::parse("http://127.0.0.1").ok()?.join(path).ok()
}

async fn answer(socket: &mut TcpStream, status: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all((head + body).as_bytes()).await;
    let _ = socket.shutdown().await;
}

impl Callback {
    /// Tries `port` first, the one the stored client was registered with; when it is taken, any other, and the
    /// client is registered anew. `strict`: the port belongs to a client the user registered themselves, so
    /// another one could not match.
    pub async fn listen(port: Option<u16>, strict: bool) -> Result<Self, Error> {
        let other = |e: std::io::Error| Error::Other(e.to_string());
        let listener = match TcpListener::bind(("127.0.0.1", port.unwrap_or(0))).await {
            Ok(listener) => listener,
            Err(_) if strict => {
                return Err(Error::Other(format!(
                    "Cổng callback {} đang bận (cấu hình \"oauth.callbackPort\"). Đóng chương trình đang dùng cổng đó rồi thử lại.",
                    port.unwrap_or(0)
                )));
            }
            Err(_) => TcpListener::bind(("127.0.0.1", 0)).await.map_err(other)?,
        };
        let port = listener.local_addr().map_err(other)?.port();
        Ok(Self { listener, port })
    }

    /// The code the browser brings back, with the state we sent along.
    pub async fn code(
        &self,
        state: &str,
        limit: Duration,
        cancel: &CancellationToken,
    ) -> Result<String, Error> {
        let fail = |text: String| Err(Error::Other(text));
        tokio::select! {
            () = cancel.cancelled() => fail("Đã huỷ đăng nhập.".into()),
            () = tokio::time::sleep(limit) => fail(format!("Hết {} phút chờ đăng nhập.", limit.as_secs() / 60)),
            code = self.wait(state) => code,
        }
    }

    async fn wait(&self, state: &str) -> Result<String, Error> {
        loop {
            let Ok((mut socket, _)) = self.listener.accept().await else {
                continue;
            };
            // A connection that says nothing (a browser's spare one) must not hold up the real one.
            let asked = tokio::time::timeout(Duration::from_secs(5), asked(&mut socket)).await;
            let Some(url) = asked.ok().flatten().filter(|u| u.path() == "/callback") else {
                answer(&mut socket, "404 Not Found", "Not found").await;
                continue;
            };
            let of = |name: &str| {
                url.query_pairs()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.into_owned())
                    .filter(|v| !v.is_empty())
            };
            let result = match (of("error"), of("code")) {
                (Some(error), _) => {
                    let about = of("error_description")
                        .map(|d| format!(": {d}"))
                        .unwrap_or_default();
                    Err(format!("Nhà cung cấp OAuth từ chối: {error}{about}"))
                }
                // Someone else's page sent the browser here.
                _ if of("state").as_deref() != Some(state) => {
                    Err("Sai tham số state trong callback OAuth.".into())
                }
                (None, None) => Err("Callback OAuth thiếu mã xác thực.".into()),
                (None, Some(code)) => Ok(code),
            };
            let shown = match &result {
                Ok(_) => page("Đã đăng nhập", "Bạn có thể đóng tab này và quay lại OpenTrading."),
                Err(why) => page("Đăng nhập thất bại", &escape(why)),
            };
            answer(&mut socket, "200 OK", &shown).await;
            return result.map_err(Error::Other);
        }
    }
}

/// Opens a page in the default browser, without a shell: `cmd /c start` would cut the address at the first `&`,
/// and every sign-in address has several. False when nothing could be started; callers always show the address.
pub fn open_browser(url: &str) -> bool {
    if std::env::var_os("OPENTRADING_NO_BROWSER").is_some() {
        return false;
    }
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler", url])
    } else if cfg!(target_os = "macos") {
        ("open", &[url])
    } else {
        ("xdg-open", &[url])
    };
    ot_base::process::launch(program, args)
}
