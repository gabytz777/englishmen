//! Minimal HTTP client built directly on `std::net::TcpStream`.
//!
//! Only plain `http://` URLs are supported (no TLS, redirects or proxies).
//! Each call returns an object with `status`, a string `body` and a `headers`
//! object whose keys are lower-case header names.

#[cfg(test)]
use crate::modules::support::call_native;
use crate::runtime::native;
use crate::value::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: u64 = 8 * 1024 * 1024;

struct Url {
    host: String,
    port: u16,
    authority: String,
    path: String,
}

fn parse_url(raw: &str) -> Result<Url, String> {
    if raw.contains('\r') || raw.contains('\n') {
        return Err("net: a URL cannot contain line breaks".to_string());
    }
    let rest = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("HTTP://"))
        .ok_or_else(|| "net: only http:// URLs are supported".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped
            .find(']')
            .ok_or_else(|| "net: malformed IPv6 address in URL".to_string())?;
        let host = stripped[..end].to_string();
        let tail = &stripped[end + 1..];
        let port = if tail.is_empty() {
            80
        } else if let Some(port) = tail.strip_prefix(':') {
            port.parse::<u16>()
                .map_err(|_| "net: invalid port in URL".to_string())?
        } else {
            return Err("net: malformed IPv6 address in URL".to_string());
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return Err("net: IPv6 addresses must be wrapped in brackets".to_string());
        }
        (
            host.to_string(),
            port.parse::<u16>()
                .map_err(|_| "net: invalid port in URL".to_string())?,
        )
    } else {
        (authority.to_string(), 80)
    };
    if host.is_empty() {
        return Err("net: URL has no host".to_string());
    }
    let authority = if port == 80 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    Ok(Url {
        host,
        port,
        authority,
        path: path.to_string(),
    })
}

fn extra_headers(value: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    let Some(Value::Object(fields)) = value else {
        return match value {
            None => Ok(Vec::new()),
            Some(other) => Err(format!(
                "Type mismatch: expected an object of headers for net, found {}",
                other.type_name()
            )),
        };
    };
    let mut result = Vec::new();
    for (key, value) in fields.borrow().iter() {
        let Value::String(text) = value else {
            return Err(format!(
                "Type mismatch: header '{key}' must be a string, found {}",
                value.type_name()
            ));
        };
        if key.is_empty()
            || key.contains('\r')
            || key.contains('\n')
            || key.contains(':')
            || text.contains('\r')
            || text.contains('\n')
        {
            return Err(format!("net: invalid header '{key}'"));
        }
        result.push((key.clone(), text.clone()));
    }
    Ok(result)
}

fn decode_chunked(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let relative = input[pos..]
            .windows(2)
            .position(|pair| pair == &b"\r\n"[..])
            .ok_or_else(|| "net: truncated chunked response".to_string())?;
        let end = pos + relative;
        let line = std::str::from_utf8(&input[pos..end])
            .map_err(|_| "net: invalid chunk size".to_string())?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| "net: invalid chunk size".to_string())?;
        pos = end + 2;
        if size == 0 {
            break;
        }
        let finish = pos
            .checked_add(size)
            .filter(|finish| *finish <= input.len())
            .ok_or_else(|| "net: truncated chunked response".to_string())?;
        out.extend_from_slice(&input[pos..finish]);
        pos = finish;
        if input.get(pos..pos + 2) == Some(&b"\r\n"[..]) {
            pos += 2;
        } else if input.get(pos) == Some(&b'\n') {
            pos += 1;
        } else {
            return Err("net: malformed chunked response".to_string());
        }
    }
    Ok(out)
}

fn request(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: Option<&Value>,
) -> Result<Value, String> {
    let url = parse_url(url)?;
    let extra = extra_headers(headers)?;
    let mut text = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Englishmen/3.0\r\nConnection: close\r\n",
        url.path, url.authority
    );
    if let Some(body) = body {
        text.push_str(&format!(
            "Content-Length: {}\r\nContent-Type: text/plain; charset=utf-8\r\n",
            body.len()
        ));
    }
    for (key, value) in extra {
        text.push_str(&format!("{key}: {value}\r\n"));
    }
    text.push_str("\r\n");
    if let Some(body) = body {
        text.push_str(body);
    }

    let mut stream = TcpStream::connect((url.host.as_str(), url.port))
        .map_err(|error| format!("net: could not connect to {}: {error}", url.authority))?;
    stream.set_read_timeout(Some(TIMEOUT)).ok();
    stream.set_write_timeout(Some(TIMEOUT)).ok();
    stream
        .write_all(text.as_bytes())
        .map_err(|error| format!("net: could not send request: {error}"))?;
    let mut raw = Vec::new();
    stream
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut raw)
        .map_err(|error| format!("net: could not read response: {error}"))?;
    if raw.len() as u64 > MAX_RESPONSE {
        return Err("net: response is too large".to_string());
    }

    let split = raw
        .windows(4)
        .position(|pair| pair == &b"\r\n\r\n"[..])
        .map(|at| (at, at + 4))
        .or_else(|| {
            raw.windows(2)
                .position(|pair| pair == &b"\n\n"[..])
                .map(|at| (at, at + 2))
        })
        .ok_or_else(|| "net: malformed HTTP response".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split.0]);
    let mut lines = head.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| "net: empty HTTP response".to_string())?;
    let mut status_parts = status_line.split_whitespace();
    status_parts.next(); // HTTP version
    let status = status_parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "net: malformed HTTP status line".to_string())?;

    let mut response_headers = BTreeMap::new();
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            response_headers.insert(
                key.trim().to_ascii_lowercase(),
                Value::String(value.trim().to_string()),
            );
        }
    }
    let chunked = match response_headers.get("transfer-encoding") {
        Some(Value::String(value)) => value.to_ascii_lowercase().contains("chunked"),
        _ => false,
    };
    let body = if chunked {
        decode_chunked(&raw[split.1..])?
    } else {
        raw[split.1..].to_vec()
    };

    let mut result = BTreeMap::new();
    result.insert("status".to_string(), Value::Number(status as f64));
    result.insert(
        "body".to_string(),
        Value::String(String::from_utf8_lossy(&body).into_owned()),
    );
    result.insert("headers".to_string(), Value::new_object(response_headers));
    Ok(Value::new_object(result))
}

