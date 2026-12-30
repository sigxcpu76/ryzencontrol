#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ryzen_core::{ActionResult, Profile, SmuBackend, SystemInfo, Telemetry, TuningRequest};
use serde::Serialize;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tauri::State;

struct AppState {
    socket_path: String,
    local_backend: Mutex<SmuBackend>,
    profiles: Mutex<Vec<Profile>>,
    stress_cancel: Arc<AtomicBool>,
    stress_threads: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InfoEnvelope {
    connected_daemon: bool,
    socket_path: String,
    info: SystemInfo,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TelemetryEnvelope {
    connected_daemon: bool,
    telemetry: Telemetry,
}

fn daemon_rpc(socket_path: &str, cmd: &str, extra: Option<Value>) -> Option<Value> {
    let mut stream = UnixStream::connect(socket_path).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
    let mut req = extra.unwrap_or_else(|| json!({}));
    req["id"] = json!(1);
    req["cmd"] = json!(cmd);
    writeln!(stream, "{req}").ok()?;
    stream.flush().ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

fn profiles_path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = base.join("ryzencontrol");
    let _ = fs::create_dir_all(&dir);
    dir.join("profiles.json")
}

fn load_profiles() -> Vec<Profile> {
    let p = profiles_path();
    if let Ok(text) = fs::read_to_string(&p) {
        if let Ok(list) = serde_json::from_str::<Vec<Profile>>(&text) {
            if !list.is_empty() {
                return list;
            }
        }
    }
    let default = vec![Profile {
        name: "Profile 1".to_string(),
        control_mode: "PBO Advanced".to_string(),
        auto_overclock: false,
        co_mode: "All Cores".to_string(),
        co_all_cores: -15,
        co_per_core: vec![0; 16],
        ppt_limit_w: 200,
        tdc_limit_a: 160,
        edc_limit_a: 225,
        thermal_limit_c: 90,
        boost_override_mhz: 0,
        pbo_scalar: 1,
        core_sync: false,
        target_freq_mhz: 4300,
    }];
    save_profiles_disk(&default);
    default
}

fn save_profiles_disk(list: &[Profile]) {
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = fs::write(profiles_path(), json);
    }
}

#[tauri::command]
fn get_system_info(state: State<'_, AppState>) -> Result<InfoEnvelope, String> {
    if let Some(resp) = daemon_rpc(&state.socket_path, "info", None) {
        if resp.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Ok(info) = serde_json::from_value::<SystemInfo>(resp["data"].clone()) {
                return Ok(InfoEnvelope {
                    connected_daemon: true,
                    socket_path: state.socket_path.clone(),
                    info,
                });
            }
        }
    }
    let guard = state.local_backend.lock().map_err(|e| e.to_string())?;
    Ok(InfoEnvelope {
        connected_daemon: false,
        socket_path: state.socket_path.clone(),
        info: guard.system_info().clone(),
    })
}

#[tauri::command]
fn get_telemetry(state: State<'_, AppState>) -> Result<TelemetryEnvelope, String> {
    if let Some(resp) = daemon_rpc(&state.socket_path, "telemetry", None) {
        if resp.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Ok(telemetry) = serde_json::from_value::<Telemetry>(resp["data"].clone()) {
                return Ok(TelemetryEnvelope {
                    connected_daemon: true,
                    telemetry,
                });
            }
        }
    }
    let mut guard = state.local_backend.lock().map_err(|e| e.to_string())?;
    Ok(TelemetryEnvelope {
        connected_daemon: false,
        telemetry: guard.read_telemetry(),
    })
}

#[tauri::command]
fn apply_tuning(state: State<'_, AppState>, params: TuningRequest) -> Result<ActionResult, String> {
    if let Some(resp) = daemon_rpc(
        &state.socket_path,
        "apply_tuning",
        Some(json!({ "params": params })),
    ) {
        if let Ok(res) = serde_json::from_value::<ActionResult>(resp) {
            return Ok(res);
        }
    }
    let mut guard = state.local_backend.lock().map_err(|e| e.to_string())?;
    Ok(guard.apply_tuning(params))
}

#[tauri::command]
fn reset_defaults(state: State<'_, AppState>) -> Result<ActionResult, String> {
    if let Some(resp) = daemon_rpc(&state.socket_path, "reset_defaults", None) {
        if let Ok(res) = serde_json::from_value::<ActionResult>(resp) {
            return Ok(res);
        }
    }
    let mut guard = state.local_backend.lock().map_err(|e| e.to_string())?;
    Ok(guard.reset_defaults())
}

