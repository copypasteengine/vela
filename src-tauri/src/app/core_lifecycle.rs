use super::*;

impl AppInner {
    pub async fn check_core_update(self: &Arc<Self>) -> Result<ActionResult> {
        if self.core_check_running.swap(true, Ordering::SeqCst) {
            bail!("正在检查内核更新，请稍候");
        }
        let result = core_manager::fetch_latest_release().await;
        self.core_check_running.store(false, Ordering::SeqCst);
        match result {
            Ok(release) => {
                let available = core_manager::is_newer_version(
                    self.core_version().as_deref(),
                    &release.version,
                );
                {
                    let mut core = self.core.write_recover();
                    core.latest_version = Some(release.version.clone());
                    core.checked_at = Some(Utc::now());
                    core.error = None;
                }
                Ok(ActionResult {
                    snapshot: self.snapshot().await,
                    message: Some(if available {
                        format!(
                            "发现新内核 {}，当前版本为 {}",
                            release.version,
                            self.core_version().unwrap_or_else(|| "未知".into())
                        )
                    } else {
                        format!("Mihomo 已是最新版本 {}", release.version)
                    }),
                })
            }
            Err(error) => {
                {
                    let mut core = self.core.write_recover();
                    core.checked_at = Some(Utc::now());
                    core.error = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    pub async fn install_core_update(self: &Arc<Self>) -> Result<ActionResult> {
        self.install_core_update_with(core_manager::fetch_latest_release())
            .await
    }

    pub(super) async fn install_core_update_with(
        self: &Arc<Self>,
        release: impl std::future::Future<Output = Result<core_manager::CoreRelease>>,
    ) -> Result<ActionResult> {
        if self.core_install_running.swap(true, Ordering::SeqCst) {
            bail!("正在准备内核更新，请稍候");
        }
        struct Finish<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _finish = Finish(&self.core_install_running);
        let revision = self.connect_revision.load(Ordering::SeqCst);
        let result: Result<String> = async {
            {
                let _config = self.config_apply.lock().await;
                self.ensure_core_replacement_safe().await?;
            }
            // Network and executable checks must not hold the configuration
            // lock. Exit/disconnect can cancel this entire preparation phase.
            let (release, prepared) = self
                .core_update_stage(revision, async {
                    let release = release.await?;
                    {
                        let mut core = self.core.write_recover();
                        core.latest_version = Some(release.version.clone());
                        core.checked_at = Some(Utc::now());
                        core.error = None;
                    }
                    self.ensure_no_core_downgrade(&release)?;
                    let prepared = core_manager::prepare_release(&self.data_dir, &release).await?;
                    Ok((release, prepared))
                })
                .await?;
            {
                let _config = self
                    .core_update_stage(revision, async { Ok(self.config_apply.lock().await) })
                    .await?;
                self.ensure_core_update_current(revision)?;
                self.ensure_core_replacement_safe().await?;
                self.ensure_no_core_downgrade(&release)?;
                // Only the local, already-verified replacement is serialized.
                self.update_core_resolution(prepared.install()?);
                let mut core = self.core.write_recover();
                core.latest_version = Some(release.version.clone());
                core.checked_at = Some(Utc::now());
            }
            self.refresh_helper_status().await;
            Ok(format!(
                "Mihomo 已更新到 {}，下次连接使用新内核",
                release.version
            ))
        }
        .await;
        match result {
            Ok(message) => Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some(message),
            }),
            Err(error) => {
                self.core.write_recover().error = Some(error.to_string());
                Err(error)
            }
        }
    }

    fn ensure_core_update_current(&self, revision: u64) -> Result<()> {
        anyhow::ensure!(
            !self.shutting_down.load(Ordering::SeqCst)
                && self.connect_revision.load(Ordering::SeqCst) == revision,
            "内核更新已取消，当前版本未改变"
        );
        Ok(())
    }

    async fn core_update_stage<T>(
        &self,
        revision: u64,
        work: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.ensure_core_update_current(revision)?;
        tokio::select! {
            biased;
            _ = async {
                while self.ensure_core_update_current(revision).is_ok() {
                    sleep(Duration::from_millis(25)).await;
                }
            } => { self.ensure_core_update_current(revision)?; unreachable!() }
            result = work => result,
        }
    }

    async fn ensure_core_replacement_safe(&self) -> Result<()> {
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        self.ensure_not_scanning().await?;
        let connection = self.connection.lock().await;
        anyhow::ensure!(
            !connection.connected && !connection.starting,
            "请先断开连接再更新内核；当前版本未改变"
        );
        Ok(())
    }

    fn ensure_no_core_downgrade(&self, release: &core_manager::CoreRelease) -> Result<()> {
        if self
            .core_version()
            .as_deref()
            .is_some_and(|current| core_manager::is_newer_version(Some(&release.version), current))
        {
            bail!(
                "当前内核比最新发布版本 {} 更新，已取消降级",
                release.version
            );
        }
        Ok(())
    }

    pub async fn recheck_core(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核正在更新，请稍候");
        }
        let resolution =
            core_manager::resolve_core_async(&self.data_dir, &self.resource_dir).await?;
        let version = resolution.version.clone();
        let has_core = resolution.path.is_some();
        let warning = resolution.warning.clone();
        self.update_core_resolution(resolution);
        self.refresh_helper_status().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if has_core {
                match warning {
                    Some(warning) => warning,
                    None => format!(
                        "内核已重新检测：{}",
                        version.unwrap_or_else(|| "版本未知".into())
                    ),
                }
            } else {
                "仍未找到可运行的内核".into()
            }),
        })
    }

    pub async fn set_core_update_preferences(
        &self,
        auto_check: bool,
        auto_update: bool,
    ) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        let previous = {
            let mut data = self.data.write().await;
            let previous = (data.core_auto_check, data.core_auto_update);
            data.core_auto_check = auto_check || auto_update;
            data.core_auto_update = auto_update;
            previous
        };
        if let Err(error) = self.persist().await {
            let mut data = self.data.write().await;
            (data.core_auto_check, data.core_auto_update) = previous;
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(match (auto_check || auto_update, auto_update) {
                (true, true) => "已开启内核自动检查与自动安装；仅未连接时安装".into(),
                (true, false) => "已开启内核自动检查，更新前会先提示".into(),
                (false, false) => "已关闭内核自动检查".into(),
                _ => unreachable!(),
            }),
        })
    }

    pub fn open_core_dir(&self) -> Result<()> {
        core_manager::open_core_dir(&self.data_dir)
    }

    pub(crate) async fn set_silent_start(&self, enabled: bool) -> Result<()> {
        let _config = self.config_apply.lock().await;
        let previous = {
            let mut data = self.data.write().await;
            std::mem::replace(&mut data.silent_start, enabled)
        };
        if let Err(error) = self.persist().await {
            self.data.write().await.silent_start = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) async fn set_auto_connect(&self, enabled: bool) -> Result<()> {
        let _config = self.config_apply.lock().await;
        let previous = {
            let mut data = self.data.write().await;
            std::mem::replace(&mut data.auto_connect, enabled)
        };
        if let Err(error) = self.persist().await {
            self.data.write().await.auto_connect = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn current_core_dir(&self) -> Result<std::path::PathBuf> {
        let path = self.core.read_recover().path.clone();
        core_manager::current_core_dir(path.as_deref())
    }

    pub fn open_current_core_dir(&self) -> Result<()> {
        core_manager::open_path(&self.current_core_dir()?)
    }

    pub fn open_core_releases(&self) -> Result<()> {
        core_manager::open_releases_page()
    }

    pub fn start_core_update_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            sleep(Duration::from_secs(8)).await;
            loop {
                let (auto_check, auto_update, last_checked) = {
                    let data = inner.data.read().await;
                    let core = inner.core.read_recover();
                    (data.core_auto_check, data.core_auto_update, core.checked_at)
                };
                let connected = inner.connection.lock().await.connected;
                let check_due = last_checked.is_none_or(|checked| {
                    Utc::now().signed_duration_since(checked).num_hours() >= 6
                });
                if auto_check && check_due && !inner.core_check_running.load(Ordering::SeqCst) {
                    let _ = inner.check_core_update().await;
                }
                if auto_update && !connected && !inner.core_install_running.load(Ordering::SeqCst) {
                    let has_update = {
                        let core = inner.core.read_recover();
                        core.latest_version.as_deref().is_some_and(|latest| {
                            core_manager::is_newer_version(core.version.as_deref(), latest)
                        })
                    };
                    if has_update {
                        let _ = inner.install_core_update().await;
                    }
                }
                sleep(Duration::from_secs(30 * 60)).await;
            }
        });
    }

    async fn refresh_helper_status(&self) {
        let response = helper::status(&self.helper_token).await;
        let expected_core = self.core_version();
        {
            let mut connection = self.connection.lock().await;
            match response {
                Ok(status) => {
                    connection.helper_installed = true;
                    connection.helper_outdated =
                        helper::needs_update(&status, expected_core.as_deref());
                    connection.helper_version = Some(status.version);
                }
                Err(_) => {
                    connection.helper_installed = false;
                    connection.helper_outdated = false;
                    connection.helper_version = None;
                }
            }
        }
    }

    pub async fn check_helper(&self) -> Result<ActionResult> {
        self.refresh_helper_status().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn install_helper(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        self.ensure_not_scanning().await?;
        {
            let connection = self.connection.lock().await;
            if connection.connected || connection.starting {
                bail!("请先断开连接再重新安装特权助手");
            }
        }
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到可用的 Mihomo 内核"))?;
        let status = helper::reinstall(&self.resource_dir, &core_path, &self.helper_token).await?;
        {
            let mut connection = self.connection.lock().await;
            connection.helper_installed = true;
            connection.helper_outdated = false;
            connection.helper_version = Some(status.version);
            connection.error = None;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("TUN 特权助手已安装".into()),
        })
    }

    pub async fn uninstall_helper(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        self.ensure_not_scanning().await?;
        {
            let connection = self.connection.lock().await;
            if connection.connected || connection.starting {
                bail!("请先断开连接");
            }
        }
        helper::uninstall(&self.resource_dir).await?;
        {
            let mut connection = self.connection.lock().await;
            connection.helper_installed = false;
            connection.helper_outdated = false;
            connection.helper_version = None;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("TUN 特权助手已卸载".into()),
        })
    }

    pub async fn helper_logs(&self) -> Result<Vec<String>> {
        let mut logs = Vec::new();
        let path = self.runtime_dir.join("network-events.log");
        let events =
            tokio::task::spawn_blocking(move || vela_runtime::logs::tail(&path, 80)).await?;
        if !events.is_empty() {
            logs.push("— 连接与网络事件 —".into());
            logs.extend(events);
        }
        let path = self.runtime_dir.join("local-core.log");
        let local =
            tokio::task::spawn_blocking(move || vela_runtime::logs::tail(&path, 160)).await?;
        if !local.is_empty() {
            logs.push("— 系统代理内核 —".into());
            logs.extend(local);
        }
        let response = helper::request_async(
            self.helper_token.clone(),
            HelperCommand::Logs { tail: Some(160) },
            Duration::from_secs(3),
        )
        .await;
        match response {
            Ok(response) => {
                let helper_logs = response.logs.unwrap_or_default();
                if !helper_logs.is_empty() {
                    logs.push("— TUN 助手 —".into());
                    logs.extend(helper_logs);
                }
            }
            Err(error) => {
                // Reading local diagnostics must also work before the optional
                // TUN helper is installed. Keep the unavailable source visible
                // alongside any local logs instead of rejecting the whole read.
                logs.push("— TUN 助手 —".into());
                logs.push(format!("助手日志暂不可用：{error}"));
                #[cfg(target_os = "windows")]
                logs.push("助手服务未启动时，请以管理员身份查看 %ProgramData%\\Vela\\helper.log 中的安装错误。".into());
            }
        }
        Ok(logs)
    }

}
