use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(not(unix))]
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

pub(super) type PendingItem = (String, Sender<String>);

pub(super) fn get_pending_queue() -> &'static Mutex<Vec<PendingItem>> {
    static QUEUE: std::sync::OnceLock<Mutex<Vec<PendingItem>>> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(unix)]
fn get_current_uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

#[cfg(target_os = "linux")]
fn verify_peer_credentials(stream: &UnixStream) -> Result<(), std::io::Error> {
    use std::os::unix::io::AsRawFd;

    #[repr(C)]
    struct UCred {
        pid: i32,
        uid: u32,
        gid: u32,
    }

    extern "C" {
        fn getsockopt(
            sockfd: std::os::raw::c_int,
            level: std::os::raw::c_int,
            optname: std::os::raw::c_int,
            optval: *mut std::os::raw::c_void,
            optlen: *mut u32,
        ) -> std::os::raw::c_int;
    }

    let fd = stream.as_raw_fd();
    let mut ucred = UCred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of::<UCred>() as u32;

    const SOL_SOCKET: std::os::raw::c_int = 1;
    const SO_PEERCRED: std::os::raw::c_int = 17;

    let res = unsafe {
        getsockopt(
            fd,
            SOL_SOCKET,
            SO_PEERCRED,
            &mut ucred as *mut _ as *mut std::os::raw::c_void,
            &mut len as *mut u32,
        )
    };

    if res != 0 {
        return Err(std::io::Error::last_os_error());
    }

    let my_uid = get_current_uid();
    if ucred.uid != my_uid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "Peer UID {} does not match process UID {}",
                ucred.uid, my_uid
            ),
        ));
    }

    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn verify_peer_credentials(stream: &UnixStream) -> Result<(), std::io::Error> {
    use std::os::unix::io::AsRawFd;

    extern "C" {
        fn getpeereid(
            s: std::os::raw::c_int,
            euid: *mut u32,
            egid: *mut u32,
        ) -> std::os::raw::c_int;
    }

    let fd = stream.as_raw_fd();
    let mut euid = u32::MAX;
    let mut egid = u32::MAX;
    let res = unsafe { getpeereid(fd, &mut euid, &mut egid) };
    if res != 0 {
        return Err(std::io::Error::last_os_error());
    }

    let my_uid = get_current_uid();
    if euid != my_uid {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Peer UID {} does not match process UID {}", euid, my_uid),
        ));
    }

    Ok(())
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "macos", target_os = "ios"))
))]
fn verify_peer_credentials(_stream: &UnixStream) -> Result<(), std::io::Error> {
    Ok(())
}

/// Spawns a background thread listening for MCP connections over Unix domain sockets (Unix)
/// or localhost TCP (Windows, advertising `127.0.0.1:<port>` in `socket_path`).
pub fn start_mcp_dev_listener(socket_path: Option<PathBuf>) -> Result<(), std::io::Error> {
    let path = socket_path.unwrap_or_else(default_dev_socket_path);

    // Clean up stale socket/descriptor file if present
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }

    if let Some(parent) = path.parent() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            builder.mode(0o700);
            let _ = builder.create(parent);
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        {
            let _ = std::fs::create_dir_all(parent);
        }
    }

    #[cfg(unix)]
    {
        let listener = UnixListener::bind(&path)?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

        std::thread::Builder::new()
            .name("strata-mcp-ipc-listener".to_string())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if verify_peer_credentials(&stream).is_ok() {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                        if let Ok(reader_stream) = stream.try_clone() {
                            handle_client_connection(BufReader::new(reader_stream), stream);
                        }
                    }
                }
            })?;
    }

    #[cfg(not(unix))]
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let local_addr = listener.local_addr()?.to_string();
        std::fs::write(&path, &local_addr)?;

        std::thread::Builder::new()
            .name("strata-mcp-ipc-listener".to_string())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                    if let Ok(reader_stream) = stream.try_clone() {
                        handle_client_connection(BufReader::new(reader_stream), stream);
                    }
                }
            })?;
    }

    Ok(())
}

