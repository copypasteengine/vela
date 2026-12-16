use super::*;
use crate::{backup::{self, Archive}, state::AppInner};
use chrono::Utc;
use std::{sync::Arc, time::Duration};
use crate::test_support::TestDir;
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

fn version(parents: Vec<String>) -> CloudVersion {
    CloudVersion {
        id: uuid::Uuid::new_v4().to_string(),
        parents,
        created_at: Utc::now(),
        hash: "a".repeat(64),
    }
}

#[tokio::test]
async fn delayed_auto_sync_respects_saved_preferences_and_restore_previews() {
    let fixture = Fixture::new(None, false);
    let dir = TestDir::new();
    let app = crate::test_support::app(dir.path(), Default::default());
    let expected = Preferences {
        active: Some(Provider::Webdav),
        auto_sync: true,
        webdav_url: fixture.url.clone(),
        webdav_username: "test".into(),
        ..Default::default()
    };
    app.sync_settings.lock().await.preferences = expected.clone();
    let mut disabled = expected.clone();
    disabled.auto_sync = false;
    app.configure_sync(SyncInput {
        preferences: disabled,
        webdav_password: None,
        encryption_password: None,
        generate_key: false,
    })
    .await
    .unwrap();
    // This is the task waking after its debounce with the old preferences.
    assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
    let mut changed = expected.clone();
    changed.active = Some(Provider::Icloud);
    app.sync_settings.lock().await.preferences = changed;
    assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
    let mut changed = expected.clone();
    changed.webdav_url.push_str("other-library/");
    app.sync_settings.lock().await.preferences = changed;
    assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());

    app.sync_settings.lock().await.preferences = expected.clone();
    let archive = backup::archive(
        &*app.data.read().await,
        false,
        true,
        vec![],
        &app.runtime_dir,
    )
    .unwrap();
    app.stage_restore(archive, "fixture".into()).await.unwrap();
    assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
    assert!(
        fixture.files.lock().unwrap().is_empty(),
        "obsolete automatic jobs must not upload"
    );
    assert!(!app.sync_status.lock().await.busy);
    *app.pending_restore.lock().await = None;

    assert!(app.auto_sync_if_current(&expected).await.unwrap().is_some());
    assert!(
        !fixture.files.lock().unwrap().is_empty(),
        "current automatic jobs still upload"
    );
    app.sync_settings.lock().await.preferences.auto_sync = false;
    assert!(
        app.sync_now(Provider::Webdav, None, None).await.is_ok(),
        "manual sync remains available"
    );
}

#[tokio::test]
async fn cloud_libraries_read_legacy_backups_and_write_only_vela_versions() {
    let bytes = include_bytes!("../../test-data/legacy-pinroute.prbackup").to_vec();
    let archived = backup::decrypt(&bytes, "legacy-fixture-password").unwrap();
    let old = CloudVersion {
        id: archived.revision.clone(),
        parents: vec![],
        created_at: archived.created_at,
        hash: archived.content_hash.clone(),
    };
    let index = Index {
        versions: vec![old.clone()],
        ..Default::default()
    };
    let fixture = Fixture::new(None, false);
    {
        let mut files = fixture.files.lock().unwrap();
        files.insert(
            "/library/index.json".into(),
            serde_json::to_vec(&index).unwrap(),
        );
        files.insert(
            format!("/library/versions/{}.prbackup", old.id),
            bytes.clone(),
        );
    }
    let dir = TestDir::new();
    let library = dir.path().join("old-library");
    std::fs::create_dir(&library).unwrap();
    std::fs::write(library.join(format!("{}.prbackup", old.id)), &bytes).unwrap();
    std::fs::write(
        library.join(format!("revision-{}.json", old.id)),
        serde_json::to_vec(&old).unwrap(),
    )
    .unwrap();
    assert_eq!(icloud_library_dir(&library), library);
    assert_eq!(
        icloud_library_dir(dir.path()),
        dir.path().join("Vela-configuration")
    );
    let pending_library = dir.path().join("pending-library");
    std::fs::create_dir(&pending_library).unwrap();
    std::fs::write(
        pending_library.join(format!(".revision-{}.json.icloud", old.id)),
        b"placeholder",
    )
    .unwrap();
    assert_eq!(icloud_library_dir(&pending_library), pending_library);
    for store in [fixture.store(), Store::Icloud(library.clone())] {
        let decoded = backup::decrypt(
            &store.read(&old.id).await.unwrap(),
            "legacy-fixture-password",
        )
        .unwrap();
        assert_eq!(backup::config_hash(&decoded.config, dir.path()), old.hash);
        let next = version(vec![old.id.clone()]);
        let updated = store
            .commit(next.clone(), b"new-version".to_vec())
            .await
            .unwrap();
        assert_eq!(updated.versions.len(), 2);
        assert_eq!(store.read(&next.id).await.unwrap(), b"new-version");
        assert_eq!(store.read(&old.id).await.unwrap(), bytes);
        match &store {
            Store::Dav(_) => {
                let mut files = fixture.files.lock().unwrap();
                assert!(
                    files.contains_key(&format!("/library/versions/{}.velabackup", next.id))
                );
                assert!(
                    !files.contains_key(&format!("/library/versions/{}.prbackup", next.id))
                );
                files.insert(
                    format!("/library/versions/{}.velabackup", old.id),
                    b"damaged".to_vec(),
                );
            }
            Store::Icloud(path) => {
                assert!(path.join(format!("{}.velabackup", next.id)).is_file());
                assert!(!path.join(format!("{}.prbackup", next.id)).exists());
                std::fs::write(path.join(format!("{}.velabackup", old.id)), b"damaged")
                    .unwrap();
            }
        }
        // Only absence allows the legacy suffix fallback; a damaged new file
        // must surface an error rather than silently restore another file.
        assert!(
            backup::decrypt(
                &store.read(&old.id).await.unwrap(),
                "legacy-fixture-password"
            )
            .is_err()
        );
    }
}

