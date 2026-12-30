use crate::pm_table::parse_pm_table;
use crate::types::{ActionResult, CoreTelemetry, CoreTopoInfo, SystemInfo, Telemetry, TuningRequest, TuningState};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SMU_BASE: &str = "/sys/kernel/ryzen_smu_drv";

pub struct SmuBackend {
    info: SystemInfo,
    pm_table_version_raw: u32,
    k10temp_path: Option<PathBuf>,
    igpu_path: Option<PathBuf>,
    allow_smu_writes: bool,
    tuning: TuningState,
}

impl SmuBackend {
    pub fn new(allow_smu_writes: bool) -> Self {
        let (info, pm_ver, k10, igpu) = probe_system(allow_smu_writes);
        let mut tuning = TuningState::default();
        tuning.co_per_core = vec![0; info.core_count.max(1)];
        Self {
            info,
            pm_table_version_raw: pm_ver,
            k10temp_path: k10,
            igpu_path: igpu,
            allow_smu_writes,
            tuning,
        }
    }

    pub fn system_info(&self) -> &SystemInfo {
        &self.info
    }

    pub fn read_telemetry(&mut self) -> Telemetry {
        let mut t = Telemetry::default();
        let pm = if self.info.ryzen_smu_present {
            fs::read(format!("{SMU_BASE}/pm_table"))
                .ok()
                .map(|raw| parse_pm_table(&raw, self.pm_table_version_raw, self.info.core_count))
        } else {
            None
        };

        let k10_tctl = self
            .k10temp_path
            .as_deref()
            .map(|p| read_hwmon_temp(p, "Tctl"))
            .unwrap_or(0.0);
        let igpu_temp = self
            .igpu_path
            .as_deref()
            .map(|p| read_hwmon_temp(p, "edge"))
            .unwrap_or(0.0);

        let mut peak_clk = 0.0;
        if let Some(ref p) = pm {
            t.pm_valid = p.valid;
            t.ppt_limit_w = if p.ppt_limit_w > 0.0 { p.ppt_limit_w } else { self.tuning.ppt_limit_w as f64 };
            t.ppt_value_w = p.ppt_value_w;
            t.tdc_limit_a = if p.tdc_limit_a > 0.0 { p.tdc_limit_a } else { self.tuning.tdc_limit_a as f64 };
            t.tdc_value_a = p.tdc_value_a;
            t.edc_limit_a = if p.edc_limit_a > 0.0 { p.edc_limit_a } else { self.tuning.edc_limit_a as f64 };
            t.edc_value_a = p.edc_value_a;
            t.thm_limit_c = if p.thm_limit_c > 0.0 { p.thm_limit_c } else { self.tuning.thermal_limit_c as f64 };
            t.thm_value_c = if p.thm_value_c > 0.0 { p.thm_value_c } else { k10_tctl };
            t.vcore_peak_v = p.vcore_peak_v;
            t.vcore_avg_v = p.vcore_avg_v;
            t.soc_voltage_v = p.soc_voltage_v;
            t.soc_telemetry_voltage_v = p.soc_telemetry_voltage_v;
            t.vddio_voltage_v = p.vddio_voltage_v;
            t.soc_current_a = p.soc_current_a;
            t.soc_power_w = p.soc_power_w;
            t.fclk_mhz = p.fclk_mhz;
            t.uclk_mhz = p.uclk_mhz;
            t.mclk_mhz = p.mclk_mhz;
            t.mem_clock_mts = if p.mclk_mhz > 0.0 {
                p.mclk_mhz * 2.0
            } else {
                self.info.memory_speed_mts as f64
            };
            if p.mclk_mhz > 100.0 {
                self.info.memory_speed_mts = (p.mclk_mhz * 2.0).round() as u32;
            }
            t.ccd0_temp_c = p.ccd0_temp_c;
            t.ccd1_temp_c = p.ccd1_temp_c;
            t.ccd0_peak_temp_c = p.ccd0_peak_temp_c;
            t.ccd1_peak_temp_c = p.ccd1_peak_temp_c;
            t.avg_clock_mhz = p.avg_clock_mhz;
            peak_clk = p.peak_clock_mhz;
        } else {
            t.ppt_limit_w = self.tuning.ppt_limit_w as f64;
            t.tdc_limit_a = self.tuning.tdc_limit_a as f64;
            t.edc_limit_a = self.tuning.edc_limit_a as f64;
            t.thm_limit_c = self.tuning.thermal_limit_c as f64;
            t.thm_value_c = k10_tctl;
            t.mem_clock_mts = self.info.memory_speed_mts as f64;
        }
        t.igpu_temp_c = igpu_temp;
        t.boost_enabled = read_trimmed("/sys/devices/system/cpu/cpufreq/policy0/boost") != "0";

        for (i, topo) in self.info.topology.iter().enumerate() {
            let cpu0 = topo.thread_ids.first().copied().unwrap_or(i);
            let cur_freq_mhz = read_trimmed(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{cpu0}/scaling_cur_freq"
            ))
            .parse::<f64>()
            .unwrap_or(0.0)
                / 1000.0;
            if peak_clk < 50.0 && cur_freq_mhz > peak_clk {
                peak_clk = cur_freq_mhz;
            }
            let pc = pm.as_ref().and_then(|p| p.cores.get(i));
            t.cores.push(CoreTelemetry {
                core_id: topo.core_id,
                ccd_index: topo.ccd_index,
                pref_core_rank: topo.pref_core_rank,
                ccd_best_marker: topo.ccd_best_marker,
                global_best_marker: topo.global_best_marker,
                temp_c: pc.map(|c| c.temp_c).unwrap_or(k10_tctl),
                power_w: pc.map(|c| c.power_w).unwrap_or(0.0),
                c0_pct: pc.map(|c| c.c0_pct).unwrap_or(0.0),
                c6_pct: pc.map(|c| c.c6_pct).unwrap_or(0.0),
                limit_ghz: pc.map(|c| c.limit_ghz).unwrap_or(5.75),
                eff_clock_mhz: pc.map(|c| c.eff_clock_mhz).unwrap_or(cur_freq_mhz),
                cur_freq_mhz,
                voltage_v: t.vcore_avg_v,
                co_offset: self.tuning.co_per_core.get(i).copied().unwrap_or(0),
            });
        }
        t.peak_clock_mhz = peak_clk;
        t.tuning_state = self.tuning.clone();
        t
    }

    pub fn apply_tuning(&mut self, req: TuningRequest) -> ActionResult {
        if let Some(v) = req.control_mode { self.tuning.control_mode = v; }
        if let Some(v) = req.auto_overclock { self.tuning.auto_overclock = v; }
        if let Some(v) = req.co_mode { self.tuning.co_mode = v; }
        if let Some(v) = req.co_all_cores { self.tuning.co_all_cores = v.clamp(-50, 30); }
        if let Some(v) = req.ppt_limit_w { self.tuning.ppt_limit_w = v.clamp(45, 500); }
        if let Some(v) = req.tdc_limit_a { self.tuning.tdc_limit_a = v.clamp(30, 400); }
        if let Some(v) = req.edc_limit_a { self.tuning.edc_limit_a = v.clamp(40, 450); }
        if let Some(v) = req.thermal_limit_c { self.tuning.thermal_limit_c = v.clamp(60, 95); }
        if let Some(v) = req.boost_override_mhz { self.tuning.boost_override_mhz = v.min(200); }
        if let Some(v) = req.pbo_scalar { self.tuning.pbo_scalar = v.clamp(1, 10); }
        if let Some(v) = req.core_sync { self.tuning.core_sync = v; }
        if let Some(v) = req.target_freq_mhz { self.tuning.target_freq_mhz = v.clamp(1000, 6000); }
        if let Some(arr) = req.co_per_core {
            for (i, val) in arr.into_iter().enumerate() {
                if i < self.tuning.co_per_core.len() {
                    self.tuning.co_per_core[i] = val.clamp(-50, 30);
                }
            }
        }

        if self.info.is_root && self.allow_smu_writes && self.info.ryzen_smu_present {
            if self.tuning.control_mode == "Eco Mode" {
                let _ = self.send_smu_cmd("rsmu_cmd", 0x56, &[88_000]);
                let _ = self.send_smu_cmd("rsmu_cmd", 0x57, &[75_000]);
                let _ = self.send_smu_cmd("rsmu_cmd", 0x58, &[150_000]);
                return ActionResult {
                    ok: true,
                    applied: Some("Applied Eco Mode RSMU limits".to_string()),
                    warnings: None,
                    error: None,
                };
            }
            return ActionResult {
                ok: true,
                applied: Some("Tuning state updated in root daemon".to_string()),
                warnings: None,
                error: None,
            };
        }

        ActionResult {
            ok: true,
            applied: Some("Staged tuning state".to_string()),
            warnings: Some(
                "Safe mode: hardware SMU writes require ryzencontrold as root with --enable-smu-writes."
                    .to_string(),
            ),
            error: None,
        }
    }

    pub fn reset_defaults(&mut self) -> ActionResult {
        let len = self.info.core_count.max(1);
        self.tuning = TuningState::default();
        self.tuning.co_per_core = vec![0; len];
        ActionResult {
            ok: true,
            applied: Some("Reset tuning state to Default".to_string()),
            warnings: None,
            error: None,
        }
    }

    pub fn set_boost(&self, enabled: bool) -> ActionResult {
        if !self.info.is_root {
            return ActionResult {
                ok: false,
                applied: None,
                warnings: None,
                error: Some("Root privileges required to toggle amd-pstate boost".to_string()),
            };
        }
        match fs::write("/sys/devices/system/cpu/cpufreq/boost", if enabled { "1" } else { "0" }) {
            Ok(_) => ActionResult {
                ok: true,
                applied: Some(format!("Boost {}", if enabled { "enabled" } else { "disabled" })),
                warnings: None,
                error: None,
            },
            Err(e) => ActionResult {
                ok: false,
                applied: None,
                warnings: None,
                error: Some(e.to_string()),
            },
        }
    }

    fn send_smu_cmd(&self, mailbox: &str, cmd: u32, args: &[u32]) -> std::io::Result<u32> {
        let mut arg_buf = [0u8; 24];
        for (i, &val) in args.iter().take(6).enumerate() {
            arg_buf[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }
        fs::write(format!("{SMU_BASE}/smu_args"), arg_buf)?;
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("{SMU_BASE}/{mailbox}"))?;
        f.write_all(&cmd.to_le_bytes())?;
        f.flush()?;
        f.seek(SeekFrom::Start(0))?;
        let mut resp = [0u8; 4];
        f.read_exact(&mut resp)?;
        Ok(u32::from_le_bytes(resp))
    }
}