#[tauri::command]
fn set_boost(state: State<'_, AppState>, enabled: bool) -> Result<ActionResult, String> {
    if let Some(resp) = daemon_rpc(
        &state.socket_path,
        "set_boost",
        Some(json!({ "enabled": enabled })),
    ) {
        if let Ok(res) = serde_json::from_value::<ActionResult>(resp) {
            return Ok(res);
        }
    }
    let guard = state.local_backend.lock().map_err(|e| e.to_string())?;
    Ok(guard.set_boost(enabled))
}

#[tauri::command]
fn get_profiles(state: State<'_, AppState>) -> Result<Vec<Profile>, String> {
    let guard = state.profiles.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn save_profile(state: State<'_, AppState>, profile: Profile) -> Result<Vec<Profile>, String> {
    let mut guard = state.profiles.lock().map_err(|e| e.to_string())?;
    if let Some(existing) = guard.iter_mut().find(|p| p.name == profile.name) {
        *existing = profile;
    } else {
        guard.push(profile);
    }
    save_profiles_disk(&guard);
    Ok(guard.clone())
}

#[tauri::command]
fn duplicate_profile(state: State<'_, AppState>, index: usize) -> Result<Vec<Profile>, String> {
    let mut guard = state.profiles.lock().map_err(|e| e.to_string())?;
    if let Some(orig) = guard.get(index).cloned() {
        let mut copy = orig;
        copy.name = format!("{} Copy", copy.name);
        guard.push(copy);
        save_profiles_disk(&guard);
    }
    Ok(guard.clone())
}

#[tauri::command]
fn delete_profile(state: State<'_, AppState>, index: usize) -> Result<Vec<Profile>, String> {
    let mut guard = state.profiles.lock().map_err(|e| e.to_string())?;
    if guard.len() > 1 && index < guard.len() {
        guard.remove(index);
        save_profiles_disk(&guard);
    }
    Ok(guard.clone())
}

#[tauri::command]
fn start_stress_test(state: State<'_, AppState>, duration_sec: u64) -> Result<bool, String> {
    stop_stress_internal(&state);
    state.stress_cancel.store(false, Ordering::Relaxed);
    let threads = thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut handles = state.stress_threads.lock().map_err(|e| e.to_string())?;
    for _ in 0..threads {
        let cancel = Arc::clone(&state.stress_cancel);
        handles.push(thread::spawn(move || {
            let mut acc: f64 = 1.0001;
            while !cancel.load(Ordering::Relaxed) {
                for _ in 0..20_000 {
                    acc = acc.sin() * acc.cos() + 1.00001;
                    std::hint::black_box(acc);
                }
            }
        }));
    }
    let cancel_timer = Arc::clone(&state.stress_cancel);
    let secs = duration_sec.clamp(5, 300);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(secs));
        cancel_timer.store(true, Ordering::Relaxed);
    });
    Ok(true)
}

fn stop_stress_internal(state: &AppState) {
    state.stress_cancel.store(true, Ordering::Relaxed);
    if let Ok(mut handles) = state.stress_threads.lock() {
        for h in handles.drain(..) {
            let _ = h.join();
        }
    }
}

#[tauri::command]
fn stop_stress_test(state: State<'_, AppState>) -> Result<bool, String> {
    stop_stress_internal(&state);
    Ok(true)
}

#[tauri::command]
fn is_stress_running(state: State<'_, AppState>) -> Result<bool, String> {
    let mut handles = state.stress_threads.lock().map_err(|e| e.to_string())?;
    handles.retain(|h| !h.is_finished());
    if state.stress_cancel.load(Ordering::Relaxed) && handles.is_empty() {
        return Ok(false);
    }
    Ok(!handles.is_empty() && !state.stress_cancel.load(Ordering::Relaxed))
}

fn main() {
    let mut socket_path = "/run/ryzencontrold.sock".to_string();
    let args: Vec<String> = env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--socket" {
            if let Some(v) = args.get(i + 1) {
                socket_path = v.clone();
                i += 1;
            }
        }
        i += 1;
    }

    let state = AppState {
        socket_path,
        local_backend: Mutex::new(SmuBackend::new(false)),
        profiles: Mutex::new(load_profiles()),
        stress_cancel: Arc::new(AtomicBool::new(false)),
        stress_threads: Mutex::new(Vec::new()),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_system_info,
            get_telemetry,
            apply_tuning,
            reset_defaults,
            set_boost,
            get_profiles,
            save_profile,
            duplicate_profile,
            delete_profile,
            start_stress_test,
            stop_stress_test,
            is_stress_running,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