#[test]
fn version_graph_preserves_branches_and_rejects_cycles_or_incomplete_history() {
    let root = version(vec![]);
    let left = version(vec![root.id.clone()]);
    let right = version(vec![root.id.clone()]);
    let mut index = Index {
        versions: vec![root.clone(), left.clone(), right.clone()],
        ..Default::default()
    };
    index.validate().unwrap();
    assert_eq!(index.heads().len(), 2);
    index
        .versions
        .push(version(vec![left.id.clone(), right.id.clone()]));
    index.validate().unwrap();
    assert_eq!(index.heads().len(), 1);
    let mut cycle = Index {
        versions: vec![left.clone(), right.clone()],
        ..Default::default()
    };
    cycle.versions[0].parents = vec![right.id];
    cycle.versions[1].parents = vec![left.id];
    assert!(cycle.validate().is_err());
    assert!(
        Index {
            versions: vec![version(vec![uuid::Uuid::new_v4().to_string()])],
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}

#[tokio::test]
async fn recovery_sync_pause_survives_restart_and_retains_notice_on_write_failure() {
    let dir = TestDir::new();
    let mut settings = SyncSettings::default();
    settings.preferences.auto_sync = true;
    settings.preferences.active = Some(Provider::Webdav);
    std::fs::write(dir.path().join("recovery-notice.txt"), "recovered").unwrap();
    pause_after_recovery(dir.path(), &mut settings)
        .await
        .unwrap();
    assert!(!AppInner::load_sync(dir.path()).preferences.auto_sync);
    assert!(!dir.path().join("recovery-notice.txt").exists());

    let failing = TestDir::new();
    settings.preferences.auto_sync = true;
    std::fs::write(failing.path().join("recovery-notice.txt"), "recovered").unwrap();
    std::fs::create_dir(failing.path().join("sync-settings.json")).unwrap();
    assert!(
        pause_after_recovery(failing.path(), &mut settings)
            .await
            .is_err()
    );
    assert!(!settings.preferences.auto_sync);
    assert!(failing.path().join("recovery-notice.txt").exists());
}

#[tokio::test]
async fn coordinated_local_files_preserve_concurrent_branches_and_encrypted_versions() {
    // This exercises NSFileCoordinator and immutable manifests locally. It
    // deliberately makes no claim about another device's iCloud service.
    let dir = TestDir::new();
    let store = Store::Icloud(dir.path().join("library"));
    let root = version(vec![]);
    store
        .commit(root.clone(), b"encrypted-root".to_vec())
        .await
        .unwrap();
    let left = version(vec![root.id.clone()]);
    let right = version(vec![root.id.clone()]);
    store
        .commit(left.clone(), b"encrypted-left".to_vec())
        .await
        .unwrap();
    let branches = store
        .commit(right.clone(), b"encrypted-right".to_vec())
        .await
        .unwrap();
    assert_eq!(branches.heads().len(), 2);
    assert_eq!(store.read(&left.id).await.unwrap(), b"encrypted-left");
    let merged = store
        .commit(
            version(vec![left.id, right.id.clone()]),
            b"resolved".to_vec(),
        )
        .await
        .unwrap();
    assert_eq!(merged.heads().len(), 1);
    // A device can publish after the reviewed branches were chosen. The
    // resolution must not silently absorb that unreviewed configuration.
    let late = version(vec![right.id]);
    let after_late = store
        .commit(late.clone(), b"unreviewed".to_vec())
        .await
        .unwrap();
    assert_eq!(after_late.heads().len(), 2);
    assert!(after_late.heads().iter().any(|head| head.id == late.id));
    assert_eq!(store.read(&root.id).await.unwrap(), b"encrypted-root");
    assert!(store.read("../../private").await.is_err());
}

#[derive(Clone, Copy)]
enum Etags {
    Strong,
    Weak,
    Missing,
    HeadOnly,
    PropfindOnly,
    IdentityOnly,
}

pub(super) struct Fixture {
    pub(super) url: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub(super) files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    conditions: Arc<Mutex<Vec<String>>>,
    paused_read: Arc<
        Mutex<
            Option<(
                tokio::sync::oneshot::Sender<()>,
                std::sync::mpsc::Receiver<()>,
            )>,
        >,
    >,
}
impl Fixture {
    pub(super) fn new(conflict: Option<CloudVersion>, weak: bool) -> Self {
        Self::with_etags(conflict, if weak { Etags::Weak } else { Etags::Strong })
    }

    fn with_etags(conflict: Option<CloudVersion>, etags: Etags) -> Self {
        Self::with_options(conflict, etags, None)
    }

    fn with_options(
        conflict: Option<CloudVersion>,
        etags: Etags,
        fault: Option<&'static str>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/library/", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let files = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
        let conditions = Arc::new(Mutex::new(Vec::new()));
        let paused_read = Arc::new(Mutex::new(
            None::<(
                tokio::sync::oneshot::Sender<()>,
                std::sync::mpsc::Receiver<()>,
            )>,
        ));
        let pause = paused_read.clone();
        let (s, f, c) = (stop.clone(), files.clone(), conditions.clone());
        let thread = std::thread::spawn(move || {
            let mut conflict = conflict;
            let mut revision = 0u64;
            'serve: while !s.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                // macOS can inherit the listener's nonblocking flag. Wait
                // for the full request instead of closing on WouldBlock.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let end = loop {
                    let count = match stream.read(&mut buf) {
                        Ok(0) | Err(_) => continue 'serve,
                        Ok(count) => count,
                    };
                    request.extend_from_slice(&buf[..count]);
                    if let Some(p) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                        break p + 4;
                    }
                    assert!(request.len() < 32768);
                };
                let header = String::from_utf8_lossy(&request[..end]).to_string();
                let lower = header.to_ascii_lowercase();
                assert!(
                    lower.contains(
                        "authorization: basic dGVzdDpzZWNyZXQ="
                            .to_ascii_lowercase()
                            .as_str()
                    )
                );
                let content_len = lower
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while request.len() < end + content_len {
                    let n = match stream.read(&mut buf) {
                        Ok(0) | Err(_) => continue 'serve,
                        Ok(count) => count,
                    };
                    request.extend_from_slice(&buf[..n]);
                }
                let mut parts = header.lines().next().unwrap().split_whitespace();
                let method = parts.next().unwrap();
                let path = parts.next().unwrap();
                let mut files = f.lock().unwrap();
                let mut status = 200;
                let mut body = Vec::new();
                match method {
                    "MKCOL" => status = 201,
                    "DELETE" => {
                        files.remove(path);
                        status = 204;
                    }
                    "GET" | "HEAD" => {
                        let condition = lower
                            .lines()
                            .find_map(|line| line.strip_prefix("if-match:").map(str::trim));
                        if let Some(value) = files.get(path) {
                            if condition.is_some_and(|etag| etag != format!("\"{revision}\"")) {
                                status = 412;
                            } else if method == "GET" {
                                body = value.clone();
                            }
                        } else {
                            status = 404;
                        }
                    }
                    "PROPFIND" if matches!(etags, Etags::PropfindOnly) => {
                        assert!(lower.contains("depth: 0"));
                        if files.contains_key(path) {
                            status = 207;
                            body = format!("<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}</d:href><d:propstat><d:prop><d:getetag>&quot;{revision}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>").into_bytes();
                        } else {
                            status = 404;
                        }
                    }
                    "PUT" => {
                        let supplied = lower
                            .lines()
                            .find(|l| {
                                l.starts_with("if-match:") || l.starts_with("if-none-match:")
                            })
                            .unwrap_or("")
                            .to_string();
                        c.lock().unwrap().push(supplied.clone());
                        if fault.is_some_and(|name| supplied.starts_with(name)) {
                            files.insert(path.into(), request[end..end + content_len].to_vec());
                            status = 201;
                        } else if path.ends_with("index.json")
                            || path.ends_with("index-v2.json")
                        {
                            if let Some(remote) = conflict.take() {
                                let index = Index {
                                    versions: vec![remote],
                                    ..Default::default()
                                };
                                files.insert(path.into(), serde_json::to_vec(&index).unwrap());
                                revision += 1;
                                status = 412;
                            } else if (files.contains_key(path)
                                && supplied != format!("if-match: \"{revision}\""))
                                || (!files.contains_key(path) && supplied != "if-none-match: *")
                            {
                                status = 412;
                            } else {
                                files.insert(
                                    path.into(),
                                    request[end..end + content_len].to_vec(),
                                );
                                revision += 1;
                                status = 201;
                            }
                        } else if fault == Some("reject-updates")
                            && supplied.starts_with("if-match:")
                        {
                            status = 412;
                        } else if matches!(fault, Some("accept-stale" | "write-on-412"))
                            && revision > 1
                            && supplied == "if-match: \"1\""
                        {
                            files.insert(path.into(), request[end..end + content_len].to_vec());
                            status = if fault == Some("write-on-412") {
                                412
                            } else {
                                201
                            };
                        } else if (files.contains_key(path)
                            && supplied != format!("if-match: \"{revision}\""))
                            || (!files.contains_key(path) && supplied != "if-none-match: *")
                        {
                            status = 412;
                        } else {
                            files.insert(path.into(), request[end..end + content_len].to_vec());
                            revision += 1;
                            status = 201;
                        }
                    }
                    _ => status = 405,
                }
                let revision = if fault == Some("fixed-etag") {
                    1
                } else {
                    revision
                };
                let etag = match etags {
                    Etags::Strong => format!("ETag: \"{revision}\"\r\n"),
                    Etags::Weak => format!("ETag: W/\"{revision}\"\r\n"),
                    Etags::HeadOnly if method == "HEAD" => format!("ETag: \"{revision}\"\r\n"),
                    Etags::IdentityOnly
                        if lower
                            .lines()
                            .any(|line| line == "accept-encoding: identity") =>
                    {
                        format!("ETag: \"{revision}\"\r\n")
                    }
                    _ => String::new(),
                };
                let response = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n{etag}Connection: close\r\n\r\n",
                    body.len()
                );
                if method == "GET" && path.ends_with(".velabackup") {
                    if let Some((started, resume)) = pause.lock().unwrap().take() {
                        let _ = started.send(());
                        resume.recv_timeout(Duration::from_secs(15)).unwrap();
                    }
                }
                let _ = stream
                    .write_all(response.as_bytes())
                    .and_then(|_| stream.write_all(&body));
            }
        });
        Self {
            url,
            stop,
            thread: Some(thread),
            files,
            conditions,
            paused_read,
        }
    }
    fn pause_next_archive_read(
        &self,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        *self.paused_read.lock().unwrap() = Some((started_tx, resume_rx));
        (started_rx, resume_tx)
    }
    pub(super) fn store(&self) -> Store {
        Store::Dav(Dav {
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            base: url::Url::parse(&self.url).unwrap(),
            username: "test".into(),
            password: Zeroizing::new("secret".into()),
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[tokio::test]
async fn connection_test_reports_auth_and_cleans_up_after_read_failure() {
    use crate::test_support::{HttpFixture, http_response};
    for delete_status in ["204 No Content", "403 Forbidden"] {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let fixture = HttpFixture::new(move |request| {
            let method = request.split_whitespace().next().unwrap();
            recorded.lock().unwrap().push(method.to_owned());
            let status = match method {
                "MKCOL" | "PUT" => "201 Created",
                "DELETE" => delete_status,
                _ => "401 Unauthorized",
            };
            http_response(status, "", b"")
        })
        .await;
        let preferences = Preferences {
            webdav_url: fixture.url(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        let error = Dav::new(&preferences, Zeroizing::new("not-a-real-password".into()))
            .unwrap()
            .test_connection()
            .await
            .unwrap_err();
        if delete_status.starts_with("204") {
            assert!(
                error.to_string().contains("读取测试失败：HTTP 401"),
                "{error:#}"
            );
        } else {
            assert!(
                error.to_string().contains("清理失败")
                    && error.to_string().contains(".vela-test-"),
                "{error:#}"
            );
        }
        assert_eq!(*requests.lock().unwrap(), ["MKCOL", "PUT", "GET", "DELETE"]);
    }
    let fixture = HttpFixture::new(|_| http_response("401 Unauthorized", "", b"")).await;
    let preferences = Preferences {
        webdav_url: fixture.url(),
        webdav_username: "test".into(),
        ..Default::default()
    };
    assert!(
        Dav::new(&preferences, Zeroizing::new("wrong-password".into()))
            .unwrap()
            .test_connection()
            .await
            .unwrap_err()
            .to_string()
            .contains("登录密码")
    );
}

#[tokio::test]
async fn webdav_second_sync_without_etag_is_read_only_and_keeps_the_remote_version() {
    for etags in [
        Etags::Missing,
        Etags::Weak,
        Etags::HeadOnly,
        Etags::PropfindOnly,
    ] {
        let fixture = Fixture::with_etags(None, etags);
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        {
            let mut settings = app.sync_settings.lock().await;
            settings.preferences.webdav_url = fixture.url.clone();
            settings.preferences.webdav_username = "test".into();
        }
        let first = app.sync_now(Provider::Webdav, None, None).await.unwrap();
        assert_eq!(first.state, "idle");
        assert_eq!(first.version_count, 1);
        let files = fixture.files.lock().unwrap().clone();
        let writes = fixture.conditions.lock().unwrap().len();
        app.check_sync(Provider::Webdav).await.unwrap();
        for _ in 0..2 {
            let next = app.sync_now(Provider::Webdav, None, None).await.unwrap();
            assert_eq!(next.state, "idle");
            assert_eq!(next.message.as_deref(), Some("配置已同步"));
            assert_eq!(next.version_count, 1);
            assert!(next.error.is_none());
        }
        assert_eq!(*fixture.files.lock().unwrap(), files);
        assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
    }
}

#[tokio::test]
async fn connection_test_rejects_ignored_preconditions_and_cleans_up() {
    for ignored in ["if-none-match:", "if-match:"] {
        let fixture = Fixture::with_options(None, Etags::Strong, Some(ignored));
        let Store::Dav(dav) = fixture.store() else {
            unreachable!()
        };
        let error = dav.test_connection().await.unwrap_err();
        assert!(
            error.to_string().contains("未正确执行条件写入"),
            "{error:#}"
        );
        assert!(fixture.files.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn connection_test_rejects_missing_write_validators_and_cleans_up() {
    for etags in [Etags::Missing, Etags::Weak] {
        let fixture = Fixture::with_etags(None, etags);
        let Store::Dav(dav) = fixture.store() else {
            unreachable!()
        };
        let error = dav.test_connection().await.unwrap_err();
        assert!(error.to_string().contains("版本标记"), "{error:#}");
        assert!(fixture.files.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn connection_test_verifies_updates_with_get_head_and_propfind_validators() {
    for etags in [
        Etags::Strong,
        Etags::HeadOnly,
        Etags::PropfindOnly,
        Etags::IdentityOnly,
    ] {
        let fixture = Fixture::with_etags(None, etags);
        let Store::Dav(dav) = fixture.store() else {
            unreachable!()
        };
        dav.test_connection().await.unwrap();
        assert!(fixture.files.lock().unwrap().is_empty());
        let conditions = fixture.conditions.lock().unwrap();
        assert_eq!(conditions.len(), 5);
        assert_eq!(conditions[3], "if-match: \"1\"");
        assert_eq!(
            conditions[4], conditions[3],
            "retrying the old validator must be rejected"
        );
    }
}

#[tokio::test]
async fn webdav_requests_original_representation_when_proxy_encoding_hides_etags() {
    let fixture = Fixture::with_etags(None, Etags::IdentityOnly);
    let store = fixture.store();
    let root = version(vec![]);
    store
        .commit(root.clone(), b"encrypted-root".to_vec())
        .await
        .unwrap();
    let next = version(vec![root.id.clone()]);
    let index = store
        .commit(next.clone(), b"encrypted-next".to_vec())
        .await
        .unwrap();
    assert_eq!(index.versions.len(), 2);
    assert_eq!(index.heads()[0], next);
    assert_eq!(store.read(&root.id).await.unwrap(), b"encrypted-root");
    assert_eq!(store.read(&next.id).await.unwrap(), b"encrypted-next");
}

#[tokio::test]
async fn connection_test_rejects_broken_updates_and_stale_version_overwrites() {
    for (behavior, expected) in [
        ("reject-updates", "无法安全更新已有文件"),
        ("fixed-etag", "版本标记未更新"),
        ("accept-stale", "旧版本覆盖新文件"),
        ("write-on-412", "测试文件内容不一致"),
    ] {
        let fixture = Fixture::with_options(None, Etags::Strong, Some(behavior));
        let Store::Dav(dav) = fixture.store() else {
            unreachable!()
        };
        let error = dav.test_connection().await.unwrap_err();
        assert!(
            error.to_string().contains(expected),
            "{behavior}: {error:#}"
        );
        assert!(
            fixture.files.lock().unwrap().is_empty(),
            "{behavior}: temporary file was not cleaned up"
        );
    }
}

#[tokio::test]
async fn webdav_without_etag_can_preview_and_restore_a_new_remote_version() {
    let fixture = Fixture::with_etags(None, Etags::Missing);
    let dir = TestDir::new();
    let app = crate::test_support::app(dir.path(), Default::default());
    {
        let mut settings = app.sync_settings.lock().await;
        settings.preferences.webdav_url = fixture.url.clone();
        settings.preferences.webdav_username = "test".into();
    }
    app.upload_revision(&fixture.store(), vec![]).await.unwrap();
    let first = app.sync_now(Provider::Webdav, None, None).await.unwrap();
    let mut index = fixture.store().index().await.unwrap().0;
    let mut remote_data = app.data.read().await.clone();
    remote_data.rules.push(serde_json::from_value(serde_json::json!({
        "id":"remote", "matchType":"domain", "value":"remote.example", "target":{"kind":"direct"}, "enabled":true,
    })).unwrap());
    let archive = backup::archive(
        &remote_data,
        false,
        true,
        vec![first.heads[0].id.clone()],
        &app.runtime_dir,
    )
    .unwrap();
    index
        .add_version(CloudVersion {
            id: archive.revision.clone(),
            parents: archive.parents.clone(),
            created_at: archive.created_at,
            hash: archive.content_hash.clone(),
        })
        .unwrap();
    {
        let mut files = fixture.files.lock().unwrap();
        files.insert(
            "/library/index.json".into(),
            serde_json::to_vec(&index).unwrap(),
        );
        files.insert(
            format!("/library/versions/{}.velabackup", archive.revision),
            backup::encrypt(&archive, "audit-password").unwrap(),
        );
    }
    let files = fixture.files.lock().unwrap().clone();
    let writes = fixture.conditions.lock().unwrap().len();
    let preview = app.sync_now(Provider::Webdav, None, None).await.unwrap();
    assert_eq!(preview.state, "pending");
    assert!(app.data.read().await.rules.is_empty());
    app.apply_restore(preview.pending_preview.unwrap().token)
        .await
        .unwrap();
    assert_eq!(app.data.read().await.rules[0].value, "remote.example");
    assert_eq!(
        app.sync_now(Provider::Webdav, None, None)
            .await
            .unwrap()
            .state,
        "idle"
    );
    assert_eq!(*fixture.files.lock().unwrap(), files);
    assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
    app.save_rule(None, serde_json::from_value(serde_json::json!({
        "matchType":"domain", "value":"local.example", "target":{"kind":"direct"}, "enabled":true,
    })).unwrap()).await.unwrap();
    assert!(
        app.sync_now(Provider::Webdav, None, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("强 ETag")
    );
    let failed = app.sync_status().await;
    assert!(!failed.busy);
    assert_eq!(
        failed.message.as_deref(),
        Some("同步未完成，请查看具体原因")
    );
    assert_eq!(*fixture.files.lock().unwrap(), files);
    assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
}

#[tokio::test]
async fn webdav_metadata_etag_is_paired_with_a_fresh_index_after_concurrent_changes() {
    use crate::test_support::{HttpFixture, http_response};
    for changes_after_metadata in [false, true] {
        let initial = version(vec![]);
        let latest = version(vec![initial.id.clone()]);
        let old_body = serde_json::to_vec(&Index {
            versions: vec![initial.clone()],
            ..Default::default()
        })
        .unwrap();
        let new_body = serde_json::to_vec(&Index {
            versions: vec![initial, latest.clone()],
            ..Default::default()
        })
        .unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let fixture = HttpFixture::new(move |request| {
            let mut requests = recorded.lock().unwrap();
            requests.push(request.clone());
            let condition = request.lines().find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("if-match:")
                    .map(|value| value.trim().to_owned())
            });
            match request.split_whitespace().next().unwrap() {
                "HEAD" => {
                    let revision = if changes_after_metadata && requests.len() == 2 {
                        1
                    } else {
                        2
                    };
                    http_response("200 OK", &format!("ETag: \"{revision}\"\r\n"), b"")
                }
                "GET" if condition.as_deref() == Some("\"1\"") => {
                    http_response("412 Precondition Failed", "", b"")
                }
                "GET" => http_response(
                    "200 OK",
                    "",
                    if requests.len() == 1 {
                        &old_body
                    } else {
                        &new_body
                    },
                ),
                _ => panic!("unexpected request: {request}"),
            }
        })
        .await;
        let preferences = Preferences {
            webdav_url: fixture.url(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        let dav = Dav::new(&preferences, Zeroizing::new("secret".into())).unwrap();
        let (index, guard) = dav.writable_index().await.unwrap();
        assert_eq!(index.heads()[0].id, latest.id);
        assert!(matches!(guard, IndexGuard::Etag(value) if value == "\"2\""));
        assert_eq!(
            requests.lock().unwrap().len(),
            if changes_after_metadata { 6 } else { 3 }
        );
        assert!(
            requests
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .to_ascii_lowercase()
                .contains("if-match: \"2\"")
        );
    }
}

#[tokio::test]
async fn saved_credentials_are_reused_and_failed_settings_restore_passwords() {
    let fixture = Fixture::new(None, false);
    let dir = TestDir::new();
    let mut app = crate::test_support::app(dir.path(), Default::default());
    Arc::get_mut(&mut app).unwrap().sync_credentials = Arc::new(Default::default());
    let prefs = Preferences {
        webdav_url: fixture.url.clone(),
        webdav_username: "test".into(),
        ..Default::default()
    };
    let input = |dav: Option<&str>, encryption: Option<&str>| SyncInput {
        preferences: prefs.clone(),
        webdav_password: dav.map(str::to_owned),
        encryption_password: encryption.map(str::to_owned),
        generate_key: false,
    };
    let missing = app
        .configure_sync(input(Some("secret"), None))
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("配置加密密码"));
    assert!(!app.sync_credentials.status().webdav_password_saved);
    let tested = app.test_webdav(input(Some("secret"), None)).await.unwrap();
    assert!(tested.message.contains("清理"));
    assert!(fixture.files.lock().unwrap().is_empty());
    assert!(!app.sync_credentials.status().webdav_password_saved);
    let status = app
        .configure_sync(input(Some("secret"), Some("audit-password")))
        .await
        .unwrap();
    assert!(
        status.credentials.webdav_password_saved
            && status.credentials.encryption_password_saved
    );
    app.configure_sync(input(None, None)).await.unwrap();
    app.test_webdav(input(None, None)).await.unwrap();
    app.sync_now(Provider::Webdav, None, None).await.unwrap();
    assert!(
        fixture
            .files
            .lock()
            .unwrap()
            .keys()
            .any(|p| p.ends_with(".velabackup"))
    );
    let mut changed = input(None, None);
    changed.preferences.webdav_username = "other-account".into();
    assert!(
        app.test_webdav(changed)
            .await
            .unwrap_err()
            .to_string()
            .contains("重新输入")
    );
    std::fs::remove_file(dir.path().join("sync-settings.json")).unwrap();
    std::fs::create_dir(dir.path().join("sync-settings.json")).unwrap();
    assert!(
        app.configure_sync(input(Some("changed"), None))
            .await
            .is_err()
    );
    assert_eq!(
        &*app.sync_secret("webdav-password").await.unwrap(),
        "secret"
    );
    assert_eq!(
        &*app.sync_secret("encryption-password").await.unwrap(),
        "audit-password"
    );
}

#[tokio::test]
async fn schema_two_cloud_archives_remain_readable_without_spurious_local_edits() {
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new(None, false);
    let dir = TestDir::new();
    let mut data = crate::models::StoredState::default();
    data.rules.push(
        serde_json::from_value(serde_json::json!({
            "id":"old-cidr", "matchType":"ipCidr", "value":"203.0.113.0/24",
            "target":{"kind":"direct"}, "enabled":true,
        }))
        .unwrap(),
    );
    let mut archive = backup::archive(&data, false, true, vec![], dir.path()).unwrap();
    archive.config.version = 2;
    // Reproduce the pre-upgrade hash directly, without the new hash helper.
    archive.content_hash = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&archive.config).unwrap())
    );
    let version = CloudVersion {
        id: archive.revision.clone(),
        parents: vec![],
        created_at: archive.created_at,
        hash: archive.content_hash.clone(),
    };
    let store = fixture.store();
    store
        .commit(
            version.clone(),
            backup::encrypt(&archive, "audit-password").unwrap(),
        )
        .await
        .unwrap();
    let app = crate::test_support::app(dir.path(), data);
    {
        let mut settings = app.sync_settings.lock().await;
        settings.preferences.webdav_url = fixture.url.clone();
        settings.preferences.webdav_username = "test".into();
        settings.bases.insert(
            Provider::Webdav,
            Base {
                revision: version.id.clone(),
                local_hash: version.hash.clone(),
            },
        );
    }
    let restored = app.cloud_archive(&store, &version).await.unwrap();
    assert_eq!(restored.config.version, 2);
    assert!(restored.config.rules[0].no_resolve());
    assert_eq!(
        backup::config_hash(&*app.data.read().await, &app.runtime_dir),
        version.hash
    );
    let status = app.sync_now(Provider::Webdav, None, None).await.unwrap();
    assert_eq!(status.state, "idle");
    assert_eq!(
        status.version_count, 1,
        "an upgrade alone must not publish a new configuration"
    );
    assert!(status.pending_preview.is_none());
}

#[tokio::test]
async fn library_rotation_preserves_branches_and_rolls_back_settings_on_write_failure() {
    let providers = [Provider::Webdav, Provider::Icloud];
    for provider in providers
        .into_iter()
        .filter(|p| ensure_provider_supported(*p).is_ok())
    {
        for fail_save in [false, true] {
            let fixture = Fixture::new(None, false);
            let local = TestDir::new();
            let cloud = TestDir::new();
            let app =
                crate::test_support::app(local.path(), crate::models::StoredState::default());
            {
                let mut settings = app.sync_settings.lock().await;
                settings.preferences.webdav_url = fixture.url.clone();
                settings.preferences.webdav_username = "test".into();
                settings.preferences.icloud_dir = Some(cloud.path().to_string_lossy().into());
            }
            let previous = app.sync_settings.lock().await.clone();
            let old = app.sync_store(provider).await.unwrap();
            let root = version(vec![]);
            let left = version(vec![root.id.clone()]);
            let right = version(vec![root.id.clone()]);
            for (revision, bytes) in [
                (root.clone(), b"encrypted-root"),
                (left.clone(), b"encrypted-left"),
                (right.clone(), b"encrypted-next"),
            ] {
                old.commit(revision, bytes.to_vec()).await.unwrap();
            }
            let old_index = serde_json::to_value(old.index().await.unwrap().0).unwrap();
            if fail_save {
                std::fs::create_dir(local.path().join("sync-settings.json")).unwrap();
            }
            let result = app.rotate_sync_library(provider).await;
            assert_eq!(
                serde_json::to_value(old.index().await.unwrap().0).unwrap(),
                old_index
            );
            assert_eq!(old.read(&left.id).await.unwrap(), b"encrypted-left");
            assert_eq!(old.read(&right.id).await.unwrap(), b"encrypted-next");
            assert_eq!(old.index().await.unwrap().0.heads().len(), 2);
            assert!(!app.sync_status().await.busy);
            if fail_save {
                assert!(result.unwrap_err().to_string().contains("本机仍使用原目录"));
                assert_eq!(
                    serde_json::to_value(&*app.sync_settings.lock().await).unwrap(),
                    serde_json::to_value(previous).unwrap()
                );
                let new_archives = match provider {
                    Provider::Webdav => fixture
                        .files
                        .lock()
                        .unwrap()
                        .keys()
                        .filter(|p| p.contains("/library-") && p.ends_with(".velabackup"))
                        .count(),
                    Provider::Icloud => std::fs::read_dir(cloud.path())
                        .unwrap()
                        .filter_map(Result::ok)
                        .filter(|e| e.file_name().to_string_lossy().starts_with("library-"))
                        .count(),
                };
                assert_eq!(
                    new_archives, 1,
                    "completed new library must remain recoverable"
                );
            } else {
                let status = result.unwrap();
                assert_eq!(status.version_count, 1);
                assert_eq!(status.heads.len(), 1);
                assert!(status.heads[0].parents.is_empty());
                let new = app.sync_store(provider).await.unwrap();
                let archive = app.cloud_archive(&new, &status.heads[0]).await.unwrap();
                assert_eq!(
                    archive.content_hash,
                    backup::config_hash(&*app.data.read().await, &app.runtime_dir)
                );
                assert_eq!(
                    serde_json::to_value(AppInner::load_sync(local.path())).unwrap(),
                    serde_json::to_value(&*app.sync_settings.lock().await).unwrap()
                );
            }
        }
    }
}

#[tokio::test]
async fn real_webdav_download_detects_local_edits_and_preserves_encrypted_conflict() {
    let fixture = Fixture::new(None, false);
    let store = fixture.store();
    let root_dir = TestDir::new();
    let base_data = crate::models::StoredState::default();
    let base_archive =
        backup::archive(&base_data, false, true, vec![], root_dir.path()).unwrap();
    let cloud_version = |a: &Archive| CloudVersion {
        id: a.revision.clone(),
        parents: a.parents.clone(),
        created_at: a.created_at,
        hash: a.content_hash.clone(),
    };
    let base = cloud_version(&base_archive);
    store
        .commit(
            base.clone(),
            backup::encrypt(&base_archive, "audit-password").unwrap(),
        )
        .await
        .unwrap();
    let mut remote_data = base_data.clone();
    remote_data.rules.push(serde_json::from_value(serde_json::json!({
        "id":"remote", "matchType":"domain", "value":"remote.example", "target":{"kind":"direct"}, "enabled":true,
    })).unwrap());
    let remote = backup::archive(
        &remote_data,
        false,
        true,
        vec![base.id.clone()],
        root_dir.path(),
    )
    .unwrap();
    store
        .commit(
            cloud_version(&remote),
            backup::encrypt(&remote, "audit-password").unwrap(),
        )
        .await
        .unwrap();

    for edit in [false, true] {
        let local_dir = TestDir::new();
        let app = crate::test_support::app(local_dir.path(), base_data.clone());
        {
            let mut settings = app.sync_settings.lock().await;
            settings.preferences.webdav_url = fixture.url.clone();
            settings.preferences.webdav_username = "test".into();
            settings.bases.insert(
                Provider::Webdav,
                Base {
                    revision: base.id.clone(),
                    local_hash: base.hash.clone(),
                },
            );
        }
        app.persist().await.unwrap();
        let (started, resume) = fixture.pause_next_archive_read();
        let task_app = app.clone();
        let task =
            tokio::spawn(async move { task_app.sync_now(Provider::Webdav, None, None).await });
        tokio::time::timeout(Duration::from_secs(15), started)
            .await
            .unwrap()
            .unwrap();
        if edit {
            app.save_rule(None, serde_json::from_value(serde_json::json!({
                "matchType":"domain", "value":"local.example", "target":{"kind":"direct"}, "enabled":true,
            })).unwrap()).await.unwrap();
        }
        resume.send(()).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(60), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if edit {
            assert_eq!(status.state, "conflict");
            assert!(status.pending_preview.is_none());
            assert!(app.pending_restore.lock().await.is_none());
            let file = std::fs::read_dir(local_dir.path().join("sync-conflicts"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let preserved =
                backup::decrypt(&std::fs::read(file).unwrap(), "audit-password").unwrap();
            assert_eq!(preserved.config.rules[0].value, "local.example");
            assert_eq!(app.data.read().await.rules[0].value, "local.example");
        } else {
            assert_eq!(status.state, "pending");
            assert_eq!(
                app.pending_restore
                    .lock()
                    .await
                    .as_ref()
                    .unwrap()
                    .archive
                    .config
                    .rules[0]
                    .value,
                "remote.example"
            );
            assert!(app.data.read().await.rules.is_empty());
            // The same optimistic check also protects edits after preview.
            app.save_rule(None, serde_json::from_value(serde_json::json!({
                "matchType":"domain", "value":"after-preview.example", "target":{"kind":"direct"}, "enabled":true,
            })).unwrap()).await.unwrap();
            assert!(
                app.apply_restore(status.pending_preview.unwrap().token)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("预览后")
            );
        }
    }
}

#[tokio::test]
async fn webdav_retries_412_and_keeps_both_versions_with_conditional_writes() {
    for etags in [Etags::Strong, Etags::HeadOnly, Etags::PropfindOnly] {
        let remote = version(vec![]);
        let fixture = Fixture::with_etags(Some(remote.clone()), etags);
        let store = fixture.store();
        let local = version(vec![]);
        let result = store
            .commit(local.clone(), b"encrypted-local".to_vec())
            .await
            .unwrap();
        assert_eq!(result.heads().len(), 2);
        assert!(result.versions.iter().any(|v| v.id == remote.id));
        assert_eq!(store.read(&local.id).await.unwrap(), b"encrypted-local");
        let conditions = fixture.conditions.lock().unwrap().clone();
        assert!(conditions.iter().any(|v| v == "if-none-match: *"));
        assert!(conditions.iter().any(|v| v.starts_with("if-match:")));
        let merged = store
            .commit(version(vec![remote.id, local.id]), b"resolved".to_vec())
            .await
            .unwrap();
        assert_eq!(merged.heads().len(), 1);
    }
}
#[tokio::test]
async fn webdav_without_a_strong_validator_can_read_but_cannot_overwrite_an_index() {
    for etags in [Etags::Missing, Etags::Weak] {
        let fixture = Fixture::with_etags(None, etags);
        fixture.files.lock().unwrap().insert(
            "/library/index.json".into(),
            serde_json::to_vec(&Index::default()).unwrap(),
        );
        let original = fixture.files.lock().unwrap().clone();
        assert!(fixture.store().index().await.is_ok());
        let error = fixture
            .store()
            .commit(version(vec![]), b"never-uploaded".to_vec())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("强 ETag"));
        assert_eq!(*fixture.files.lock().unwrap(), original);
        assert!(fixture.conditions.lock().unwrap().is_empty());
    }
}