fn read_trimmed(path: &str) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn codename_from_id(id: &str) -> String {
    match id.parse::<u32>().ok() {
        Some(9) => "Vermeer (Zen 3)".to_string(),
        Some(10) => "Cezanne (Zen 3)".to_string(),
        Some(12) => "Raphael (Zen 4)".to_string(),
        Some(14) => "Phoenix (Zen 4)".to_string(),
        Some(17) => "Hawk Point (Zen 4)".to_string(),
        Some(20) => "Strix Point (Zen 5)".to_string(),
        Some(23) => "Granite Ridge (Zen 5)".to_string(),
        Some(24) => "Strix Halo (Zen 5)".to_string(),
        Some(v) => format!("AMD Ryzen (ID {v})"),
        None => "Unknown".to_string(),
    }
}

fn find_hwmon(name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if read_trimmed(&p.join("name").to_string_lossy()) == name {
            return Some(p);
        }
    }
    None
}

fn read_hwmon_temp(dir: &Path, label_contains: &str) -> f64 {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.starts_with("temp") && fname.ends_with("_label") {
                let lbl = read_trimmed(&e.path().to_string_lossy());
                if lbl.to_lowercase().contains(&label_contains.to_lowercase()) {
                    let input_name = fname.replace("_label", "_input");
                    if let Ok(v) = read_trimmed(&dir.join(input_name).to_string_lossy()).parse::<f64>() {
                        return v / 1000.0;
                    }
                }
            }
        }
    }
    read_trimmed(&dir.join("temp1_input").to_string_lossy())
        .parse::<f64>()
        .map(|v| v / 1000.0)
        .unwrap_or(0.0)
}

