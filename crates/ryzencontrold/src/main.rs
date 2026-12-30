use ryzen_core::{ActionResult, SmuBackend, TuningRequest};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::thread;

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut socket_path = "/run/ryzencontrold.sock".to_string();
    let mut enable_smu_writes = false;
    let mut dump_telemetry = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--socket" => {
                if let Some(v) = args.get(i + 1) {
                    socket_path = v.clone();
                    i += 1;
                }
            }
            "--enable-smu-writes" => enable_smu_writes = true,
            "--dump-telemetry" => dump_telemetry = true,
            "--help" | "-h" => {
                println!("Usage: ryzencontrold [--socket PATH] [--enable-smu-writes] [--dump-telemetry]");
                return;
            }
            _ => {}
        }
        i += 1;
    }

    let mut backend = SmuBackend::new(enable_smu_writes);

    if dump_telemetry {
        let out = json!({
            "info": backend.system_info(),
            "telemetry": backend.read_telemetry(),
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return;
    }

    let _ = fs::remove_file(&socket_path);
    let listener = match UnixListener::bind(&socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Failed to bind {socket_path}: {e}");
            std::process::exit(1);
        }
    };
    let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o666));

    eprintln!(
        "ryzencontrold listening on {} | CPU: {} | SMU: {} | root: {} | smuWrites: {}",
        socket_path,
        backend.system_info().cpu_model,
        if backend.system_info().ryzen_smu_present {
            &backend.system_info().smu_fw_version
        } else {
            "missing"
        },
        backend.system_info().is_root,
        backend.system_info().smu_writes_enabled
    );

    let shared = Arc::new(Mutex::new(backend));
    for stream in listener.incoming() {
        match stream {
            Ok(sock) => {
                let backend = Arc::clone(&shared);
                thread::spawn(move || handle_client(sock, backend));
            }
            Err(e) => eprintln!("Accept error: {e}"),
        }
    }
}

fn handle_client(mut stream: UnixStream, backend: Arc<Mutex<SmuBackend>>) {
    let reader = match stream.try_clone() {
        Ok(s) => BufReader::new(s),
        Err(_) => return,
    };

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                let resp = json!({ "ok": false, "error": "Invalid JSON request" });
                let _ = writeln!(stream, "{resp}");
                continue;
            }
        };

        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let cmd = req.get("cmd").and_then(Value::as_str).unwrap_or("");
        let mut guard = match backend.lock() {
            Ok(g) => g,
            Err(_) => break,
        };

        let resp = match cmd {
            "info" => json!({ "id": id, "cmd": cmd, "ok": true, "data": guard.system_info() }),
            "telemetry" => json!({ "id": id, "cmd": cmd, "ok": true, "data": guard.read_telemetry() }),
            "apply_tuning" => {
                let params: TuningRequest = req
                    .get("params")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or(TuningRequest {
                        control_mode: None,
                        auto_overclock: None,
                        co_mode: None,
                        co_all_cores: None,
                        co_per_core: None,
                        ppt_limit_w: None,
                        tdc_limit_a: None,
                        edc_limit_a: None,
                        thermal_limit_c: None,
                        boost_override_mhz: None,
                        pbo_scalar: None,
                        core_sync: None,
                        target_freq_mhz: None,
                    });
                let res: ActionResult = guard.apply_tuning(params);
                let mut v = serde_json::to_value(res).unwrap();
                v["id"] = id;
                v["cmd"] = Value::String(cmd.to_string());
                v
            }
            "reset_defaults" => {
                let mut v = serde_json::to_value(guard.reset_defaults()).unwrap();
                v["id"] = id;
                v["cmd"] = Value::String(cmd.to_string());
                v
            }
            "set_boost" => {
                let enabled = req.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let mut v = serde_json::to_value(guard.set_boost(enabled)).unwrap();
                v["id"] = id;
                v["cmd"] = Value::String(cmd.to_string());
                v
            }
            _ => json!({ "id": id, "cmd": cmd, "ok": false, "error": format!("Unknown command: {cmd}") }),
        };

        if writeln!(stream, "{resp}").is_err() || stream.flush().is_err() {
            break;
        }
    }
}
