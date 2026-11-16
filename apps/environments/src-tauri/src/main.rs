#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::Manager as _;
use vela_environment::{model::EnvironmentProfile, routes::Import, runtime::Manager};
struct Inner {
    manager: Manager,
    pending: Option<(String, Instant, Import)>,
}
struct State(Arc<Mutex<Inner>>);
fn snapshot(inner: &mut Inner) -> Value {
    let sessions = inner.manager.poll();
    let s = &inner.manager.store;
    json!({"environments":s.environments,"routes":s.routes.iter().map(|r|json!({"id":r.id,"name":r.name,"source":r.source,"hops":r.proxies.len()})).collect::<Vec<_>>(),"sessions":sessions,"corePath":s.core_path,"capabilities":vela_environment::model::capabilities(),"browsers":vela_environment::browser::discover()})
}
fn value<'a>(args: &'a Value, key: &str) -> anyhow::Result<&'a str> {
    args[key]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少参数：{key}"))
}
#[tauri::command]
async fn execute(
    state: tauri::State<'_, State>,
    action: String,
    args: Value,
) -> Result<Value, String> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Value> {
        // Native dialogs are opened before taking the manager lock.
        let selected = match action.as_str() {
            "pick_core" | "pick_browser" => rfd::FileDialog::new().pick_file(),
            "pick_workdir" => rfd::FileDialog::new().pick_folder(),
            "import_preview" => rfd::FileDialog::new()
                .add_filter("Vela 加密备份", &["velabackup", "prbackup"])
                .pick_file(),
            "export_diagnostic" => rfd::FileDialog::new()
                .set_file_name("vela-environments-diagnostic.json")
                .save_file(),
            _ => None,
        };
        let mut inner = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("环境状态不可用"))?;
        match action.as_str() {
            "snapshot" => return Ok(snapshot(&mut inner)),
            "pick_browser" | "pick_workdir" => {
                return Ok(json!(selected.map(|p| p.to_string_lossy().into_owned())));
            }
            "pick_core" => {
                if let Some(path) = selected {
                    let old = inner.manager.store.core_path.clone();
                    inner.manager.store.core_path = path.to_string_lossy().into_owned();
                    if let Err(e) = inner.manager.persist() {
                        inner.manager.store.core_path = old;
                        return Err(e);
                    }
                }
            }
            "add_route" => {
                let route = vela_environment::routes::manual(
                    value(&args, "name")?,
                    value(&args, "endpoint")?,
                    args["username"].as_str().unwrap_or(""),
                    args["password"].as_str().unwrap_or(""),
                )?;
                inner.manager.add_route(route)?;
            }
            "import_preview" => {
                inner.pending = None;
                if let Some(path) = selected {
                    anyhow::ensure!(
                        std::fs::metadata(&path)?.len() <= 24 * 1024 * 1024,
                        "备份超过大小限制"
                    );
                    let password = zeroize::Zeroizing::new(value(&args, "password")?.to_owned());
                    let import = Import::decrypt(&std::fs::read(path)?, &password)?;
                    let token = uuid::Uuid::new_v4().to_string();
                    let choices = import.choices();
                    inner.pending = Some((token.clone(), Instant::now(), import));
                    return Ok(json!({"token":token,"choices":choices}));
                }
                return Ok(Value::Null);
            }
            "import_select" => {
                let (token, created, import) = inner
                    .pending
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("请重新选择备份"))?;
                anyhow::ensure!(
                    created.elapsed() < Duration::from_secs(300) && token == value(&args, "token")?,
                    "导入预览已过期"
                );
                let route = import.select(value(&args, "id")?)?;
                inner.manager.add_route(route)?;
                inner.pending = None;
            }
            "import_cancel" => {
                inner.pending = None;
            }
            "save_profile" => {
                let mut p: EnvironmentProfile = serde_json::from_value(args)?;
                if p.id.is_empty() {
                    p.id = uuid::Uuid::new_v4().to_string();
                }
                inner.manager.save_profile(p)?;
            }
            "delete" => inner.manager.delete(value(&args, "id")?)?,
            "start" => inner.manager.start(value(&args, "id")?)?,
            "stop" => inner.manager.stop(value(&args, "id")?),
            "browser" => inner.manager.browser(value(&args, "id")?)?,
            "terminal" => inner.manager.terminal(value(&args, "id")?)?,
            "terminal_write" => {
                inner
                    .manager
                    .terminal_input(value(&args, "id")?, value(&args, "data")?)?;
                return Ok(Value::Null);
            }
            "terminal_read" => {
                return Ok(inner
                    .manager
                    .terminal_chunk(value(&args, "id")?, args["cursor"].as_u64().unwrap_or(0)));
            }
            "terminal_resize" => {
                let cols = args["cols"].as_u64().unwrap_or(100);
                let rows = args["rows"].as_u64().unwrap_or(24);
                anyhow::ensure!(cols <= 500 && rows <= 200, "尺寸无效");
                inner
                    .manager
                    .terminal_resize(value(&args, "id")?, cols as u16, rows as u16)?;
                return Ok(Value::Null);
            }
            "probe" => {
                return Ok(serde_json::to_value(
                    inner.manager.probe(value(&args, "id")?)?,
                )?);
            }
            "export_diagnostic" => {
                if let Some(path) = selected {
                    let data = inner.manager.diagnostic();
                    vela_environment::storage::atomic_write(
                        &path,
                        &serde_json::to_vec_pretty(&data)?,
                    )?;
                }
            }
            _ => anyhow::bail!("未知操作"),
        }
        Ok(snapshot(&mut inner))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|s| s == "--supervise-gateway") {
        if args.len() != 5 {
            std::process::exit(2);
        }
        if vela_environment::runtime::supervise_gateway(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
            std::path::Path::new(&args[4]),
        )
        .is_err()
        {
            std::process::exit(1);
        }
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            #[cfg(feature = "smoke")]
            let root = std::env::var_os("VELA_ENV_SMOKE_ROOT")
                .map(std::path::PathBuf::from)
                .unwrap_or(root);
            let mut manager = Manager::new(root)?;
            manager.supervisor = Some(std::env::current_exe()?);
            let bundled = app
                .path()
                .resource_dir()?
                .join("bin")
                .join(if cfg!(windows) {
                    "mihomo.exe"
                } else {
                    "mihomo"
                });
            if manager.store.core_path.is_empty() && bundled.is_file() {
                manager.store.core_path = bundled.to_string_lossy().into_owned();
                manager.persist()?;
            }
            let shared = Arc::new(Mutex::new(Inner {
                manager,
                pending: None,
            }));
            let weak = Arc::downgrade(&shared);
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let Some(state) = weak.upgrade() else {
                        break;
                    };
                    if let Ok(mut s) = state.lock() {
                        s.manager.poll();
                        if s.pending
                            .as_ref()
                            .is_some_and(|(_, t, _)| t.elapsed() > Duration::from_secs(300))
                        {
                            s.pending = None;
                        }
                    }
                }
            });
            app.manage(State(shared));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![execute])
        .build(tauri::generate_context!())
        .expect("无法启动 Vela Environments")
        .run(|app, event| {
            if matches!(
                event,
                tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }
            ) {
                if let Some(state) = app.try_state::<State>() {
                    if let Ok(mut s) = state.0.lock() {
                        s.manager.stop_all();
                    }
                }
            }
        });
}