pub fn module() -> Value {
    let mut fields = BTreeMap::new();

    fields.insert(
        "httpGet".to_string(),
        native("net.httpGet", |args| {
            let url = match args.first() {
                Some(Value::String(url)) => url.clone(),
                Some(other) => {
                    return Err(format!(
                        "Type mismatch: expected a string URL for net.httpGet, found {}",
                        other.type_name()
                    ))
                }
                None => return Err("net.httpGet expects a URL".to_string()),
            };
            request("GET", &url, None, args.get(1))
        }),
    );

    fields.insert(
        "httpPost".to_string(),
        native("net.httpPost", |args| {
            let url = match args.first() {
                Some(Value::String(url)) => url.clone(),
                Some(other) => {
                    return Err(format!(
                        "Type mismatch: expected a string URL for net.httpPost, found {}",
                        other.type_name()
                    ))
                }
                None => return Err("net.httpPost expects a URL".to_string()),
            };
            let body = match args.get(1) {
                Some(Value::String(body)) => body.clone(),
                Some(other) => {
                    return Err(format!(
                        "Type mismatch: expected a string body for net.httpPost, found {}",
                        other.type_name()
                    ))
                }
                None => String::new(),
            };
            request("POST", &url, Some(&body), args.get(2))
        }),
    );

    Value::new_object(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        call_native(&module(), name, args)
    }

    fn text(s: &str) -> Value {
        Value::String(s.to_string())
    }

    /// Serve two fixed responses on a local socket so the tests never need
    /// internet access.
    fn serve_two() -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for expected in ["GET", "POST"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut raw = Vec::new();
                let mut buffer = [0u8; 1024];
                while !String::from_utf8_lossy(&raw).contains("\r\n\r\n") {
                    let count = stream.read(&mut buffer).unwrap();
                    if count == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buffer[..count]);
                }
                let sent = String::from_utf8_lossy(&raw);
                assert!(sent.starts_with(expected), "{sent}");
                let body = if expected == "GET" { "hello" } else { "posted" };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Test: yes\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                stream.flush().unwrap();
            }
        });
        (format!("http://{address}/check?q=1"), handle)
    }

    #[test]
    fn http_get_and_post_return_status_body_and_headers() {
        let (url, server) = serve_two();
        let result = call("httpGet", &[text(&url)]).unwrap();
        let Value::Object(fields) = result else {
            panic!("httpGet should return an object");
        };
        {
            let fields = fields.borrow();
            assert_eq!(fields.get("status").unwrap().display(), "200");
            assert_eq!(fields.get("body").unwrap().display(), "hello");
            let Value::Object(headers) = fields.get("headers").unwrap() else {
                panic!("headers should be an object");
            };
            assert_eq!(headers.borrow().get("x-test").unwrap().display(), "yes");
        }
        let result = call(
            "httpPost",
            &[
                text(&url),
                text("payload"),
                Value::new_object(BTreeMap::from([("X-Custom".to_string(), text("value"))])),
            ],
        )
        .unwrap();
        let Value::Object(fields) = result else {
            panic!("httpPost should return an object");
        };
        assert_eq!(fields.borrow().get("body").unwrap().display(), "posted");
        server.join().unwrap();
    }

    #[test]
    fn urls_and_headers_are_validated() {
        assert!(call("httpGet", &[text("https://example.com")]).is_err());
        assert!(call("httpGet", &[text("http://")]).is_err());
        assert!(call("httpGet", &[text("http://host:bad/")]).is_err());
        assert!(call("httpGet", &[text("http://host/\r\nX: y")]).is_err());
        assert!(call("httpPost", &[text("http://host"), Value::Number(1.0)]).is_err());
        assert!(call("httpGet", &[]).is_err());
        let url = parse_url("http://[::1]:8080/a").unwrap();
        assert_eq!(url.host, "::1");
        assert_eq!(url.port, 8080);
        assert_eq!(url.path, "/a");
    }

    #[test]
    fn chunked_responses_are_decoded() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 1024];
            stream.read(&mut buffer).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
            )
            .unwrap();
            stream.flush().unwrap();
        });
        let result = call("httpGet", &[text(&format!("http://{address}/"))]).unwrap();
        let Value::Object(fields) = result else {
            panic!("httpGet should return an object");
        };
        assert_eq!(fields.borrow().get("body").unwrap().display(), "hello");
        handle.join().unwrap();
    }

    #[test]
    fn chunked_decoder_checks_truncation() {
        assert!(decode_chunked(b"5\r\nhi").is_err());
        assert!(decode_chunked(b"zz\r\n").is_err());
    }
}
