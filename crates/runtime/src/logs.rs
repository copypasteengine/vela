use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy)]
pub struct Policy {
    pub max_bytes: u64,
    pub archives: usize,
    pub max_age: Duration,
}
pub const DEFAULT_POLICY: Policy = Policy {
    max_bytes: 2 * 1024 * 1024,
    archives: 3,
    max_age: Duration::from_secs(7 * 24 * 3600),
};
pub const PROBE_POLICY: Policy = Policy {
    max_bytes: 512 * 1024,
    archives: 0,
    ..DEFAULT_POLICY
};

pub struct RotatingLog {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    policy: Policy,
    cleaned_at: Instant,
}

fn archive(path: &Path, index: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}
fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
fn open_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}
fn cap_existing(path: &Path, limit: u64) -> io::Result<()> {
    let Ok(metadata) = fs::metadata(path) else {
        return Ok(());
    };
    if metadata.len() <= limit {
        return Ok(());
    }
    let mut input = File::open(path)?;
    input.seek(SeekFrom::End(-(limit as i64)))?;
    let mut tail = Vec::with_capacity(limit as usize);
    input.take(limit).read_to_end(&mut tail)?;
    // Also bounds files held open by a legacy service's inherited stdout handle.
    let mut output = OpenOptions::new().write(true).truncate(true).open(path)?;
    output.write_all(&tail)
}

/// Removes expired archives and bounds logs created by older app versions.
pub fn cleanup(path: &Path, policy: Policy) -> io::Result<()> {
    cap_existing(path, policy.max_bytes)?;
    for index in 1..=policy.archives {
        let item = archive(path, index);
        let expired = fs::metadata(&item)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|age| age >= policy.max_age);
        if expired {
            remove_if_present(&item)?;
        } else {
            cap_existing(&item, policy.max_bytes)?;
        }
    }
    Ok(())
}

