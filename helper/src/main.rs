use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(target_os = "macos")]
use vela_ipc::HELPER_LABEL;
use vela_ipc::{
    HELPER_ADDRESS, HELPER_VERSION, HelperCommand, HelperRequest, HelperResponse, HelperStatus,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| "invalid parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(io_error)?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(".vela-helper-{}-{seq}.tmp", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp).map_err(io_error)?;
        file.write_all(bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        drop(file);
        restrict_file(&temp)?;
        fs::rename(&temp, path).map_err(io_error)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_private_in_place(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err("refusing to write through symlink".into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    if file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        file.sync_all().map_err(io_error)?;
    }
    drop(file);
    restrict_file(path)
}

const MAX_REQUEST_BYTES: usize = vela_ipc::MAX_HELPER_REQUEST_BYTES;
const MAX_CLIENTS: usize = 8;
const MAX_PENDING_CLIENTS: usize = 64;
const AUTH_TIMEOUT: Duration = Duration::from_secs(2);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(50);

struct ClientPermit(Arc<AtomicUsize>);

impl ClientPermit {
    fn acquire(clients: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut count = clients.load(Ordering::Acquire);
        loop {
            if count >= limit {
                return None;
            }
            match clients.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(Arc::clone(clients))),
                Err(current) => count = current,
            }
        }
    }
}

impl Drop for ClientPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(windows)]
mod windows_daemon;
#[cfg(windows)]
mod windows_permissions;

struct Inner {
    child: Option<Child>,
    log_pumps: Option<vela_runtime::logs::LogPumps>,
    pid: Option<u32>,
    started: Option<Instant>,
    started_at: Option<String>,
    last_heartbeat: Instant,
    last_error: Option<String>,
    tun_interfaces: Vec<String>,
    tun_probed: bool,
}

struct State {
    lifecycle: Mutex<()>,
    stopping: Arc<AtomicBool>,
    inner: Mutex<Inner>,
    geo: Mutex<()>,
    paths: Paths,
    token: String,
    log: Mutex<vela_runtime::logs::RotatingLog>,
}

#[derive(Clone)]
struct Paths {
    install_dir: PathBuf,
    data_dir: PathBuf,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("--help");
    let result = match mode {
        "--install" => install(&args),
        "--uninstall" => uninstall(&args),
        "--serve" => run_service(),
        "--version" => {
            println!("vela-helper {HELPER_VERSION}");
            Ok(())
        }
        _ => {
            println!("vela-helper {HELPER_VERSION}");
            println!(
                "usage: vela-helper --install --core <path> (--token-file <path> | --token <token>) | --serve | --uninstall"
            );
            Ok(())
        }
    };

    if let Err(error) = result {
        record_error(&error);
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn record_error(error: &str) {
    if let Ok(mut log) = vela_runtime::logs::RotatingLog::open(
        &paths().data_dir.join("helper.log"),
        vela_runtime::logs::DEFAULT_POLICY,
    ) {
        let _ = log.append(format!("[{}] {error}\n", unix_timestamp()).as_bytes());
    }
}

fn run_service() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_daemon::run()
    }
    #[cfg(not(windows))]
    {
        serve_with_shutdown(Arc::new(AtomicBool::new(false)))
    }
}

fn paths() -> Paths {
    #[cfg(target_os = "macos")]
    {
        Paths {
            install_dir: PathBuf::from("/Library/PrivilegedHelperTools/Vela"),
            data_dir: PathBuf::from("/Library/Application Support/Vela"),
        }
    }
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\ProgramData"));
        Paths {
            install_dir: root.join("Vela"),
            data_dir: root.join("Vela"),
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Paths {
            install_dir: PathBuf::from("/usr/local/lib/vela"),
            data_dir: PathBuf::from("/var/lib/vela"),
        }
    }
}

fn arg_value<'a>(args: &'a [String], name: &str) -> Result<&'a str, String> {
    args.iter()
        .position(|value| value == name)
        .and_then(|index| args.get(index + 1))
        .map(String::as_str)
        .ok_or_else(|| format!("missing argument: {name}"))
}

fn install(args: &[String]) -> Result<(), String> {
    require_root()?;
    let core = PathBuf::from(arg_value(args, "--core")?);
    // Prefer a private token file: command-line arguments are visible in the
    // process table and often end up in audit logs.
    let token = if let Ok(path) = arg_value(args, "--token-file") {
        let token = fs::read_to_string(path)
            .map_err(|error| format!("cannot read helper token file: {error}"))?
            .trim()
            .to_string();
        let _ = fs::remove_file(path);
        token
    } else {
        arg_value(args, "--token")?.to_string()
    };
    if !core.is_file() {
        return Err(format!("core binary not found: {}", core.display()));
    }
    if token.len() < 32 {
        return Err("helper token is too short".into());
    }

    #[cfg(target_os = "windows")]
    stop_windows_service_for_upgrade()?;
    #[cfg(target_os = "linux")]
    stop_linux_service_for_upgrade();

    let paths = paths();
    fs::create_dir_all(&paths.install_dir).map_err(io_error)?;
    fs::create_dir_all(&paths.data_dir).map_err(io_error)?;
    #[cfg(target_os = "windows")]
    harden_windows_dirs(&paths)?;
    restrict_dir(&paths.data_dir);
    let _ = fs::remove_file(paths.data_dir.join("service.log"));
    #[cfg(target_os = "macos")]
    {
        set_root_owned(&paths.install_dir)?;
        set_root_owned(&paths.data_dir)?;
    }

    let current = std::env::current_exe().map_err(io_error)?;
    let helper_dest = paths.install_dir.join(exe_name("vela-helper"));
    if current != helper_dest {
        copy_file_retry(&current, &helper_dest)?;
    }
    set_executable(&helper_dest)?;

    let core_dest = paths.install_dir.join(exe_name("mihomo"));
    copy_file_retry(&core, &core_dest)?;
    set_executable(&core_dest)?;
    #[cfg(target_os = "macos")]
    {
        set_root_owned(&helper_dest)?;
        set_root_owned(&core_dest)?;
    }
    match inspect_core_version(&core_dest) {
        Some(version) => {
            write_private(&paths.data_dir.join("core.version"), version.as_bytes())?;
        }
        None => {
            // Never keep a stale version from a previous core: the app compares
            // it exactly and would falsely report the helper as current.
            let _ = fs::remove_file(paths.data_dir.join("core.version"));
        }
    }

    #[cfg(windows)]
    {
        let candidates = [core.parent(), current.parent()]
            .into_iter()
            .flatten()
            .map(|dir| dir.join("wintun.dll"));
        let wintun = candidates
            .into_iter()
            .find(|path| path.is_file())
            .ok_or("缺少 wintun.dll，无法安装 TUN 助手；请重新安装完整应用")?;
        copy_file_retry(&wintun, &paths.install_dir.join("wintun.dll"))?;
    }

    write_private(&paths.data_dir.join("helper.token"), token.as_bytes())?;
    cleanup_stale_process(&paths);

    #[cfg(target_os = "macos")]
    install_macos_service(&paths, &helper_dest)?;
    #[cfg(target_os = "windows")]
    install_windows_service(&paths, &helper_dest)?;
    #[cfg(target_os = "linux")]
    install_linux_service(&paths, &helper_dest)?;
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        return Err("this helper does not support this operating system".into());
    }

    println!("Vela helper installed");
    Ok(())
}