fn probe_system(allow_smu_writes: bool) -> (SystemInfo, u32, Option<PathBuf>, Option<PathBuf>) {
    let is_root = unsafe { libc::geteuid() == 0 };
    let mut info = SystemInfo {
        is_root,
        msr_available: Path::new("/dev/cpu/0/msr").exists(),
        smu_writes_enabled: is_root && allow_smu_writes,
        memory_type: "DDR5".to_string(),
        memory_speed_mts: 4800,
        ..Default::default()
    };

    if let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if info.cpu_model.is_empty() && line.starts_with("model name") {
                info.cpu_model = line.split_once(':').map(|(_, v)| v.trim().to_string()).unwrap_or_default();
            } else if info.cpu_family == 0 && line.starts_with("cpu family") {
                info.cpu_family = line.split_once(':').and_then(|(_, v)| v.trim().parse().ok()).unwrap_or(0);
            } else if info.cpu_model_num == 0 && line.starts_with("model\t") {
                info.cpu_model_num = line.split_once(':').and_then(|(_, v)| v.trim().parse().ok()).unwrap_or(0);
            } else if info.cpu_stepping == 0 && line.starts_with("stepping") {
                info.cpu_stepping = line.split_once(':').and_then(|(_, v)| v.trim().parse().ok()).unwrap_or(0);
            }
        }
    }

    if let Ok(meminfo) = fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if line.starts_with("MemTotal:") {
                if let Some(kb) = line.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()) {
                    info.memory_total_gb = (kb / (1024.0 * 1024.0)).round() as u32;
                }
                break;
            }
        }
    }

    let mut cpu_nums = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(num) = name.strip_prefix("cpu").and_then(|s| s.parse::<usize>().ok()) {
                cpu_nums.push(num);
            }
        }
    }
    cpu_nums.sort_unstable();
    info.thread_count = cpu_nums.len();

    let mut core_map: BTreeMap<(usize, usize), CoreTopoInfo> = BTreeMap::new();
    let mut dies = BTreeSet::new();
    for cpu in cpu_nums {
        let base = format!("/sys/devices/system/cpu/cpu{cpu}");
        let core_id: usize = read_trimmed(&format!("{base}/topology/core_id")).parse().unwrap_or(cpu);
        let die_id: usize = read_trimmed(&format!("{base}/topology/die_id")).parse().unwrap_or(0);
        dies.insert(die_id);
        let entry = core_map.entry((die_id, core_id)).or_insert_with(|| CoreTopoInfo {
            core_id,
            ccd_index: die_id,
            thread_ids: Vec::new(),
            pref_core_rank: read_trimmed(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{cpu}/amd_pstate_prefcore_ranking"
            ))
            .parse()
            .unwrap_or(0),
            ccd_best_marker: 0,
            global_best_marker: 0,
        });
        entry.thread_ids.push(cpu);
    }

    info.ccd_count = dies.len().max(1);
    let mut topo: Vec<CoreTopoInfo> = core_map.into_values().collect();
    for (idx, c) in topo.iter_mut().enumerate() {
        c.core_id = idx;
    }

    for ccd in 0..info.ccd_count {
        let (mut best, mut second) = (-1, -1);
        for c in topo.iter().filter(|c| c.ccd_index == ccd) {
            if c.pref_core_rank > best {
                second = best;
                best = c.pref_core_rank;
            } else if c.pref_core_rank > second && c.pref_core_rank < best {
                second = c.pref_core_rank;
            }
        }
        for c in topo.iter_mut().filter(|c| c.ccd_index == ccd && c.pref_core_rank > 0) {
            if c.pref_core_rank == best {
                c.ccd_best_marker = 1;
            } else if c.pref_core_rank == second {
                c.ccd_best_marker = 2;
            }
        }
    }

    {
        let (mut best, mut second) = (-1, -1);
        for c in &topo {
            if c.pref_core_rank > best {
                second = best;
                best = c.pref_core_rank;
            } else if c.pref_core_rank > second && c.pref_core_rank < best {
                second = c.pref_core_rank;
            }
        }
        for c in topo.iter_mut().filter(|c| c.pref_core_rank > 0) {
            if c.pref_core_rank == best {
                c.global_best_marker = 1;
            } else if c.pref_core_rank == second {
                c.global_best_marker = 2;
            }
        }
    }

    info.core_count = topo.len();
    info.topology = topo;
    info.scaling_driver = read_trimmed("/sys/devices/system/cpu/cpufreq/policy0/scaling_driver");
    info.boost_enabled = read_trimmed("/sys/devices/system/cpu/cpufreq/policy0/boost") != "0";

    let mut pm_ver_raw = 0u32;
    if Path::new(SMU_BASE).exists() {
        info.ryzen_smu_present = true;
        info.ryzen_smu_version = read_trimmed(&format!("{SMU_BASE}/drv_version"));
        info.smu_fw_version = read_trimmed(&format!("{SMU_BASE}/version"));
        info.codename_id = read_trimmed(&format!("{SMU_BASE}/codename"));
        info.codename_name = codename_from_id(&info.codename_id);
        if let Ok(b) = fs::read(format!("{SMU_BASE}/pm_table_size")) {
            if b.len() >= 8 {
                info.pm_table_size = u64::from_le_bytes(b[..8].try_into().unwrap()) as u32;
            }
        }
        if let Ok(b) = fs::read(format!("{SMU_BASE}/pm_table_version")) {
            if b.len() >= 4 {
                pm_ver_raw = u32::from_le_bytes(b[..4].try_into().unwrap());
                info.pm_table_version = format!("0x{pm_ver_raw:x}");
            }
        }
    }

    (info, pm_ver_raw, find_hwmon("k10temp"), find_hwmon("amdgpu"))
}
