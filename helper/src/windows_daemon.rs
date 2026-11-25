use std::{
    ffi::OsString,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use std::{path::Path, thread, time::Instant};
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};
use windows_service::{
    service::{ServiceAccess, ServiceErrorControl, ServiceInfo, ServiceStartType},
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "VelaHelper";
define_windows_service!(service_entry, service_main);

pub fn uninstall() -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| e.to_string())?;
    let service = match manager.open_service(
        NAME,
        ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE,
    ) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            return Ok(());
        }
        Err(error) => return Err(format!("无法访问 Vela 服务：{error}")),
    };
    let status = service.query_status().map_err(|e| e.to_string())?;
    if status.current_state != ServiceState::Stopped {
        if status.current_state != ServiceState::StopPending {
            match service.stop() {
                Ok(_) => {}
                Err(windows_service::Error::Winapi(error))
                    if error.raw_os_error() == Some(1062) => {}
                Err(error) => return Err(format!("无法停止 Vela 服务：{error}")),
            }
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        while service
            .query_status()
            .map_err(|e| e.to_string())?
            .current_state
            != ServiceState::Stopped
        {
            if Instant::now() >= deadline {
                return Err("Vela 服务停止超时，请稍后重试".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    service
        .delete()
        .map_err(|e| format!("无法删除旧 Vela 服务：{e}"))?;
    drop(service);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match manager.open_service(NAME, ServiceAccess::QUERY_STATUS) {
            Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
                return Ok(());
            }
            Ok(_) => {}
            Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1072) => {}
            Err(error) => return Err(error.to_string()),
        }
        if Instant::now() >= deadline {
            return Err("旧服务仍在删除，请关闭系统服务管理窗口后重试".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn install(helper: &Path) -> Result<(), String> {
    let manager =
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CREATE_SERVICE)
            .map_err(|e| e.to_string())?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: "Vela Helper".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: helper.into(),
        launch_arguments: vec!["--serve".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let service = manager
        .create_service(&info, ServiceAccess::START | ServiceAccess::QUERY_STATUS)
        .map_err(|e| format!("无法创建 Vela 服务：{e}"))?;
    service
        .start::<&str>(&[])
        .map_err(|e| format!("无法启动 Vela 服务：{e}"))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = service.query_status().map_err(|e| e.to_string())?;
        if status.current_state == ServiceState::Running {
            return Ok(());
        }
        if status.current_state == ServiceState::Stopped {
            return Err(format!("Vela 服务启动后退出：{:?}", status.exit_code));
        }
        if Instant::now() >= deadline {
            return Err("Vela 服务启动超时".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn run() -> Result<(), String> {
    service_dispatcher::start(NAME, service_entry)
        .map_err(|error| format!("无法连接 Windows 服务控制器：{error}"))
}

fn service_main(_: Vec<OsString>) {
    if let Err(error) = run_service() {
        super::record_error(&error.to_string());
    }
}

fn run_service() -> windows_service::Result<()> {
    let stopping = Arc::new(AtomicBool::new(false));
    let signal = stopping.clone();
    let handle = service_control_handler::register(NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            signal.store(true, Ordering::SeqCst);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let status = |state, accepted, code| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accepted,
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    };
    handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        0,
    ))?;
    let result = super::serve_with_shutdown(stopping);
    if let Err(error) = &result {
        super::record_error(error);
    }
    handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        u32::from(result.is_err()),
    ))?;
    Ok(())
}