fn uninstall(_args: &[String]) -> Result<(), String> {
    require_root()?;
    let paths = paths();
    #[cfg(target_os = "macos")]
    uninstall_macos_service()?;
    #[cfg(target_os = "windows")]
    uninstall_windows_service()?;
    #[cfg(target_os = "linux")]
    uninstall_linux_service()?;
    cleanup_stale_process(&paths);
    let _ = fs::remove_dir_all(&paths.install_dir);
    let _ = fs::remove_dir_all(&paths.data_dir);
    println!("Vela helper removed");
    Ok(())
}

fn serve_with_shutdown(stopping: Arc<AtomicBool>) -> Result<(), String> {
    let paths = paths();
    let token = fs::read_to_string(paths.data_dir.join("helper.token"))
        .map_err(|error| format!("cannot read helper token: {error}"))?
        .trim()
        .to_string();
    if token.len() < 32 {
        return Err("invalid helper token".into());
    }
    cleanup_stale_process(&paths);
    let _ = vela_runtime::logs::cleanup(
        &paths.data_dir.join("core.log"),
        vela_runtime::logs::DEFAULT_POLICY,
    );

    let state = Arc::new(State {
        lifecycle: Mutex::new(()),
        stopping: Arc::clone(&stopping),
        inner: Mutex::new(Inner {
            child: None,
            log_pumps: None,
            pid: None,
            started: None,
            started_at: None,
            last_heartbeat: Instant::now(),
            last_error: None,
            tun_interfaces: Vec::new(),
            tun_probed: false,
        }),
        geo: Mutex::new(()),
        log: Mutex::new(
            vela_runtime::logs::RotatingLog::open(
                &paths.data_dir.join("helper.log"),
                vela_runtime::logs::DEFAULT_POLICY,
            )
            .map_err(io_error)?,
        ),
        paths,
        token,
    });

    let monitor = Arc::clone(&state);
    thread::spawn(move || {
        while !monitor.stopping.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_secs(5));
            let _operation = lock_recover(&monitor.lifecycle);
            let stop_reason = {
                let mut inner = lock_recover(&monitor.inner);
                if inner.child.is_some() && inner.last_heartbeat.elapsed() > HEARTBEAT_TIMEOUT {
                    Some("core stopped because the app stopped responding".into())
                } else {
                    if let Some(child) = inner.child.as_mut() {
                        match child.try_wait() {
                            Ok(Some(status)) => Some(format!("core exited with {status}")),
                            Ok(None) => None,
                            Err(error) => {
                                inner.last_error = Some(format!("core status error: {error}"));
                                None
                            }
                        }
                    } else {
                        None
                            }
                }
            };
            if let Some(reason) = stop_reason {
                stop_child_locked(&monitor);
                lock_recover(&monitor.inner).last_error = Some(reason);
            }
        }
    });

    let listener = TcpListener::bind(HELPER_ADDRESS)
        .map_err(|error| format!("cannot listen on {HELPER_ADDRESS}: {error}"))?;
    helper_log(&state, "helper service listening");
    listener.set_nonblocking(true).map_err(io_error)?;
    let clients = Arc::new(AtomicUsize::new(0));
    let pending = Arc::new(AtomicUsize::new(0));
    while !stopping.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Err(error) = spawn_client(
                    stream,
                    Arc::clone(&state),
                    Arc::clone(&clients),
                    Arc::clone(&pending),
                ) {
                    helper_log(&state, &format!("cannot start request worker: {error}"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(error) => {
                helper_log(&state, &format!("accept failed: {error}"));
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    stop_child(&state);
    Ok(())
}

fn spawn_client(
    stream: TcpStream,
    state: Arc<State>,
    clients: Arc<AtomicUsize>,
    pending: Arc<AtomicUsize>,
) -> std::io::Result<Option<thread::JoinHandle<()>>> {
    thread::Builder::new()
        .name("helper-request".into())
        .spawn(move || {
            // Authenticate before taking one of the few dispatch slots. A local
            // process that cannot present the token can only hold a bounded
            // handshake slot for a couple of seconds, never the heartbeat path.
            let Some(_handshake) = ClientPermit::acquire(&pending, MAX_PENDING_CLIENTS) else {
                return;
            };
            let mut stream = stream;
            if !authenticate(&mut stream, &state) {
                return;
            }
            drop(_handshake);
            let Some(_permit) = ClientPermit::acquire(&clients, MAX_CLIENTS) else {
                reject_busy(stream);
                return;
            };
            if let Err(error) = handle_client(stream, &state) {
                helper_log(&state, &format!("request failed: {error}"));
            }
        })
        .map(Some)
}

fn reject_busy(mut stream: TcpStream) {
    // Drain what the peer already sent so closing does not turn the response
    // into a TCP reset, then report the temporary overload.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut sink = [0u8; 4096];
    let mut drained = 0usize;
    while drained < 1024 * 1024 {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(count) => drained += count,
        }
    }
    let _ = write_response(&mut stream, HelperResponse::error("helper is busy"));
}

fn authenticate(stream: &mut TcpStream, state: &State) -> bool {
    let deadline = Instant::now() + AUTH_TIMEOUT;
    let result = (|| -> std::io::Result<Vec<u8>> {
        use std::io::Read as _;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(AUTH_TIMEOUT))?;
        let mut length = [0u8; 2];
        stream.read_exact(&mut length)?;
        let length = u16::from_be_bytes(length) as usize;
        if length == 0 || length > 256 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid token length",
            ));
        }
        let mut token = vec![0u8; length];
        stream.read_exact(&mut token)?;
        if Instant::now() > deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "authentication timed out",
            ));
        }
        Ok(token)
    })();
    match result {
        Ok(token) if constant_time_eq(&token, state.token.as_bytes()) => true,
        _ => {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let _ = write_response(stream, HelperResponse::error("unauthorized"));
            false
        }
    }
}