impl RotatingLog {
    pub fn open(path: &Path, policy: Policy) -> io::Result<Self> {
        if policy.max_bytes == 0 || policy.max_bytes > 16 * 1024 * 1024 || policy.archives > 16 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid log policy",
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        cleanup(path, policy)?;
        let file = open_append(path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path: path.to_owned(),
            file: Some(file),
            size,
            policy,
            cleaned_at: Instant::now(),
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Close before rename so rotation works on Windows as well as Unix.
        self.file.take();
        if self.policy.archives == 0 {
            remove_if_present(&self.path)?;
        } else {
            remove_if_present(&archive(&self.path, self.policy.archives))?;
            for index in (1..self.policy.archives).rev() {
                let source = archive(&self.path, index);
                if source.exists() {
                    fs::rename(source, archive(&self.path, index + 1))?;
                }
            }
            if self.path.exists() {
                fs::rename(&self.path, archive(&self.path, 1))?;
            }
        }
        self.file = Some(open_append(&self.path)?);
        self.size = 0;
        cleanup(&self.path, self.policy)?;
        self.cleaned_at = Instant::now();
        Ok(())
    }

    pub fn append(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        if self.cleaned_at.elapsed() >= Duration::from_secs(3600) {
            cleanup(&self.path, self.policy)?;
            self.cleaned_at = Instant::now();
        }
        while !bytes.is_empty() {
            if self.size >= self.policy.max_bytes {
                self.rotate()?;
            }
            if self.file.is_none() {
                self.file = Some(open_append(&self.path)?);
                self.size = self.file.as_ref().unwrap().metadata()?.len();
                continue;
            }
            let count = bytes
                .len()
                .min((self.policy.max_bytes - self.size) as usize);
            self.file.as_mut().unwrap().write_all(&bytes[..count])?;
            self.size += count as u64;
            bytes = &bytes[count..];
        }
        Ok(())
    }
}

pub struct LogPumps(Vec<JoinHandle<()>>);
impl LogPumps {
    pub fn finish(self) {
        for thread in self.0 {
            let _ = thread.join();
        }
    }
}
pub fn capture_child(child: &mut Child, log: RotatingLog) -> LogPumps {
    fn pump(input: impl Read + Send + 'static, log: Arc<Mutex<RotatingLog>>) -> JoinHandle<()> {
        thread::spawn(move || {
            let mut input = input;
            let mut bytes = [0; 8192];
            loop {
                match input.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(count) => {
                        if let Ok(mut log) = log.lock() {
                            let _ = log.append(&bytes[..count]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
    }
    let log = Arc::new(Mutex::new(log));
    let mut pumps = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        pumps.push(pump(stdout, Arc::clone(&log)));
    }
    if let Some(stderr) = child.stderr.take() {
        pumps.push(pump(stderr, log));
    }
    LogPumps(pumps)
}

/// Bounded tail reads avoid loading a legacy, oversized log into memory.
pub fn tail(path: &Path, count: usize) -> Vec<String> {
    let mut result = Vec::new();
    for index in 0..=DEFAULT_POLICY.archives {
        let source = if index == 0 {
            path.to_owned()
        } else {
            archive(path, index)
        };
        if let Ok(mut file) = File::open(source) {
            let size = file.metadata().map(|m| m.len()).unwrap_or(0);
            let offset = size.saturating_sub(128 * 1024);
            let _ = file.seek(SeekFrom::Start(offset));
            let mut bytes = Vec::new();
            if file.take(128 * 1024).read_to_end(&mut bytes).is_ok() {
                let text = String::from_utf8_lossy(&bytes);
                let mut lines = text.lines().map(str::to_owned).collect::<Vec<_>>();
                if offset > 0 && !lines.is_empty() {
                    lines.remove(0);
                }
                lines.extend(result);
                result = lines;
                if result.len() >= count.min(500) {
                    break;
                }
            }
        }
    }
    result.drain(..result.len().saturating_sub(count.min(500)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn directory() -> PathBuf {
        // Some hosts expose a coarse wall clock; concurrent tests must never
        // share a directory even when their timestamps are identical.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pinroute-log-test-{}-{}-{id}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn sustained_writes_are_bounded_and_preserve_the_latest_bytes() {
        let dir = directory();
        let path = dir.join("core.log");
        let policy = Policy {
            max_bytes: 128,
            archives: 2,
            ..DEFAULT_POLICY
        };
        let mut log = RotatingLog::open(&path, policy).unwrap();
        let bytes = (0..2000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        for chunk in bytes.chunks(57) {
            log.append(chunk).unwrap();
        }
        drop(log);
        let mut saved = Vec::new();
        for index in (0..=2).rev() {
            let item = if index == 0 {
                path.clone()
            } else {
                archive(&path, index)
            };
            let content = fs::read(item).unwrap();
            assert!(content.len() <= 128);
            saved.extend(content);
        }
        assert!(saved.len() <= 384);
        assert_eq!(saved, bytes[bytes.len() - saved.len()..]);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn cleanup_expires_archives_and_caps_legacy_files() {
        let dir = directory();
        let path = dir.join("helper.log");
        fs::write(&path, vec![b'x'; 2048]).unwrap();
        let old = archive(&path, 1);
        fs::write(&old, b"old").unwrap();
        File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::now() - Duration::from_secs(8 * 24 * 3600)),
            )
            .unwrap();
        let policy = Policy {
            max_bytes: 128,
            archives: 2,
            ..DEFAULT_POLICY
        };
        cleanup(&path, policy).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::metadata(&path).unwrap().len(), 128);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn child_fixture() {
        if std::env::var_os("PINROUTE_LOG_FIXTURE").is_some() {
            for index in 0..300 {
                println!("stdout line {index}");
                eprintln!("stderr line {index}");
            }
        }
    }
    #[test]
    fn real_child_stdout_and_stderr_drain_without_blocking_and_rotate() {
        let dir = directory();
        let path = dir.join("process.log");
        let log = RotatingLog::open(
            &path,
            Policy {
                max_bytes: 256,
                archives: 2,
                ..DEFAULT_POLICY
            },
        )
        .unwrap();
        let mut child = crate::background_command(std::env::current_exe().unwrap())
            .args(["--exact", "logs::tests::child_fixture", "--nocapture"])
            .env("PINROUTE_LOG_FIXTURE", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let pumps = capture_child(&mut child, log);
        assert!(child.wait().unwrap().success());
        pumps.finish();
        let names = fs::read_dir(&dir)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(names.len() <= 3);
        for entry in names {
            assert!(entry.metadata().unwrap().len() <= 256);
        }
        assert!(!tail(&path, 20).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