fn dispatch_to_ui_thread(req_json: String) -> String {
    let (tx, rx) = channel();
    if let Ok(mut q) = get_pending_queue().lock() {
        q.push((req_json, tx));
    }

    // Signal GTK main event loop to wake up and process the queue
    #[cfg(target_os = "linux")]
    strata_platform::post_platform_event(strata_platform::PlatformEvent::RedrawRequested);

    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(res) => res,
        Err(_) => json!({
            "jsonrpc": "2.0",
            "error": { "code": -32000, "message": "Request timed out waiting for UI thread" }
        })
        .to_string(),
    }
}

/// Splits an `execute_actions` request on `"wait"` steps so every delay sleeps on the background
/// IPC thread instead of blocking the UI main thread or polluting `input_dispatch_us`.
fn execute_actions_nonblocking_on_ipc_thread(id: Value, actions: &[Value]) -> String {
    let mut total_executed: u64 = 0;
    let mut pending_batch: Vec<Value> = Vec::new();

    for act in actions {
        if act.get("action").and_then(|v| v.as_str()) == Some("wait") {
            if !pending_batch.is_empty() {
                let batch = std::mem::take(&mut pending_batch);
                let sub_req = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "execute_actions",
                    "params": { "actions": batch },
                });
                let resp_str = dispatch_to_ui_thread(sub_req.to_string());
                if let Ok(parsed) = serde_json::from_str::<Value>(&resp_str) {
                    if parsed.get("error").is_some() {
                        return resp_str;
                    }
                    total_executed += parsed
                        .get("result")
                        .and_then(|r| r.get("executed_actions"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                } else {
                    return resp_str;
                }
            }
            let ms = act
                .get("ms")
                .and_then(|m| m.as_u64())
                .unwrap_or(50)
                .min(5000);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
            total_executed += 1;
        } else {
            pending_batch.push(act.clone());
        }
    }

    if !pending_batch.is_empty() {
        let sub_req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "execute_actions",
            "params": { "actions": pending_batch },
        });
        let resp_str = dispatch_to_ui_thread(sub_req.to_string());
        if let Ok(parsed) = serde_json::from_str::<Value>(&resp_str) {
            if parsed.get("error").is_some() {
                return resp_str;
            }
            total_executed += parsed
                .get("result")
                .and_then(|r| r.get("executed_actions"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
        } else {
            return resp_str;
        }
    }

    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "executed_actions": total_executed },
    })
    .to_string()
}

fn handle_client_connection<R: Read, W: Write>(mut reader: BufReader<R>, mut stream: W) {
    let mut line = String::new();
    while let Ok(n) = reader.read_line(&mut line) {
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            line.clear();
            continue;
        }

        // Handle `execute_actions` batches containing `"wait"` on this background IPC thread so
        // waiting never freezes the UI main thread or spikes `input_dispatch_us`.
        let response = if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
            let is_exec_with_wait = parsed.get("method").and_then(|m| m.as_str())
                == Some("execute_actions")
                && parsed
                    .get("params")
                    .and_then(|p| p.get("actions"))
                    .and_then(|a| a.as_array())
                    .is_some_and(|arr| {
                        arr.iter()
                            .any(|a| a.get("action").and_then(|v| v.as_str()) == Some("wait"))
                    });
            if is_exec_with_wait {
                let id = parsed.get("id").cloned().unwrap_or(Value::Null);
                let actions = parsed
                    .get("params")
                    .and_then(|p| p.get("actions"))
                    .and_then(|a| a.as_array())
                    .cloned()
                    .unwrap_or_default();
                execute_actions_nonblocking_on_ipc_thread(id, &actions)
            } else {
                dispatch_to_ui_thread(trimmed.to_string())
            }
        } else {
            dispatch_to_ui_thread(trimmed.to_string())
        };

        let mut out_bytes = response.into_bytes();
        out_bytes.push(b'\n');
        if stream.write_all(&out_bytes).is_err() {
            break;
        }
        let _ = stream.flush();

        line.clear();
    }
}

pub fn default_dev_socket_path() -> PathBuf {
    if let Ok(path) = std::env::var("STRATA_DEV_SOCKET") {
        PathBuf::from(path)
    } else if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        PathBuf::from(runtime_dir).join("strata-dev.sock")
    } else {
        #[cfg(unix)]
        {
            let uid = get_current_uid();
            let runtime_dir = PathBuf::from(format!("/tmp/strata-runtime-{}", uid));
            runtime_dir.join("strata-dev.sock")
        }
        #[cfg(not(unix))]
        {
            std::env::temp_dir().join("strata-dev.sock")
        }
    }
}