fn read_request(stream: &mut TcpStream, deadline: Instant) -> std::io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    let mut chunk = [0; 8192];
    while buffer.len() <= MAX_REQUEST_BYTES {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "request timed out")
            })?;
        // A per-read timeout alone lets a slow sender keep a worker forever.
        stream.set_read_timeout(Some(remaining))?;
        let limit = chunk.len().min(MAX_REQUEST_BYTES + 1 - buffer.len());
        match stream.read(&mut chunk[..limit]) {
            Ok(0) => break,
            Ok(count) => {
                if buffer.len() + count > buffer.capacity() {
                    let capacity =
                        (buffer.capacity().max(chunk.len()) * 2).min(MAX_REQUEST_BYTES + 1);
                    buffer.reserve_exact(capacity - buffer.len());
                }
                buffer.extend_from_slice(&chunk[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(buffer)
}

fn handle_client(mut stream: TcpStream, state: &State) -> Result<(), String> {
    // Accepted sockets can inherit the listener's nonblocking flag on macOS.
    // Read the complete request with timeouts, including delayed fragments.
    stream.set_nonblocking(false).map_err(io_error)?;
    stream
        .set_write_timeout(Some(REQUEST_TIMEOUT))
        .map_err(io_error)?;

    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let buffer = read_request(&mut stream, deadline).map_err(io_error)?;
    if buffer.len() > MAX_REQUEST_BYTES {
        write_response(&mut stream, HelperResponse::error("request is too large"))?;
        return Ok(());
    }
    let request: HelperRequest =
        serde_json::from_slice(&buffer).map_err(|error| format!("invalid request: {error}"))?;
    if !constant_time_eq(request.token.as_bytes(), state.token.as_bytes()) {
        write_response(&mut stream, HelperResponse::error("unauthorized"))?;
        return Ok(());
    }
    let response = dispatch(state, request.command);
    write_response(&mut stream, response)
}

fn dispatch(state: &State, command: HelperCommand) -> HelperResponse {
    match command {
        HelperCommand::GeoIpChunk {
            data,
            offset,
            final_chunk,
            sha256,
        } => match install_geo_chunk(state, &data, offset, final_chunk, &sha256) {
            Ok(()) => HelperResponse::ok(None),
            Err(e) => HelperResponse::error(e),
        },
        HelperCommand::Ping => HelperResponse::ok(Some(status(state))),
        HelperCommand::Heartbeat => {
            let _operation = lock_recover(&state.lifecycle);
            lock_recover(&state.inner).last_heartbeat = Instant::now();
            HelperResponse::ok(Some(status(state)))
        }
        HelperCommand::Status => HelperResponse::ok(Some(status(state))),
        HelperCommand::Logs { tail } => {
            let count = tail.unwrap_or(120).clamp(1, 500);
            let mut logs = read_tail(&state.paths.data_dir.join("helper.log"), count);
            logs.extend(read_tail(&state.paths.data_dir.join("core.log"), count));
            HelperResponse {
                logs: Some(logs),
                ..HelperResponse::ok(Some(status(state)))
            }
        }
        HelperCommand::Stop => {
            stop_child(state);
            HelperResponse::ok(Some(status(state)))
        }
        HelperCommand::Start { config } => {
            if let Err(error) = start_core(state, &config) {
                lock_recover(&state.inner).last_error = Some(error.clone());
                HelperResponse {
                    ok: false,
                    error: Some(error),
                    status: Some(status(state)),
                    logs: Some(read_tail(&state.paths.data_dir.join("core.log"), 80)),
                    version: HELPER_VERSION.into(),
                }
            } else {
                HelperResponse::ok(Some(status(state)))
            }
        }
    }
}

fn status(state: &State) -> HelperStatus {
    maybe_probe_tun(state);
    let inner = lock_recover(&state.inner);
    HelperStatus {
        running: inner.child.is_some(),
        pid: inner.pid,
        started_at: inner.started_at.clone(),
        uptime_secs: inner.started.map(|value| value.elapsed().as_secs()),
        last_error: inner.last_error.clone(),
        core_version: fs::read_to_string(state.paths.data_dir.join("core.version"))
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty()),
        tun_interfaces: inner.tun_interfaces.clone(),
        version: HELPER_VERSION.into(),
    }
}

#[cfg(target_os = "macos")]
fn maybe_probe_tun(state: &State) {
    let (pid, started) = {
        let inner = lock_recover(&state.inner);
        if inner.tun_probed {
            return;
        }
        let (Some(pid), Some(started)) = (inner.pid, inner.started) else {
            return;
        };
        if started.elapsed() < Duration::from_secs(1) {
            return;
        }
        (pid, started)
    };

    let mut command = vela_runtime::background_command("lsof");
    command.args(["-nP", "-a", "-p", &pid.to_string(), "-Fn"]);
    let Ok(output) = vela_runtime::probe::command_output(command, Duration::from_millis(1500))
    else {
        return;
    };
    let names = parse_utun_names(&String::from_utf8_lossy(&output.stdout));

    let mut inner = lock_recover(&state.inner);
    if inner.pid != Some(pid) {
        return;
    }
    inner.tun_probed = !(names.is_empty() && started.elapsed() < Duration::from_secs(30));
    if !names.is_empty() {
        inner.tun_interfaces = names;
    }
}

#[cfg(not(target_os = "macos"))]
fn maybe_probe_tun(_state: &State) {}

#[cfg(target_os = "macos")]
fn parse_utun_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in text.lines() {
        if !line.contains("com.apple.net.utun_control") {
            continue;
        }
        let Some(rest) = line.rsplit("unit ").next() else {
            continue;
        };
        let Some(unit) = rest
            .split(|character: char| !character.is_ascii_digit())
            .next()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some(number) = unit.checked_sub(1) {
            names.push(format!("utun{number}"));
        }
    }
    names.sort();
    names.dedup();
    names
}

fn inspect_core_version(path: &Path) -> Option<String> {
    let output = vela_runtime::probe::version_output(path).ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Match the app-side parser: prefer the mihomo/clash banner line so a
    // leading warning line cannot make the two version strings disagree.
    let lines = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    lines
        .iter()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            (lower.contains("mihomo") || lower.contains("clash meta"))
                && line
                    .split(|character: char| !character.is_ascii_digit())
                    .filter(|part| !part.is_empty())
                    .count()
                    >= 2
        })
        .or_else(|| lines.first())
        .map(|line| line.chars().take(160).collect())
}

