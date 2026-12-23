use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nanonet::error::Error;
use nanonet::experiment::{Scenario, run_scenario};
use nanonet::runtime::{Runtime, state};
use nanonet::topology::{Topology, parse_link_params_directional};

const MAX_BODY: usize = 4 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const SOCKET_NAME: &str = "nanonet.sock";
const MIN_TOKEN_LENGTH: usize = 16;

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: u16,
    body: serde_json::Value,
}

impl Response {
    fn ok(body: serde_json::Value) -> Self {
        Self { status: 200, body }
    }
    fn error(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            body: serde_json::json!({ "error": message.into() }),
        }
    }
}

/// Bidirectional connection from either kind of listener.
trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

enum Listener {
    Unix {
        listener: UnixListener,
        path: PathBuf,
    },
    Tcp {
        listener: TcpListener,
        token: String,
    },
}

impl Listener {
    /// The API runs commands as the daemon's user, so every listener restricts
    /// who can use it: file permissions for Unix sockets, a token for TCP.
    fn bind(listen: Option<&str>, token_file: Option<&Path>) -> nanonet::Result<Self> {
        let address = match listen {
            None => return Self::bind_unix(state::run_dir().join(SOCKET_NAME), token_file),
            Some(listen) => match listen.strip_prefix("unix:") {
                Some(path) => return Self::bind_unix(path.into(), token_file),
                None => listen,
            },
        };
        let token_file = token_file.ok_or_else(|| {
            Error::Config(
                "listening on TCP requires --token-file, because the API runs commands on this \
                 machine; leave out --listen to use a private Unix socket instead"
                    .into(),
            )
        })?;
        let token = read_token(token_file)?;
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self::Tcp { listener, token })
    }

    fn bind_unix(path: PathBuf, token_file: Option<&Path>) -> nanonet::Result<Self> {
        if token_file.is_some() {
            return Err(Error::Config(
                "--token-file only applies to TCP; access to a Unix socket is controlled by its \
                 file permissions"
                    .into(),
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let is_socket =
            std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_socket());
        if is_socket {
            match UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(Error::Config(format!(
                        "another daemon is already listening on {}",
                        path.display()
                    )));
                }
                // Left behind by a daemon that was killed.
                Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(&path)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        // Set the mode through the umask: with a later chmod, other users could
        // connect in between. No other threads are running yet.
        let previous = unsafe { libc::umask(0o177) };
        let bound = UnixListener::bind(&path);
        unsafe { libc::umask(previous) };
        let listener = bound.map_err(|error| {
            Error::Config(format!("cannot listen on {}: {error}", path.display()))
        })?;
        listener.set_nonblocking(true)?;
        Ok(Self::Unix { listener, path })
    }

    fn address(&self) -> nanonet::Result<String> {
        Ok(match self {
            Self::Unix { path, .. } => format!("unix:{}", path.display()),
            Self::Tcp { listener, .. } => format!("http://{}", listener.local_addr()?),
        })
    }

    fn accept(&self) -> std::io::Result<Box<dyn Stream>> {
        Ok(match self {
            Self::Unix { listener, .. } => {
                let (stream, _) = listener.accept()?;
                stream.set_read_timeout(Some(READ_TIMEOUT))?;
                Box::new(stream)
            }
            Self::Tcp { listener, .. } => {
                let (stream, _) = listener.accept()?;
                stream.set_read_timeout(Some(READ_TIMEOUT))?;
                Box::new(stream)
            }
        })
    }

    fn authorizes(&self, request: &Request) -> bool {
        let Self::Tcp { token, .. } = self else {
            return true;
        };
        request
            .headers
            .get("authorization")
            .and_then(|value| value.split_once(' '))
            .is_some_and(|(scheme, given)| {
                scheme.eq_ignore_ascii_case("bearer") && same_token(given.trim(), token)
            })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Self::Unix { path, .. } = self {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn read_token(path: &Path) -> nanonet::Result<String> {
    let error =
        |message: String| Error::Config(format!("token file {}: {message}", path.display()));
    let mode = std::fs::metadata(path)
        .map_err(|e| error(e.to_string()))?
        .permissions()
        .mode();
    if mode & 0o007 != 0 {
        return Err(error(
            "accessible by every user; restrict it with chmod 600".into(),
        ));
    }
    let contents = std::fs::read_to_string(path).map_err(|e| error(e.to_string()))?;
    let token = contents.trim();
    if token.len() < MIN_TOKEN_LENGTH || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(error(format!(
            "expected one token of at least {MIN_TOKEN_LENGTH} printable ASCII characters \
             without spaces, e.g. from `openssl rand -hex 32`"
        )));
    }
    Ok(token.to_string())
}

/// Compare without stopping at the first difference, which timing could reveal.
fn same_token(given: &str, expected: &str) -> bool {
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

pub fn serve(
    listen: Option<&str>,
    token_file: Option<&Path>,
    shutdown: &AtomicBool,
) -> nanonet::Result<()> {
    let listener = Listener::bind(listen, token_file)?;
    println!("*** nanonet daemon listening on {}", listener.address()?);
    let _ = std::io::stdout().flush();

    let mut labs: HashMap<String, Runtime> = HashMap::new();
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok(mut stream) => {
                let response = match read_request(&mut *stream) {
                    Ok(request) if listener.authorizes(&request) => {
                        handle_request(&request, &mut labs)
                    }
                    Ok(_) => Response::error(
                        401,
                        "missing or wrong token (send 'Authorization: Bearer <token>')",
                    ),
                    Err(error) => Response::error(400, error),
                };
                let _ = write_response(&mut *stream, &response);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                tracing::warn!("daemon accept failed: {error}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    // Dropping the map tears down every remaining lab.
    drop(labs);
    Ok(())
}

fn read_request(stream: &mut dyn Stream) -> std::result::Result<Request, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let read = stream
            .read(&mut chunk)
            .map_err(|error| format!("failed to read request: {error}"))?;
        if read == 0 {
            return Err("connection closed before headers".into());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
            break position;
        }
        if buffer.len() > 64 * 1024 {
            return Err("request headers too large".into());
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or("empty request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?.to_string();
    let target = parts.next().ok_or("missing path")?;
    let path = target.split('?').next().unwrap_or(target).to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .map(|value| {
            value
                .parse()
                .map_err(|_| "invalid Content-Length".to_string())
        })
        .transpose()?
        .unwrap_or(0);
    if content_length > MAX_BODY {
        return Err("request body too large".into());
    }
    let body_start = header_end + 4;
    while buffer.len() < body_start + content_length {
        let remaining = body_start + content_length - buffer.len();
        let read_len = remaining.min(chunk.len());
        let read = stream
            .read(&mut chunk[..read_len])
            .map_err(|error| format!("failed to read body: {error}"))?;
        if read == 0 {
            return Err("connection closed before body".into());
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = buffer[body_start..body_start + content_length].to_vec();
    Ok(Request {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(stream: &mut dyn Stream, response: &Response) -> std::io::Result<()> {
    let body = serde_json::to_vec(&response.body).unwrap_or_else(|_| b"{}".to_vec());
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        405 => "Method Not Allowed",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn handle_request(request: &Request, labs: &mut HashMap<String, Runtime>) -> Response {
    let segments: Vec<&str> = request
        .path
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", ["health"]) => Response::ok(serde_json::json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
        })),
        ("GET", ["labs"]) => {
            let list: Vec<_> = labs
                .iter()
                .map(|(id, runtime)| {
                    let metadata = runtime.metadata();
                    serde_json::json!({
                        "id": id,
                        "topology": metadata.topology,
                        "hosts": metadata.hosts,
                        "switches": metadata.switches,
                        "links": metadata.links,
                        "topology_hash": metadata.topology_hash,
                    })
                })
                .collect();
            Response::ok(serde_json::json!({ "labs": list }))
        }
        ("POST", ["labs"]) => create_lab(request, labs),
        ("GET", ["labs", id]) => match labs.get(*id) {
            Some(runtime) => Response::ok(serde_json::json!({
                "id": id,
                "metadata": runtime.metadata(),
                "links": runtime.links().iter().map(|link| serde_json::json!({
                    "node_a": link.node_a,
                    "node_b": link.node_b,
                    "iface_a": link.iface_a,
                    "iface_b": link.iface_b,
                })).collect::<Vec<_>>(),
            })),
            None => Response::error(404, format!("lab '{id}' not found")),
        },
        ("DELETE", ["labs", id]) => {
            if labs.remove(*id).is_some() {
                Response::ok(serde_json::json!({ "removed": id }))
            } else {
                Response::error(404, format!("lab '{id}' not found"))
            }
        }
        ("GET", ["labs", id, "stats"]) => match labs.get(*id) {
            Some(runtime) => match runtime.stats() {
                Ok(stats) => Response::ok(serde_json::json!(stats)),
                Err(error) => Response::error(500, error.to_string()),
            },
            None => Response::error(404, format!("lab '{id}' not found")),
        },
        ("POST", ["labs", id, "exec"]) => exec_in_lab(id, request, labs),
        ("POST", ["labs", id, "links"]) => mutate_link(id, request, labs),
        ("POST", ["labs", id, "scenario"]) => run_lab_scenario(id, request, labs),
        ("POST", ["labs", id, "artifacts"]) => collect_lab_artifacts(id, request, labs),
        _ => Response::error(
            404,
            format!("no route for {} {}", request.method, request.path),
        ),
    }
}

fn create_lab(request: &Request, labs: &mut HashMap<String, Runtime>) -> Response {
    let contents = match std::str::from_utf8(&request.body) {
        Ok(contents) => contents,
        Err(_) => return Response::error(400, "topology body must be UTF-8 text"),
    };
    let topology = match Topology::from_yaml_str(contents).and_then(Topology::build) {
        Ok(topology) => topology,
        Err(error) => return Response::error(400, error.to_string()),
    };
    let id = request
        .headers
        .get("x-lab-id")
        .cloned()
        .unwrap_or_else(|| topology.name().to_string());
    if labs.contains_key(&id) {
        return Response::error(409, format!("lab '{id}' already exists"));
    }
    match Runtime::deploy(topology) {
        Ok(runtime) => {
            let metadata = runtime.metadata();
            let links = runtime.links().len();
            labs.insert(id.clone(), runtime);
            Response {
                status: 201,
                body: serde_json::json!({
                    "id": id,
                    "hosts": metadata.hosts,
                    "switches": metadata.switches,
                    "links": links,
                    "topology_hash": metadata.topology_hash,
                }),
            }
        }
        Err(error) => Response::error(500, error.to_string()),
    }
}

fn exec_in_lab(id: &str, request: &Request, labs: &HashMap<String, Runtime>) -> Response {
    let Some(runtime) = labs.get(id) else {
        return Response::error(404, format!("lab '{id}' not found"));
    };
    let body: serde_json::Value = match serde_json::from_slice(&request.body) {
        Ok(body) => body,
        Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
    };
    let host_name = body.get("host").and_then(|value| value.as_str());
    let command = body.get("command").and_then(|value| value.as_str());
    let (Some(host_name), Some(command)) = (host_name, command) else {
        return Response::error(400, "body requires 'host' and 'command'");
    };
    let Some(host) = runtime.host(host_name) else {
        return Response::error(404, format!("host '{host_name}' not found"));
    };
    match host.output_shell(command) {
        Ok(output) => Response::ok(serde_json::json!({
            "success": output.status.success(),
            "code": output.status.code(),
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
        })),
        Err(error) => Response::error(500, error.to_string()),
    }
}

fn mutate_link(id: &str, request: &Request, labs: &HashMap<String, Runtime>) -> Response {
    let Some(runtime) = labs.get(id) else {
        return Response::error(404, format!("lab '{id}' not found"));
    };
    let body: serde_json::Value = match serde_json::from_slice(&request.body) {
        Ok(body) => body,
        Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
    };
    let a = body.get("a").and_then(|value| value.as_str());
    let b = body.get("b").and_then(|value| value.as_str());
    let state = body.get("state").and_then(|value| value.as_str());
    let params = body.get("params").and_then(|value| value.as_str());
    let (Some(a), Some(b)) = (a, b) else {
        return Response::error(400, "body requires 'a' and 'b'");
    };
    let result = if let Some(state) = state {
        match state {
            "up" => runtime
                .set_link_state(a, b, true)
                .map(|count| serde_json::json!({ "affected": count, "state": "up" })),
            "down" => runtime
                .set_link_state(a, b, false)
                .map(|count| serde_json::json!({ "affected": count, "state": "down" })),
            "clear" => runtime
                .set_link_params(a, b, &nanonet::config::LinkParams::default())
                .map(|count| serde_json::json!({ "affected": count, "state": "clear" })),
            other => {
                return Response::error(400, format!("unknown link state '{other}'"));
            }
        }
    } else if let Some(params) = params {
        match parse_link_params_directional(params) {
            Ok((forward, reverse)) => match reverse {
                Some(reverse) => runtime
                    .set_link_params_directional(a, b, &forward, &reverse)
                    .map(|count| serde_json::json!({ "affected": count })),
                None => runtime
                    .set_link_params(a, b, &forward)
                    .map(|count| serde_json::json!({ "affected": count })),
            },
            Err(error) => return Response::error(400, error.to_string()),
        }
    } else {
        return Response::error(400, "body requires 'state' or 'params'");
    };
    match result {
        Ok(value) => Response::ok(value),
        Err(error) => Response::error(400, error.to_string()),
    }
}

fn run_lab_scenario(id: &str, request: &Request, labs: &HashMap<String, Runtime>) -> Response {
    let Some(runtime) = labs.get(id) else {
        return Response::error(404, format!("lab '{id}' not found"));
    };
    let contents = match std::str::from_utf8(&request.body) {
        Ok(contents) => contents,
        Err(_) => return Response::error(400, "scenario body must be UTF-8 text"),
    };
    let scenario = match Scenario::from_yaml_str(contents) {
        Ok(scenario) => scenario,
        Err(error) => return Response::error(400, error.to_string()),
    };
    match run_scenario(runtime, &scenario, || false) {
        Ok(report) => {
            let results: Vec<_> = report
                .results
                .iter()
                .map(|result| {
                    serde_json::json!({
                        "name": result.name,
                        "passed": result.passed,
                        "detail": result.detail,
                    })
                })
                .collect();
            Response::ok(serde_json::json!({
                "passed": report.passed(),
                "results": results,
            }))
        }
        Err(error) => Response::error(500, error.to_string()),
    }
}

fn collect_lab_artifacts(id: &str, request: &Request, labs: &HashMap<String, Runtime>) -> Response {
    let Some(runtime) = labs.get(id) else {
        return Response::error(404, format!("lab '{id}' not found"));
    };
    let body: serde_json::Value = match serde_json::from_slice(&request.body) {
        Ok(body) => body,
        Err(error) => return Response::error(400, format!("invalid JSON: {error}")),
    };
    let Some(dir) = body.get("dir").and_then(|value| value.as_str()) else {
        return Response::error(400, "body requires 'dir'");
    };
    match runtime.collect_artifacts(std::path::Path::new(dir)) {
        Ok(path) => Response::ok(serde_json::json!({ "path": path.display().to_string() })),
        Err(error) => Response::error(500, error.to_string()),
    }
}
