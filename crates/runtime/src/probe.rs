//! Short-lived executable inspection with a deadline and bounded pipe reads.
use std::{
    io::{self, Read},
    path::Path,
    process::{Child, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const OUTPUT_LIMIT: usize = 32 * 1024;

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        // This child was started in its own group; also close pipes inherited
        // by wrapper-script children, including when the wrapper already exited.
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn version_output(path: &Path) -> io::Result<Output> {
    output(path, Duration::from_secs(3))
}

fn output(path: &Path, timeout: Duration) -> io::Result<Output> {
    let mut command = crate::background_command(path);
    command.arg("-v");
    command_output(command, timeout)
}

/// Capture a short command without letting a stalled process or inherited pipe
/// keep its caller blocked indefinitely. Each output stream is bounded to 32 KiB.
pub fn command_output(mut command: std::process::Command, timeout: Duration) -> io::Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let (tx, rx) = mpsc::channel();
    let pipes: [Box<dyn Read + Send>; 2] = [
        Box::new(child.stdout.take().unwrap()),
        Box::new(child.stderr.take().unwrap()),
    ];
    for (index, pipe) in pipes.into_iter().enumerate() {
        let tx = tx.clone();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe
                .take((OUTPUT_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .and_then(|_| {
                    if bytes.len() > OUTPUT_LIMIT {
                        Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "command output exceeds limit",
                        ))
                    } else {
                        Ok(bytes)
                    }
                });
            let _ = tx.send((index, result));
        });
    }
    drop(tx);
    let deadline = Instant::now() + timeout;
    let mut buffers = [None, None];
    let result = loop {
        while let Ok((index, result)) = rx.try_recv() {
            match result {
                Ok(bytes) => buffers[index] = Some(bytes),
                Err(error) => {
                    terminate(&mut child);
                    return Err(error);
                }
            }
        }
        match child.try_wait() {
            Ok(Some(status)) if buffers.iter().all(Option::is_some) => {
                break Ok(Output {
                    status,
                    stdout: buffers[0].take().unwrap(),
                    stderr: buffers[1].take().unwrap(),
                });
            }
            Err(error) => break Err(error),
            _ => {}
        }
        if Instant::now() >= deadline {
            break Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "command timed out (child exited: {}; stdout closed: {}; stderr closed: {})",
                    child.try_wait().ok().flatten().is_some(),
                    buffers[0].is_some(),
                    buffers[1].is_some(),
                ),
            ));
        }
        thread::sleep(Duration::from_millis(10));
    };
    if result.is_err() {
        terminate(&mut child);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(text: &str) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "pinroute-probe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn real_process_output_timeout_and_inherited_pipes_are_bounded() {
        for body in ["exec sleep 30", "sleep 30 & exit 0"] {
            let path = script(body);
            let start = Instant::now();
            assert_eq!(
                output(&path, Duration::from_millis(200))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::TimedOut
            );
            assert!(start.elapsed() < Duration::from_secs(2));
            std::fs::remove_file(path).unwrap();
        }
        let path = script("while :; do printf 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\\n'; done");
        assert_eq!(
            output(&path, Duration::from_secs(2)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        std::fs::remove_file(path).unwrap();
        let path = script("echo 'Mihomo Meta v1.19.33'; echo 'diagnostic' >&2");
        let result = output(&path, Duration::from_secs(2)).unwrap();
        assert!(result.status.success());
        assert!(String::from_utf8(result.stdout).unwrap().contains("Mihomo"));
        assert!(
            String::from_utf8(result.stderr)
                .unwrap()
                .contains("diagnostic")
        );
        std::fs::remove_file(path).unwrap();
    }
}