fn start_core(state: &State, config: &str) -> Result<(), String> {
    let _operation = lock_recover(&state.lifecycle);
    if state.stopping.load(Ordering::SeqCst) {
        return Err("helper service is stopping".into());
    }
    if config.len() > MAX_REQUEST_BYTES {
        return Err("config is too large".into());
    }
    stop_child_locked(state);
    {
        let _geo = lock_recover(&state.geo);
        apply_pending_geo(state);
    }
    fs::create_dir_all(&state.paths.data_dir).map_err(io_error)?;
    let config_path = state.paths.data_dir.join("config.yaml");
    write_private_in_place(&config_path, config.as_bytes())?;
    let core = state.paths.install_dir.join(exe_name("mihomo"));
    if !core.is_file() {
        return Err(format!("mihomo is missing at {}", core.display()));
    }
    let log = vela_runtime::logs::RotatingLog::open(
        &state.paths.data_dir.join("core.log"),
        vela_runtime::logs::DEFAULT_POLICY,
    )
    .map_err(io_error)?;
    let mut command = vela_runtime::background_command(&core);
    command
        .arg("-d")
        .arg(&state.paths.data_dir)
        .arg("-f")
        .arg(&config_path)
        .current_dir(&state.paths.data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start mihomo: {error}"))?;
    let log_pumps = vela_runtime::logs::capture_child(&mut child, log);
    let pid = child.id();
    {
        let mut inner = lock_recover(&state.inner);
        inner.child = Some(child);
        inner.log_pumps = Some(log_pumps);
        inner.pid = Some(pid);
        inner.started = Some(Instant::now());
        inner.started_at = Some(unix_timestamp());
        inner.last_heartbeat = Instant::now();
        inner.last_error = None;
        inner.tun_interfaces.clear();
        inner.tun_probed = false;
    }
    if let Err(error) = fs::write(state.paths.data_dir.join("core.pid"), pid.to_string()) {
        stop_child_locked(state);
        return Err(io_error(error));
    }
    helper_log(state, &format!("mihomo started with pid {pid}"));
    thread::sleep(Duration::from_millis(350));
    let error = {
        let mut inner = lock_recover(&state.inner);
        match inner.child.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => None,
            Some(Ok(Some(exit))) => Some(format!("mihomo exited during startup ({exit})")),
            Some(Err(error)) => Some(format!("cannot check mihomo startup: {error}")),
            None => Some("mihomo stopped during startup".into()),
        }
    };
    if let Some(error) = error {
        stop_child_locked(state);
        lock_recover(&state.inner).last_error = Some(error.clone());
        return Err(error);
    }
    Ok(())
}

fn stop_child(state: &State) {
    let _operation = lock_recover(&state.lifecycle);
    stop_child_locked(state);
}

