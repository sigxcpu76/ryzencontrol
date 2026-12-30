use crate::pm_table::parse_pm_table;
use crate::types::{ActionResult, CoreTelemetry, CoreTopoInfo, SystemInfo, Telemetry, TuningRequest, TuningState};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SMU_BASE: &str = "/sys/kernel/ryzen_smu_drv";
const SMU_STATUS_OK: u32 = 1;

#[derive(Debug, Clone, Copy, Default)]
struct SmuCommands {
    is_apu: bool,
    co_min: i32,
    co_max: i32,
    rsmu_ppt: u32,
    mp1_ppt: u32,
    rsmu_tdc: u32,
    mp1_tdc: u32,
    rsmu_edc: u32,
    mp1_edc: u32,
    rsmu_tctl_max: u32,
    mp1_tctl_max: u32,
    rsmu_pbo_scalar: u32,
    mp1_pbo_scalar: u32,
    rsmu_set_co_core: u32,
    mp1_set_co_core: u32,
    rsmu_set_co_all: u32,
    mp1_set_co_all: u32,
    rsmu_get_co_core: u32,
    rsmu_enable_oc: u32,
    mp1_enable_oc: u32,
    rsmu_disable_oc: u32,
    mp1_disable_oc: u32,
    rsmu_set_freq_all: u32,
    mp1_set_freq_all: u32,
    rsmu_get_fmax: u32,
    rsmu_set_fmax_all: u32,
    rsmu_get_fused_ppt: u32,
    rsmu_get_fused_tdc: u32,
    rsmu_get_fused_edc: u32,
    rsmu_get_fused_temp: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CpuCodename {
    Vermeer,
    Cezanne,
    Raphael,
    Phoenix,
    HawkPoint,
    StrixPoint,
    GraniteRidge,
    StrixHalo,
}

fn uses_extended_codename_enum(drv_version: &str) -> bool {
    let mut parts = drv_version.trim().split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 0 || minor >= 4
}

fn resolve_codename(codename_id: &str, drv_version: &str) -> Option<CpuCodename> {
    let id = codename_id.parse::<u32>().ok()?;
    if uses_extended_codename_enum(drv_version) {
        // brauliobo/ryzen_smu 0.4.x enum layout
        match id {
            12 => Some(CpuCodename::Vermeer),
            14 => Some(CpuCodename::Cezanne),
            20 => Some(CpuCodename::Raphael),
            21 => Some(CpuCodename::Phoenix),
            22 => Some(CpuCodename::StrixPoint),
            23 => Some(CpuCodename::GraniteRidge),
            24 => Some(CpuCodename::HawkPoint),
            26 => Some(CpuCodename::StrixHalo),
            _ => None,
        }
    } else {
        // Legacy leogx9r/amkillam ryzen_smu enum layout
        match id {
            9 => Some(CpuCodename::Vermeer),
            10 => Some(CpuCodename::Cezanne),
            12 => Some(CpuCodename::Raphael),
            14 => Some(CpuCodename::Phoenix),
            17 => Some(CpuCodename::HawkPoint),
            20 => Some(CpuCodename::StrixPoint),
            23 => Some(CpuCodename::GraniteRidge),
            24 => Some(CpuCodename::StrixHalo),
            _ => None,
        }
    }
}

impl SmuCommands {
    fn for_codename(codename_id: &str, drv_version: &str) -> Self {
        match resolve_codename(codename_id, drv_version) {
            // Zen 4 (Raphael) & Zen 5 (Granite Ridge)
            Some(CpuCodename::Raphael | CpuCodename::GraniteRidge) => Self {
                is_apu: false,
                co_min: -50,
                co_max: 30,
                rsmu_ppt: 0x56,
                mp1_ppt: 0x3E,
                rsmu_tdc: 0x57,
                mp1_tdc: 0x3C,
                rsmu_edc: 0x58,
                mp1_edc: 0x3D,
                rsmu_tctl_max: 0x59,
                mp1_tctl_max: 0x3F,
                rsmu_pbo_scalar: 0x5B,
                mp1_pbo_scalar: 0x2F,
                rsmu_set_co_core: 0x06,
                mp1_set_co_core: 0x35,
                rsmu_set_co_all: 0x07,
                mp1_set_co_all: 0x36,
                rsmu_get_co_core: 0xD5,
                rsmu_enable_oc: 0x5D,
                mp1_enable_oc: 0x24,
                rsmu_disable_oc: 0x5E,
                mp1_disable_oc: 0x25,
                rsmu_set_freq_all: 0x5F,
                mp1_set_freq_all: 0x26,
                rsmu_get_fmax: 0x6E,
                rsmu_set_fmax_all: 0x70,
                rsmu_get_fused_ppt: 0xD9,
                rsmu_get_fused_tdc: 0xDB,
                rsmu_get_fused_edc: 0xDC,
                rsmu_get_fused_temp: 0xDE,
            },
            // Zen 3 (Vermeer)
            Some(CpuCodename::Vermeer) => Self {
                is_apu: false,
                co_min: -30,
                co_max: 30,
                rsmu_ppt: 0x53,
                mp1_ppt: 0x3D,
                rsmu_tdc: 0x54,
                mp1_tdc: 0x3B,
                rsmu_edc: 0x55,
                mp1_edc: 0x3C,
                rsmu_tctl_max: 0x56,
                mp1_tctl_max: 0x3E,
                rsmu_pbo_scalar: 0x58,
                mp1_pbo_scalar: 0x2F,
                rsmu_set_co_core: 0x0A,
                mp1_set_co_core: 0x35,
                rsmu_set_co_all: 0x0B,
                mp1_set_co_all: 0x36,
                rsmu_get_co_core: 0x7C,
                rsmu_enable_oc: 0x5A,
                mp1_enable_oc: 0x24,
                rsmu_disable_oc: 0x5B,
                mp1_disable_oc: 0x25,
                rsmu_set_freq_all: 0x5C,
                mp1_set_freq_all: 0x26,
                rsmu_get_fmax: 0x6E,
                ..Default::default()
            },
            // Zen 4/5 APUs (Phoenix, Hawk Point, Strix Point, Strix Halo)
            Some(
                codename @ (CpuCodename::Phoenix
                | CpuCodename::HawkPoint
                | CpuCodename::StrixPoint
                | CpuCodename::StrixHalo),
            ) => {
                let is_strix = matches!(codename, CpuCodename::StrixPoint | CpuCodename::StrixHalo);
                Self {
                    is_apu: true,
                    co_min: -50,
                    co_max: 30,
                    rsmu_pbo_scalar: 0x3E,
                    mp1_pbo_scalar: 0x63,
                    rsmu_set_co_core: 0x53,
                    mp1_set_co_core: 0x4B,
                    rsmu_set_co_all: 0x5D,
                    mp1_set_co_all: 0x4C,
                    rsmu_get_co_core: if is_strix { 0xAF } else { 0xE1 },
                    mp1_enable_oc: 0x57,
                    mp1_disable_oc: 0x58,
                    mp1_set_freq_all: 0x59,
                    rsmu_set_fmax_all: 0x47,
                    rsmu_get_fused_ppt: 0x11,
                    rsmu_get_fused_tdc: 0x15,
                    ..Default::default()
                }
            }
            _ => Self {
                co_min: -30,
                co_max: 30,
                ..Default::default()
            },
        }
    }
}

fn make_psm_margin_arg(margin: i32) -> u32 {
    (margin as i16 as u16) as u32
}

fn decode_psm_margin(raw: u32) -> i32 {
    (raw as u16 as i16) as i32
}

fn make_core_mask(cpu_family: u32, ccd: usize, raw_core_id: usize) -> u32 {
    let ccd_bits = ((ccd as u32) & 0xF) << 28;
    if cpu_family > 0x17 {
        ccd_bits | (((raw_core_id as u32) % 8) << 20)
    } else {
        let ccx = ((raw_core_id as u32) / 4) % 2;
        ccd_bits | (ccx << 24) | (((raw_core_id as u32) % 4) << 20)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FusedLimits {
    ppt_w: u32,
    tdc_a: u32,
    edc_a: u32,
    temp_c: u32,
    fmax_mhz: u32,
}

pub struct SmuBackend {
    info: SystemInfo,
    pm_table_version_raw: u32,
    k10temp_path: Option<PathBuf>,
    igpu_path: Option<PathBuf>,
    allow_smu_writes: bool,
    tuning: TuningState,
    cmds: SmuCommands,
    core_masks: Vec<u32>,
    fused: FusedLimits,
    oc_mode_active: bool,
}

impl SmuBackend {
    pub fn new(allow_smu_writes: bool) -> Self {
        let (info, pm_ver, k10, igpu, core_masks) = probe_system(allow_smu_writes);
        let cmds = SmuCommands::for_codename(&info.codename_id, &info.ryzen_smu_version);
        let mut tuning = TuningState::default();
        tuning.co_per_core = vec![0; info.core_count.max(1)];
        let mut backend = Self {
            info,
            pm_table_version_raw: pm_ver,
            k10temp_path: k10,
            igpu_path: igpu,
            allow_smu_writes,
            tuning,
            cmds,
            core_masks,
            fused: FusedLimits::default(),
            oc_mode_active: false,
        };
        backend.sync_from_hardware();
        backend
    }

    fn sync_from_hardware(&mut self) {
        if !self.info.ryzen_smu_present {
            return;
        }
        // Populate active limits from PM table (world-readable)
        if let Ok(raw) = fs::read(format!("{SMU_BASE}/pm_table")) {
            let pm = parse_pm_table(&raw, self.pm_table_version_raw, self.info.core_count);
            if pm.valid {
                if pm.ppt_limit_w > 0.0 { self.tuning.ppt_limit_w = pm.ppt_limit_w.round() as u32; }
                if pm.tdc_limit_a > 0.0 { self.tuning.tdc_limit_a = pm.tdc_limit_a.round() as u32; }
                if pm.edc_limit_a > 0.0 { self.tuning.edc_limit_a = pm.edc_limit_a.round() as u32; }
                if pm.thm_limit_c > 0.0 { self.tuning.thermal_limit_c = pm.thm_limit_c.round() as u32; }
            }
        }
        if !self.info.is_root {
            return;
        }
        // Read fused defaults and base FMax via RSMU (read-only queries)
        if self.cmds.rsmu_get_fused_ppt != 0 {
            if let Ok((SMU_STATUS_OK, out)) = self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_fused_ppt, &[]) {
                self.fused.ppt_w = out[0] / 1000;
            }
        }
        if self.cmds.rsmu_get_fused_tdc != 0 {
            if let Ok((SMU_STATUS_OK, out)) = self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_fused_tdc, &[]) {
                self.fused.tdc_a = out[0] / 1000;
            }
        }
        if self.cmds.rsmu_get_fused_edc != 0 {
            if let Ok((SMU_STATUS_OK, out)) = self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_fused_edc, &[]) {
                self.fused.edc_a = out[0] / 1000;
            }
        }
        if self.cmds.rsmu_get_fused_temp != 0 {
            if let Ok((SMU_STATUS_OK, out)) = self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_fused_temp, &[]) {
                self.fused.temp_c = out[0];
            }
        }
        if self.cmds.rsmu_get_fmax != 0 {
            if let Ok((SMU_STATUS_OK, out)) = self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_fmax, &[]) {
                if out[0] >= 1000 && out[0] <= 8000 {
                    self.fused.fmax_mhz = out[0];
                }
            }
        }
        if let Some(margins) = self.read_hw_co_margins() {
            self.tuning.co_per_core = margins.clone();
            if let Some(&first) = margins.first() {
                if margins.iter().all(|&m| m == first) {
                    if first == 0 {
                        self.tuning.co_mode = "OFF".to_string();
                        self.tuning.co_all_cores = 0;
                    } else {
                        self.tuning.co_mode = "All Cores".to_string();
                        self.tuning.co_all_cores = first;
                    }
                } else {
                    self.tuning.co_mode = "Per Core".to_string();
                }
            }
        }
    }

    fn read_hw_co_margins(&self) -> Option<Vec<i32>> {
        if !self.info.is_root || !self.info.ryzen_smu_present || self.cmds.rsmu_get_co_core == 0 {
            return None;
        }
        let mut out_margins = Vec::with_capacity(self.core_masks.len());
        for (i, &mask) in self.core_masks.iter().enumerate() {
            let arg = if self.cmds.is_apu { i as u32 } else { mask };
            match self.send_smu_cmd_raw("rsmu_cmd", self.cmds.rsmu_get_co_core, &[arg]) {
                Ok((SMU_STATUS_OK, out)) => {
                    let margin = decode_psm_margin(out[0]);
                    if margin < self.cmds.co_min || margin > self.cmds.co_max {
                        return None;
                    }
                    out_margins.push(margin);
                }
                _ => return None,
            }
        }
        Some(out_margins)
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
                temp_c: pc.map(|c| c.temp_c).filter(|&v| v > 0.0).unwrap_or(k10_tctl),
                power_w: pc.map(|c| c.power_w).unwrap_or(0.0),
                c0_pct: pc.map(|c| c.c0_pct).unwrap_or(0.0),
                c6_pct: pc.map(|c| c.c6_pct).unwrap_or(0.0),
                limit_ghz: pc.map(|c| c.limit_ghz).filter(|&v| v > 0.0).unwrap_or(5.75),
                eff_clock_mhz: pc.map(|c| c.eff_clock_mhz).filter(|&v| v > 0.0).unwrap_or(cur_freq_mhz),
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
        let co_min = self.cmds.co_min;
        let co_max = self.cmds.co_max;
        if let Some(v) = req.control_mode { self.tuning.control_mode = v; }
        if let Some(v) = req.auto_overclock { self.tuning.auto_overclock = v; }
        if let Some(v) = req.co_mode { self.tuning.co_mode = v; }
        if let Some(v) = req.co_all_cores { self.tuning.co_all_cores = v.clamp(co_min, co_max); }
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
                    self.tuning.co_per_core[i] = val.clamp(co_min, co_max);
                }
            }
        }

        if !(self.info.is_root && self.allow_smu_writes && self.info.ryzen_smu_present) {
            return ActionResult {
                ok: true,
                applied: Some("Staged tuning state".to_string()),
                warnings: Some(
                    "Safe mode: hardware SMU writes require ryzencontrold as root with --enable-smu-writes."
                        .to_string(),
                ),
                error: None,
            };
        }

        let mut applied = Vec::new();
        let mut errors = Vec::new();

        // 1. Control Mode (OC / PBO / Eco / Default)
        if self.tuning.control_mode != "Manual" && self.oc_mode_active {
            match self.send_rsmu_or_mp1(self.cmds.rsmu_disable_oc, self.cmds.mp1_disable_oc, &[]) {
                Ok(_) => {
                    self.oc_mode_active = false;
                    applied.push("Manual OC disabled".to_string());
                }
                Err(e) => errors.push(format!("DisableOcMode: {e}")),
            }
        }

        match self.tuning.control_mode.as_str() {
            "Default" | "AMD Spec" => {
                if self.fused.ppt_w > 0 && self.cmds.rsmu_ppt != 0 {
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_ppt, self.cmds.mp1_ppt, &[self.fused.ppt_w * 1000]) {
                        Ok(_) => applied.push(format!("PPT={}W", self.fused.ppt_w)),
                        Err(e) => errors.push(format!("PPT: {e}")),
                    }
                }
                if self.fused.tdc_a > 0 && self.cmds.rsmu_tdc != 0 {
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_tdc, self.cmds.mp1_tdc, &[self.fused.tdc_a * 1000]) {
                        Ok(_) => applied.push(format!("TDC={}A", self.fused.tdc_a)),
                        Err(e) => errors.push(format!("TDC: {e}")),
                    }
                }
                if self.fused.edc_a > 0 && self.cmds.rsmu_edc != 0 {
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_edc, self.cmds.mp1_edc, &[self.fused.edc_a * 1000]) {
                        Ok(_) => applied.push(format!("EDC={}A", self.fused.edc_a)),
                        Err(e) => errors.push(format!("EDC: {e}")),
                    }
                }
                if self.fused.temp_c > 0 && self.cmds.rsmu_tctl_max != 0 {
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_tctl_max, self.cmds.mp1_tctl_max, &[self.fused.temp_c]) {
                        Ok(_) => applied.push(format!("TjMax={}°C", self.fused.temp_c)),
                        Err(e) => errors.push(format!("TjMax: {e}")),
                    }
                }
                if self.fused.fmax_mhz > 0 && self.cmds.rsmu_set_fmax_all != 0 {
                    let _ = self.send_rsmu_or_mp1(self.cmds.rsmu_set_fmax_all, 0, &[self.fused.fmax_mhz & 0xFFFFF]);
                }
            }
            "Eco Mode" => {
                for (label, r, m, val) in [
                    ("PPT=88W", self.cmds.rsmu_ppt, self.cmds.mp1_ppt, 88_000u32),
                    ("TDC=75A", self.cmds.rsmu_tdc, self.cmds.mp1_tdc, 75_000u32),
                    ("EDC=150A", self.cmds.rsmu_edc, self.cmds.mp1_edc, 150_000u32),
                ] {
                    if r != 0 || m != 0 {
                        match self.send_rsmu_or_mp1(r, m, &[val]) {
                            Ok(_) => applied.push(label.to_string()),
                            Err(e) => errors.push(format!("{label}: {e}")),
                        }
                    }
                }
            }
            "PBO" | "PBO Advanced" => {
                for (label, r, m, val) in [
                    (format!("PPT={}W", self.tuning.ppt_limit_w), self.cmds.rsmu_ppt, self.cmds.mp1_ppt, self.tuning.ppt_limit_w * 1000),
                    (format!("TDC={}A", self.tuning.tdc_limit_a), self.cmds.rsmu_tdc, self.cmds.mp1_tdc, self.tuning.tdc_limit_a * 1000),
                    (format!("EDC={}A", self.tuning.edc_limit_a), self.cmds.rsmu_edc, self.cmds.mp1_edc, self.tuning.edc_limit_a * 1000),
                    (format!("TjMax={}°C", self.tuning.thermal_limit_c), self.cmds.rsmu_tctl_max, self.cmds.mp1_tctl_max, self.tuning.thermal_limit_c),
                    (format!("Scalar={}x", self.tuning.pbo_scalar), self.cmds.rsmu_pbo_scalar, self.cmds.mp1_pbo_scalar, self.tuning.pbo_scalar * 100),
                ] {
                    if r != 0 || m != 0 {
                        match self.send_rsmu_or_mp1(r, m, &[val]) {
                            Ok(_) => applied.push(label),
                            Err(e) => errors.push(format!("{label}: {e}")),
                        }
                    }
                }
                if self.fused.fmax_mhz > 0 && self.cmds.rsmu_set_fmax_all != 0 {
                    let target = (self.fused.fmax_mhz + self.tuning.boost_override_mhz) & 0xFFFFF;
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_set_fmax_all, 0, &[target]) {
                        Ok(_) => applied.push(format!("FMax={}MHz", target)),
                        Err(e) => errors.push(format!("FMax: {e}")),
                    }
                }
            }
            "Manual" => {
                if self.cmds.rsmu_enable_oc != 0 || self.cmds.mp1_enable_oc != 0 {
                    match self.send_rsmu_or_mp1(self.cmds.rsmu_enable_oc, self.cmds.mp1_enable_oc, &[]) {
                        Ok(_) => {
                            self.oc_mode_active = true;
                            match self.send_rsmu_or_mp1(
                                self.cmds.rsmu_set_freq_all,
                                self.cmds.mp1_set_freq_all,
                                &[self.tuning.target_freq_mhz],
                            ) {
                                Ok(_) => applied.push(format!("AllCore={}MHz", self.tuning.target_freq_mhz)),
                                Err(e) => errors.push(format!("AllCoreFreq: {e}")),
                            }
                        }
                        Err(e) => errors.push(format!("EnableOcMode: {e}")),
                    }
                }
            }
            _ => {}
        }

        // 2. Curve Optimizer (All Cores / Per Core / OFF)
        match self.tuning.co_mode.as_str() {
            "OFF" => {
                if self.cmds.rsmu_set_co_all != 0 || self.cmds.mp1_set_co_all != 0 {
                    match self.send_rsmu_or_mp1(
                        self.cmds.rsmu_set_co_all,
                        self.cmds.mp1_set_co_all,
                        &[make_psm_margin_arg(0)],
                    ) {
                        Ok(_) => {
                            self.tuning.co_all_cores = 0;
                            self.tuning.co_per_core.fill(0);
                            applied.push("CO=OFF (0)".to_string());
                        }
                        Err(e) => errors.push(format!("CO OFF: {e}")),
                    }
                }
            }
            "All Cores" => {
                if self.cmds.rsmu_set_co_all != 0 || self.cmds.mp1_set_co_all != 0 {
                    let margin = self.tuning.co_all_cores;
                    match self.send_rsmu_or_mp1(
                        self.cmds.rsmu_set_co_all,
                        self.cmds.mp1_set_co_all,
                        &[make_psm_margin_arg(margin)],
                    ) {
                        Ok(_) => {
                            self.tuning.co_per_core.fill(margin);
                            applied.push(format!("CO All Cores={margin:+}"));
                        }
                        Err(e) => errors.push(format!("CO All Cores({margin}): {e}")),
                    }
                } else {
                    errors.push("CO All Cores unsupported on this CPU codename".to_string());
                }
            }
            "Per Core" | "Per Die" => {
                if self.cmds.rsmu_set_co_core != 0 || self.cmds.mp1_set_co_core != 0 {
                    let mut ok_count = 0usize;
                    for (i, &mask) in self.core_masks.iter().enumerate() {
                        let margin = self.tuning.co_per_core.get(i).copied().unwrap_or(0);
                        let arg = (mask & 0xFFF0_0000) | make_psm_margin_arg(margin);
                        match self.send_rsmu_or_mp1(
                            self.cmds.rsmu_set_co_core,
                            self.cmds.mp1_set_co_core,
                            &[arg],
                        ) {
                            Ok(_) => ok_count += 1,
                            Err(e) => errors.push(format!("CO C{i}({margin}): {e}")),
                        }
                    }
                    if ok_count > 0 {
                        applied.push(format!("CO Per Core ({ok_count}/{} cores)", self.core_masks.len()));
                    }
                } else {
                    errors.push("CO Per Core unsupported on this CPU codename".to_string());
                }
            }
            _ => {}
        }

        // 3. Hardware readback verification for Curve Optimizer
        if let Some(hw_margins) = self.read_hw_co_margins() {
            self.tuning.co_per_core = hw_margins.clone();
            if let Some(&first) = hw_margins.first() {
                if hw_margins.iter().all(|&m| m == first) {
                    self.tuning.co_all_cores = first;
                }
            }
        }

        eprintln!(
            "ryzencontrold apply_tuning: mode={} co={}({}) applied=[{}] errors=[{}]",
            self.tuning.control_mode,
            self.tuning.co_mode,
            self.tuning.co_all_cores,
            applied.join(", "),
            errors.join("; ")
        );

        if errors.is_empty() {
            ActionResult {
                ok: true,
                applied: Some(if applied.is_empty() {
                    "Tuning state updated".to_string()
                } else {
                    format!("Applied: {}", applied.join(", "))
                }),
                warnings: None,
                error: None,
            }
        } else if !applied.is_empty() {
            ActionResult {
                ok: true,
                applied: Some(format!("Applied: {}", applied.join(", "))),
                warnings: Some(format!("Partial SMU errors: {}", errors.join("; "))),
                error: None,
            }
        } else {
            ActionResult {
                ok: false,
                applied: None,
                warnings: None,
                error: Some(format!("SMU write failed: {}", errors.join("; "))),
            }
        }
    }

    pub fn reset_defaults(&mut self) -> ActionResult {
        let len = self.info.core_count.max(1);
        let mut def = TuningState::default();
        def.co_per_core = vec![0; len];
        if self.fused.ppt_w > 0 { def.ppt_limit_w = self.fused.ppt_w; }
        if self.fused.tdc_a > 0 { def.tdc_limit_a = self.fused.tdc_a; }
        if self.fused.edc_a > 0 { def.edc_limit_a = self.fused.edc_a; }
        if self.fused.temp_c > 0 { def.thermal_limit_c = self.fused.temp_c; }
        self.tuning = def;

        if self.info.is_root && self.allow_smu_writes && self.info.ryzen_smu_present {
            let req = TuningRequest {
                control_mode: Some("Default".to_string()),
                auto_overclock: Some(false),
                co_mode: Some("OFF".to_string()),
                co_all_cores: Some(0),
                co_per_core: Some(vec![0; len]),
                ppt_limit_w: None,
                tdc_limit_a: None,
                edc_limit_a: None,
                thermal_limit_c: None,
                boost_override_mhz: Some(0),
                pbo_scalar: Some(1),
                core_sync: Some(false),
                target_freq_mhz: None,
            };
            return self.apply_tuning(req);
        }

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

    fn send_smu_cmd_raw(&self, mailbox: &str, cmd: u32, args: &[u32]) -> std::io::Result<(u32, [u32; 6])> {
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
        let status = u32::from_le_bytes(resp);

        let mut out_args = [0u32; 6];
        if let Ok(raw) = fs::read(format!("{SMU_BASE}/smu_args")) {
            for (i, chunk) in raw.chunks_exact(4).take(6).enumerate() {
                out_args[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
        }
        Ok((status, out_args))
    }

    fn send_rsmu_or_mp1(&self, rsmu_cmd: u32, mp1_cmd: u32, args: &[u32]) -> Result<[u32; 6], String> {
        let mut last_err = String::new();
        if rsmu_cmd != 0 {
            match self.send_smu_cmd_raw("rsmu_cmd", rsmu_cmd, args) {
                Ok((SMU_STATUS_OK, out)) => return Ok(out),
                Ok((st, _)) => last_err = format!("rsmu 0x{rsmu_cmd:x} status=0x{st:x}"),
                Err(e) => last_err = format!("rsmu 0x{rsmu_cmd:x} io={e}"),
            }
        }
        if mp1_cmd != 0 {
            match self.send_smu_cmd_raw("mp1_smu_cmd", mp1_cmd, args) {
                Ok((SMU_STATUS_OK, out)) => return Ok(out),
                Ok((st, _)) => {
                    if !last_err.is_empty() {
                        last_err.push_str(", ");
                    }
                    last_err.push_str(&format!("mp1 0x{mp1_cmd:x} status=0x{st:x}"));
                }
                Err(e) => {
                    if !last_err.is_empty() {
                        last_err.push_str(", ");
                    }
                    last_err.push_str(&format!("mp1 0x{mp1_cmd:x} io={e}"));
                }
            }
        }
        if last_err.is_empty() {
            last_err = "no SMU opcode configured".to_string();
        }
        Err(last_err)
    }
}

fn read_trimmed(path: &str) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn codename_from_id(id: &str, drv_version: &str) -> String {
    match resolve_codename(id, drv_version) {
        Some(CpuCodename::Vermeer) => "Vermeer (Zen 3)".to_string(),
        Some(CpuCodename::Cezanne) => "Cezanne (Zen 3)".to_string(),
        Some(CpuCodename::Raphael) => "Raphael (Zen 4)".to_string(),
        Some(CpuCodename::Phoenix) => "Phoenix (Zen 4)".to_string(),
        Some(CpuCodename::HawkPoint) => "Hawk Point (Zen 4)".to_string(),
        Some(CpuCodename::StrixPoint) => "Strix Point (Zen 5)".to_string(),
        Some(CpuCodename::GraniteRidge) => "Granite Ridge (Zen 5)".to_string(),
        Some(CpuCodename::StrixHalo) => "Strix Halo (Zen 5)".to_string(),
        None => match id.parse::<u32>().ok() {
            Some(v) => format!("AMD Ryzen (ID {v})"),
            None => "Unknown".to_string(),
        },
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

fn probe_system(allow_smu_writes: bool) -> (SystemInfo, u32, Option<PathBuf>, Option<PathBuf>, Vec<u32>) {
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
    let mut core_masks = Vec::with_capacity(core_map.len());
    let mut topo: Vec<CoreTopoInfo> = Vec::with_capacity(core_map.len());
    for (idx, ((die_id, raw_core_id), mut c)) in core_map.into_iter().enumerate() {
        core_masks.push(make_core_mask(info.cpu_family, die_id, raw_core_id));
        c.core_id = idx;
        topo.push(c);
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
        info.codename_name = codename_from_id(&info.codename_id, &info.ryzen_smu_version);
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

    (info, pm_ver_raw, find_hwmon("k10temp"), find_hwmon("amdgpu"), core_masks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psm_margin_roundtrip() {
        for m in [-50, -30, -16, -15, -1, 0, 1, 10, 30] {
            let enc = make_psm_margin_arg(m);
            assert!(enc <= 0xFFFF);
            assert_eq!(decode_psm_margin(enc), m);
        }
        assert_eq!(make_psm_margin_arg(-16), 0xFFF0);
        assert_eq!(make_psm_margin_arg(-15), 0xFFF1);
        assert_eq!(make_psm_margin_arg(0), 0x0000);
    }

    #[test]
    fn core_mask_zen5_dual_ccd() {
        // Family 0x1A (26, Granite Ridge) 9950X: 8 cores on CCD0, 8 cores on CCD1
        assert_eq!(make_core_mask(26, 0, 0), 0x0000_0000);
        assert_eq!(make_core_mask(26, 0, 7), 0x0070_0000);
        assert_eq!(make_core_mask(26, 1, 8), 0x1000_0000);
        assert_eq!(make_core_mask(26, 1, 15), 0x1070_0000);
    }

    #[test]
    fn codename_mapping_supports_legacy_and_0_4_x() {
        // brauliobo/ryzen_smu 0.4.2
        assert_eq!(codename_from_id("26", "0.4.2"), "Strix Halo (Zen 5)");
        assert_eq!(codename_from_id("23", "0.4.2"), "Granite Ridge (Zen 5)");
        assert_eq!(codename_from_id("20", "0.4.2"), "Raphael (Zen 4)");
        let strix = SmuCommands::for_codename("26", "0.4.2");
        assert!(strix.is_apu);
        assert_eq!(strix.rsmu_set_co_all, 0x5D);
        assert_eq!(strix.mp1_set_co_all, 0x4C);
        assert_eq!(strix.rsmu_get_co_core, 0xAF);

        // legacy ryzen_smu 0.1.x
        assert_eq!(codename_from_id("24", "0.1.7"), "Strix Halo (Zen 5)");
        assert_eq!(codename_from_id("20", "0.1.7"), "Strix Point (Zen 5)");
        assert_eq!(codename_from_id("12", "0.1.7"), "Raphael (Zen 4)");
    }
}