// The caller holds lifecycle through publication, termination and log draining.
fn stop_child_locked(state: &State) {
    let (mut child, pumps) = {
        let mut inner = lock_recover(&state.inner);
        let child = inner.child.take();
        inner.pid = None;
        inner.started = None;
        inner.started_at = None;
        inner.tun_interfaces.clear();
        inner.tun_probed = false;
        (child, inner.log_pumps.take())
    };
    if let Some(mut child) = child.take() {
        #[cfg(unix)]
        {
            // Once try_wait reaps the child its PID may be reused. Check first
            // and signal through libc so the check and the signal are adjacent
            // (a still-unreaped zombie keeps the PID reserved).
            if child.try_wait().ok().flatten().is_none() {
                unsafe {
                    libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
                }
            }
        }
        #[cfg(windows)]
        {
            // mihomo has no console window or graceful close message here.
            let _ = child.kill();
        }
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
    if let Some(pumps) = pumps {
        pumps.finish();
    }
    // Terminating the Windows core does not run sing-tun's graceful Close(),
    // which is where it flushes the Windows DNS cache containing Fake-IP
    // answers. Clear it here even when the app is no longer responding.
    #[cfg(windows)]
    {
        let flushed = vela_runtime::flush_dns_cache();
        helper_log(
            state,
            if flushed {
                "windows dns resolver cache flushed"
            } else {
                "windows dns resolver cache flush failed"
            },
        );
    }
    let _ = fs::remove_file(state.paths.data_dir.join("core.pid"));
    helper_log(state, "mihomo stopped");
}

fn cleanup_stale_process(paths: &Paths) {
    let pid_file = paths.data_dir.join("core.pid");
    let Ok(text) = fs::read_to_string(&pid_file) else {
        return;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        let _ = fs::remove_file(pid_file);
        return;
    };
    if process_looks_like_core(pid, paths) {
        #[cfg(unix)]
        {
            let _ = vela_runtime::background_command("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = vela_runtime::background_command("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .status();
            let _ = vela_runtime::flush_dns_cache();
        }
    }
    let _ = fs::remove_file(pid_file);
}

#[cfg(unix)]
fn process_looks_like_core(pid: u32, paths: &Paths) -> bool {
    vela_runtime::background_command("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .map(|output| {
            let text = String::from_utf8_lossy(&output.stdout);
            text.contains(
                paths
                    .install_dir
                    .join(exe_name("mihomo"))
                    .to_string_lossy()
                    .as_ref(),
            ) && text.contains(
                paths
                    .data_dir
                    .join("config.yaml")
                    .to_string_lossy()
                    .as_ref(),
            )
        })
        .unwrap_or(false)
}

#[cfg(windows)]
fn process_looks_like_core(pid: u32, paths: &Paths) -> bool {
    let script = format!(
        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}'; if ($p) {{ [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); [Console]::Write($p.CommandLine) }}"
    );
    vela_runtime::background_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map(|output| {
            let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
            output.status.success()
                && text.contains(
                    &paths
                        .install_dir
                        .join(exe_name("mihomo"))
                        .to_string_lossy()
                        .to_lowercase(),
                )
                && text.contains(
                    &paths
                        .data_dir
                        .join("config.yaml")
                        .to_string_lossy()
                        .to_lowercase(),
                )
        })
        .unwrap_or(false)
}

fn write_response(stream: &mut TcpStream, response: HelperResponse) -> Result<(), String> {
    let encoded = serde_json::to_vec(&response).map_err(|error| error.to_string())?;
    stream.write_all(&encoded).map_err(io_error)?;
    stream.flush().map_err(io_error)
}

fn read_tail(path: &Path, count: usize) -> Vec<String> {
    vela_runtime::logs::tail(path, count)
}

fn helper_log(state: &State, message: &str) {
    let line = format!("[{}] {message}\n", unix_timestamp());
    if let Ok(mut log) = state.log.lock() {
        let _ = log.append(line.as_bytes());
    }
}

fn unix_timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    seconds.to_string()
}

fn require_root() -> Result<(), String> {
    #[cfg(unix)]
    {
        let output = vela_runtime::background_command("id")
            .arg("-u")
            .output()
            .map_err(io_error)?;
        let uid = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if uid != "0" {
            return Err("administrator privileges are required".into());
        }
    }
    #[cfg(windows)]
    {
        let output = vela_runtime::background_command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "if (([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { exit 0 } else { exit 1 }"])
            .output()
            .map_err(io_error)?;
        if !output.status.success() {
            return Err("administrator privileges are required".into());
        }
    }
    Ok(())
}

fn exe_name(base: &str) -> String {
    #[cfg(windows)]
    {
        format!("{base}.exe")
    }
    #[cfg(not(windows))]
    {
        base.to_string()
    }
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path).map_err(io_error)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).map_err(io_error)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn copy_file_retry(source: &Path, destination: &Path) -> Result<(), String> {
    // Replace the inode on Unix so upgrades never truncate a running helper
    // or core executable (and do not reuse its macOS signature cache).
    #[cfg(unix)]
    {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let staging = destination.with_extension(format!("{}.{nonce}.staging", std::process::id()));
        let result = fs::copy(source, &staging).and_then(|_| fs::rename(&staging, destination));
        let _ = fs::remove_file(&staging);
        result.map_err(io_error)
    }
    #[cfg(not(unix))]
    {
        let mut last_error = None;
        for _ in 0..20 {
            match fs::copy(source, destination) {
                Ok(_) => return Ok(()),
                Err(error) => {
                    last_error = Some(error);
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
        Err(format!(
            "cannot copy {} to {}: {}",
            source.display(),
            destination.display(),
            last_error
                .map(|error| error.to_string())
                .unwrap_or_default()
        ))
    }
}

fn restrict_file(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(io_error)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn restrict_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

#[cfg(target_os = "macos")]
fn install_macos_service(_paths: &Paths, helper: &Path) -> Result<(), String> {
    let plist_path = PathBuf::from(format!("/Library/LaunchDaemons/{HELPER_LABEL}.plist"));
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{HELPER_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{helper}</string>
    <string>--serve</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
        helper = xml_escape(&helper.to_string_lossy()),
        log = "/dev/null"
    );
    fs::write(&plist_path, plist).map_err(io_error)?;
    set_root_owned(&plist_path)?;
    let _ = vela_runtime::background_command("launchctl")
        .args(["bootout", "system", plist_path.to_string_lossy().as_ref()])
        .status();
    let bootstrap = vela_runtime::background_command("launchctl")
        .args(["bootstrap", "system", plist_path.to_string_lossy().as_ref()])
        .status()
        .map_err(io_error)?;
    if !bootstrap.success() {
        return Err("launchctl could not start the helper service".into());
    }
    let _ = vela_runtime::background_command("launchctl")
        .args(["kickstart", "-k", &format!("system/{HELPER_LABEL}")])
        .status();
    Ok(())
}

#[cfg(target_os = "macos")]
fn uninstall_macos_service() -> Result<(), String> {
    let plist_path = format!("/Library/LaunchDaemons/{HELPER_LABEL}.plist");
    let _ = vela_runtime::background_command("launchctl")
        .args(["bootout", "system", &plist_path])
        .status();
    let _ = fs::remove_file(plist_path);
    Ok(())
}

#[cfg(target_os = "macos")]
fn set_root_owned(path: &Path) -> Result<(), String> {
    let output = vela_runtime::background_command("chown")
        .args(["root:wheel", path.to_string_lossy().as_ref()])
        .output()
        .map_err(io_error)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(target_os = "windows")]
fn stop_windows_service_for_upgrade() -> Result<(), String> {
    windows_daemon::uninstall()
}

#[cfg(target_os = "windows")]
fn harden_windows_dirs(paths: &Paths) -> Result<(), String> {
    for path in [&paths.install_dir, &paths.data_dir] {
        let metadata = fs::symlink_metadata(path).map_err(io_error)?;
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(format!(
                    "refusing to install into a reparse point: {}",
                    path.display()
                ));
            }
        }
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "refusing to install into a symlink: {}",
                path.display()
            ));
        }
    }
    windows_permissions::harden(&paths.install_dir)?;
    if paths.data_dir != paths.install_dir {
        windows_permissions::harden(&paths.data_dir)?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn install_windows_service(_paths: &Paths, helper: &Path) -> Result<(), String> {
    windows_daemon::install(helper)
}

#[cfg(target_os = "windows")]
fn uninstall_windows_service() -> Result<(), String> {
    windows_daemon::uninstall()
}

#[cfg(target_os = "linux")]
fn install_linux_service(_paths: &Paths, helper: &Path) -> Result<(), String> {
    let unit_path = PathBuf::from("/etc/systemd/system/vela-helper.service");
    let unit = format!(
        "[Unit]\n\
         Description=Vela privileged helper\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} --serve\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        helper.display()
    );
    fs::write(&unit_path, unit).map_err(io_error)?;
    vela_runtime::background_command("systemctl")
        .args(["daemon-reload"])
        .status()
        .map_err(io_error)?;
    let enabled = vela_runtime::background_command("systemctl")
        .args(["enable", "vela-helper.service"])
        .status()
        .map_err(io_error)?;
    if !enabled.success() {
        return Err("systemctl could not enable the Vela helper service".into());
    }
    let started = vela_runtime::background_command("systemctl")
        .args(["restart", "vela-helper.service"])
        .status()
        .map_err(io_error)?;
    if !started.success() {
        return Err("systemctl could not start the Vela helper service".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn stop_linux_service_for_upgrade() {
    let _ = vela_runtime::background_command("systemctl")
        .args(["stop", "vela-helper.service"])
        .status();
}

#[cfg(target_os = "linux")]
fn uninstall_linux_service() -> Result<(), String> {
    let _ = vela_runtime::background_command("systemctl")
        .args(["stop", "vela-helper.service"])
        .status();
    let _ = vela_runtime::background_command("systemctl")
        .args(["disable", "vela-helper.service"])
        .status();
    let _ = fs::remove_file("/etc/systemd/system/vela-helper.service");
    let _ = vela_runtime::background_command("systemctl")
        .args(["daemon-reload"])
        .status();
    Ok(())
}

// Authenticated chunks can only replace this one managed resource, never an arbitrary root path.
fn install_geo_chunk(
    state: &State,
    data: &str,
    offset: u64,
    final_chunk: bool,
    sha256: &str,
) -> Result<(), String> {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let _guard = lock_recover(&state.geo);
    if data.len() > 1024 * 1024 || offset > 128 * 1024 * 1024 {
        return Err("GeoIP chunk exceeds limit".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "Invalid GeoIP encoding")?;
    let upload = state.paths.data_dir.join("Country.mmdb.upload");
    let pending = state.paths.data_dir.join("Country.mmdb.pending");
    let mut options = OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if offset == 0 {
        options.truncate(true);
    } else {
        options.append(true);
    }
    // Root-owned directory; reject any externally substituted link.
    if fs::symlink_metadata(&upload).is_ok_and(|m| m.file_type().is_symlink())
        || fs::symlink_metadata(&pending).is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err("Invalid GeoIP target".into());
    }
    let mut file = options.open(&upload).map_err(io_error)?;
    restrict_file(&upload)?;
    if file.metadata().map_err(io_error)?.len() != offset {
        return Err("Unexpected GeoIP offset".into());
    }
    if offset + bytes.len() as u64 > 128 * 1024 * 1024 {
        return Err("GeoIP file exceeds limit".into());
    }
    file.write_all(&bytes).map_err(io_error)?;
    if final_chunk {
        file.sync_all().map_err(io_error)?;
        drop(file);
        let data = fs::read(&upload).map_err(io_error)?;
        if format!("{:x}", Sha256::digest(&data)) != sha256 {
            let _ = fs::remove_file(&upload);
            return Err("GeoIP digest mismatch".into());
        }
        if maxminddb::Reader::from_source(data).is_err() {
            let _ = fs::remove_file(&upload);
            return Err("Invalid MMDB database".into());
        }
        let target = state.paths.data_dir.join("Country.mmdb");
        if let Err(error) = fs::rename(&upload, &target) {
            // Windows keeps the running core's database mapped. Move the
            // validated upload to .pending and swap it when the core restarts.
            if target.is_file() && windows_sharing_violation(&error) {
                fs::rename(&upload, &pending).map_err(io_error)?;
                helper_log(
                    state,
                    "Country.mmdb is in use; update will apply on next start",
                );
                return Ok(());
            }
            let _ = fs::remove_file(&upload);
            return Err(io_error(error));
        }
    }
    Ok(())
}

fn windows_sharing_violation(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 1224))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn apply_pending_geo(state: &State) {
    let pending = state.paths.data_dir.join("Country.mmdb.pending");
    if !pending.is_file()
        || fs::symlink_metadata(&pending).is_ok_and(|m| m.file_type().is_symlink())
    {
        return;
    }
    let valid = fs::read(&pending)
        .ok()
        .is_some_and(|data| maxminddb::Reader::from_source(data).is_ok());
    if !valid {
        let _ = fs::remove_file(&pending);
        return;
    }
    let _ = fs::rename(&pending, state.paths.data_dir.join("Country.mmdb"));
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use base64::Engine;
    use sha2::{Digest, Sha256};

    #[cfg(unix)]
    #[test]
    fn upgrading_a_binary_preserves_the_running_inode() {
        let state = test_state();
        let source = state.paths.data_dir.join("new-binary");
        let destination = state.paths.data_dir.join("installed-binary");
        fs::write(&source, b"new executable").unwrap();
        fs::write(&destination, b"running executable").unwrap();
        let mut running = fs::File::open(&destination).unwrap();
        copy_file_retry(&source, &destination).unwrap();
        let mut previous = String::new();
        running.read_to_string(&mut previous).unwrap();
        assert_eq!(previous, "running executable");
        assert_eq!(fs::read(&destination).unwrap(), b"new executable");
        drop(running);
        fs::remove_dir_all(state.paths.data_dir).unwrap();
    }
    fn test_state() -> State {
        static NEXT_DIRECTORY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vela-helper-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::SeqCst),
        ));
        fs::create_dir(&dir).unwrap();
        State {
            lifecycle: Mutex::new(()),
            stopping: Arc::new(AtomicBool::new(false)),
            log: Mutex::new(
                vela_runtime::logs::RotatingLog::open(
                    &dir.join("helper.log"),
                    vela_runtime::logs::DEFAULT_POLICY,
                )
                .unwrap(),
            ),
            paths: Paths {
                install_dir: dir.clone(),
                data_dir: dir,
            },
            token: "test".into(),
            geo: Mutex::new(()),
            inner: Mutex::new(Inner {
                child: None,
                log_pumps: None,
                pid: None,
                started: None,
                started_at: None,
                last_heartbeat: Instant::now(),
                last_error: None,
                tun_interfaces: Vec::new(),
                tun_probed: false,
            }),
        }
    }

    #[cfg(unix)]
    #[test]
    fn stop_waits_for_an_in_progress_start_and_leaves_no_child() {
        let state = Arc::new(test_state());
        let dir = state.paths.data_dir.clone();
        let core = state.paths.install_dir.join(exe_name("mihomo"));
        fs::write(&core, "#!/bin/sh\nexec sleep 60\n").unwrap();
        set_executable(&core).unwrap();
        let config = dir.join("config.yaml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&config)
                .status()
                .unwrap()
                .success()
        );

        let starting = Arc::clone(&state);
        let start = thread::spawn(move || start_core(&starting, &"x".repeat(1024 * 1024)));
        // Opening the reader and consuming one byte proves Start reached its
        // config write. The remaining megabyte keeps it blocked before spawn.
        let mut reader = fs::File::open(&config).unwrap();
        reader.read_exact(&mut [0]).unwrap();
        let stopping = Arc::clone(&state);
        let (sent, received) = std::sync::mpsc::channel();
        let stop = thread::spawn(move || {
            stop_child(&stopping);
            sent.send(()).unwrap();
        });
        let stopped_before_start_finished =
            received.recv_timeout(Duration::from_millis(100)).is_ok();
        reader.read_to_end(&mut Vec::new()).unwrap();
        let started = start.join().unwrap();
        stop.join().unwrap();
        let running_after_stop = status(&state).running;
        // Clean up even on the unfixed path before asserting.
        stop_child(&state);
        drop(reader);
        drop(state);
        let _ = fs::remove_dir_all(dir);
        started.unwrap();
        assert!(
            !stopped_before_start_finished,
            "Stop returned while Start could still launch a core"
        );
        assert!(
            !running_after_stop,
            "a core was published after Stop completed"
        );
    }

    #[test]
    fn helper_waits_for_fragmented_requests_on_an_accepted_nonblocking_socket() {
        let state = Arc::new(test_state());
        let dir = state.paths.data_dir.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (server, _) = listener.accept().unwrap();
        // BSD/macOS may inherit this flag from a nonblocking listener. Set it
        // explicitly so the same delayed-body regression also runs on Linux.
        server.set_nonblocking(true).unwrap();
        client.write_all(b"{\"token\":\"test\",").unwrap();
        let (finished, result) = std::sync::mpsc::channel();
        let server_state = Arc::clone(&state);
        let thread = thread::spawn(move || {
            finished.send(handle_client(server, &server_state)).unwrap();
        });
        let early = result.recv_timeout(Duration::from_millis(50));
        let waited = matches!(early, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
        let write = client.write_all(b"\"command\":\"ping\"}");
        let _ = client.shutdown(std::net::Shutdown::Write);
        let mut response = Vec::new();
        let read = client.read_to_end(&mut response);
        let handled = match early {
            Ok(value) => value,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                result.recv_timeout(Duration::from_secs(2)).unwrap()
            }
            Err(error) => panic!("helper thread stopped unexpectedly: {error}"),
        };
        thread.join().unwrap();
        drop(state);
        fs::remove_dir_all(dir).unwrap();
        assert!(
            waited,
            "helper closed a connection before the request body was complete: {handled:?}"
        );
        write.unwrap();
        read.unwrap();
        handled.unwrap();
        let response: HelperResponse = serde_json::from_slice(&response).unwrap();
        assert!(response.ok);
    }

    fn socket_pair(listener: &TcpListener) -> (TcpStream, TcpStream) {
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    #[test]
    fn request_workers_reject_excess_clients_and_reuse_released_slots() {
        let state = Arc::new(test_state());
        let dir = state.paths.data_dir.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let clients = Arc::new(AtomicUsize::new(0));
        let pending = Arc::new(AtomicUsize::new(0));
        let mut connections = Vec::new();
        for _ in 0..MAX_CLIENTS {
            let (mut client, server) = socket_pair(&listener);
            let worker = spawn_client(
                server,
                Arc::clone(&state),
                Arc::clone(&clients),
                Arc::clone(&pending),
            )
            .unwrap()
            .unwrap();
            let mut auth = vec![0u8, 4];
            auth.extend_from_slice(b"test");
            auth.extend_from_slice(b"{\"token\":\"test\",");
            client.write_all(&auth).unwrap();
            connections.push((client, worker));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while clients.load(Ordering::Acquire) < MAX_CLIENTS && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(clients.load(Ordering::Acquire), MAX_CLIENTS);

        let (mut rejected, server) = socket_pair(&listener);
        spawn_client(
            server,
            Arc::clone(&state),
            Arc::clone(&clients),
            Arc::clone(&pending),
        )
        .unwrap()
        .unwrap();
        let mut auth = vec![0u8, 4];
        auth.extend_from_slice(b"test");
        auth.extend_from_slice(b"{\"token\":\"test\",\"command\":\"ping\"}");
        rejected.write_all(&auth).unwrap();
        rejected.shutdown(std::net::Shutdown::Write).unwrap();
        rejected
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut response = Vec::new();
        rejected.read_to_end(&mut response).unwrap();
        let response: HelperResponse = serde_json::from_slice(&response).unwrap();
        assert!(!response.ok);
        assert!(response.error.unwrap_or_default().contains("busy"));

        let (client, worker) = connections.pop().unwrap();
        drop(client);
        worker.join().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while clients.load(Ordering::Acquire) >= MAX_CLIENTS && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let (mut client, server) = socket_pair(&listener);
        let worker = spawn_client(
            server,
            Arc::clone(&state),
            Arc::clone(&clients),
            Arc::clone(&pending),
        )
        .unwrap()
        .unwrap();
        let mut request = vec![0u8, 4];
        request.extend_from_slice(b"test");
        request.extend_from_slice(b"{\"token\":\"test\",\"command\":\"ping\"}");
        client.write_all(&request).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        assert!(
            serde_json::from_slice::<HelperResponse>(&response)
                .unwrap()
                .ok
        );
        worker.join().unwrap();
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trickled_request_cannot_extend_the_absolute_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (mut client, mut server) = socket_pair(&listener);
        let deadline = Instant::now() + Duration::from_millis(250);
        let worker = thread::spawn(move || read_request(&mut server, deadline));
        // Keep sending more often than the timeout, without ever sending EOF.
        let writer = thread::spawn(move || {
            for _ in 0..40 {
                if client.write_all(b" ").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        });
        let error = worker.join().unwrap().unwrap_err();
        let finished = Instant::now();
        writer.join().unwrap();
        assert!(matches!(
            error.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ));
        assert!(finished < deadline + Duration::from_millis(500));
    }

    #[test]
    fn request_limit_accepts_full_size_and_rejects_one_extra_byte() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        for length in [MAX_REQUEST_BYTES, MAX_REQUEST_BYTES + 1] {
            let (mut client, mut server) = socket_pair(&listener);
            let writer = thread::spawn(move || {
                client.write_all(&vec![b'x'; length]).unwrap();
                client.shutdown(std::net::Shutdown::Write).unwrap();
            });
            let request = read_request(&mut server, Instant::now() + REQUEST_TIMEOUT).unwrap();
            writer.join().unwrap();
            assert_eq!(request.len(), length);
            assert!(request.capacity() <= MAX_REQUEST_BYTES + 1);
        }
    }

    #[test]
    fn rejected_geo_chunks_never_replace_the_installed_resource() {
        let state = test_state();
        let path = state.paths.data_dir.join("Country.mmdb");
        fs::write(&path, b"old-resource").unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(b"not-a-database");
        assert!(install_geo_chunk(&state, &data, 12, false, "bad").is_err());
        assert!(install_geo_chunk(&state, &data, 0, true, "bad").is_err());
        let digest = format!("{:x}", Sha256::digest(b"not-a-database"));
        assert!(install_geo_chunk(&state, &data, 0, true, &digest).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old-resource");
        assert!(!state.paths.data_dir.join("Country.mmdb.pending").exists());
        assert!(!state.paths.data_dir.join("Country.mmdb.upload").exists());
        assert!(install_geo_chunk(&state, "not-base64", 0, true, &digest).is_err());
        fs::write(state.paths.data_dir.join("Country.mmdb.pending"), b"corrupt-pending").unwrap();
        apply_pending_geo(&state);
        assert_eq!(fs::read(&path).unwrap(), b"old-resource");
        assert!(!state.paths.data_dir.join("Country.mmdb.pending").exists());
        let dir = state.paths.data_dir.clone();
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn geo_transfer_rejects_a_substituted_symlink() {
        let state = test_state();
        let original = state.paths.data_dir.join("protected");
        fs::write(&original, b"protected").unwrap();
        std::os::unix::fs::symlink(&original, state.paths.data_dir.join("Country.mmdb.pending"))
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(b"new");
        assert!(install_geo_chunk(&state, &data, 0, false, "").is_err());
        assert_eq!(fs::read(original).unwrap(), b"protected");
        let dir = state.paths.data_dir.clone();
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }
}
