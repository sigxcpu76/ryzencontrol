use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CoreTopoInfo {
    pub core_id: usize,
    pub ccd_index: usize,
    pub thread_ids: Vec<usize>,
    pub pref_core_rank: i32,
    pub ccd_best_marker: u8, // 1 = star, 2 = dot
    pub global_best_marker: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub cpu_model: String,
    pub cpu_family: u32,
    pub cpu_model_num: u32,
    pub cpu_stepping: u32,
    pub core_count: usize,
    pub thread_count: usize,
    pub ccd_count: usize,
    pub scaling_driver: String,
    pub boost_enabled: bool,

    pub ryzen_smu_present: bool,
    pub ryzen_smu_version: String,
    pub smu_fw_version: String,
    pub codename_id: String,
    pub codename_name: String,
    pub pm_table_version: String,
    pub pm_table_size: u32,

    pub msr_available: bool,
    pub is_root: bool,
    pub smu_writes_enabled: bool,

    pub memory_total_gb: u32,
    pub memory_type: String,
    pub memory_speed_mts: u32,

    pub topology: Vec<CoreTopoInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CoreTelemetry {
    pub core_id: usize,
    pub ccd_index: usize,
    pub pref_core_rank: i32,
    pub ccd_best_marker: u8,
    pub global_best_marker: u8,
    pub temp_c: f64,
    pub power_w: f64,
    pub c0_pct: f64,
    pub c6_pct: f64,
    pub limit_ghz: f64,
    pub eff_clock_mhz: f64,
    pub cur_freq_mhz: f64,
    pub voltage_v: f64,
    pub co_offset: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TuningState {
    pub control_mode: String,
    pub auto_overclock: bool,
    pub co_mode: String,
    pub co_all_cores: i32,
    pub co_per_core: Vec<i32>,
    pub ppt_limit_w: u32,
    pub tdc_limit_a: u32,
    pub edc_limit_a: u32,
    pub thermal_limit_c: u32,
    pub boost_override_mhz: u32,
    pub pbo_scalar: u32,
    pub core_sync: bool,
    pub target_freq_mhz: u32,
}

impl Default for TuningState {
    fn default() -> Self {
        Self {
            control_mode: "Default".to_string(),
            auto_overclock: false,
            co_mode: "OFF".to_string(),
            co_all_cores: 0,
            co_per_core: vec![0; 16],
            ppt_limit_w: 200,
            tdc_limit_a: 160,
            edc_limit_a: 225,
            thermal_limit_c: 90,
            boost_override_mhz: 0,
            pbo_scalar: 1,
            core_sync: false,
            target_freq_mhz: 4300,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub pm_valid: bool,
    pub ppt_limit_w: f64,
    pub ppt_value_w: f64,
    pub tdc_limit_a: f64,
    pub tdc_value_a: f64,
    pub edc_limit_a: f64,
    pub edc_value_a: f64,
    pub thm_limit_c: f64,
    pub thm_value_c: f64,

    pub vcore_peak_v: f64,
    pub vcore_avg_v: f64,
    pub soc_voltage_v: f64,
    pub soc_telemetry_voltage_v: f64,
    pub vddio_voltage_v: f64,
    pub soc_current_a: f64,
    pub soc_power_w: f64,

    pub fclk_mhz: f64,
    pub uclk_mhz: f64,
    pub mclk_mhz: f64,
    pub mem_clock_mts: f64,

    pub ccd0_temp_c: f64,
    pub ccd1_temp_c: f64,
    pub ccd0_peak_temp_c: f64,
    pub ccd1_peak_temp_c: f64,
    pub igpu_temp_c: f64,

    pub peak_clock_mhz: f64,
    pub avg_clock_mhz: f64,
    pub boost_enabled: bool,

    pub cores: Vec<CoreTelemetry>,
    pub tuning_state: TuningState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TuningRequest {
    pub control_mode: Option<String>,
    pub auto_overclock: Option<bool>,
    pub co_mode: Option<String>,
    pub co_all_cores: Option<i32>,
    pub co_per_core: Option<Vec<i32>>,
    pub ppt_limit_w: Option<u32>,
    pub tdc_limit_a: Option<u32>,
    pub edc_limit_a: Option<u32>,
    pub thermal_limit_c: Option<u32>,
    pub boost_override_mhz: Option<u32>,
    pub pbo_scalar: Option<u32>,
    pub core_sync: Option<bool>,
    pub target_freq_mhz: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub control_mode: String,
    pub auto_overclock: bool,
    pub co_mode: String,
    pub co_all_cores: i32,
    #[serde(default)]
    pub co_per_core: Vec<i32>,
    pub ppt_limit_w: u32,
    pub tdc_limit_a: u32,
    pub edc_limit_a: u32,
    pub thermal_limit_c: u32,
    pub boost_override_mhz: u32,
    pub pbo_scalar: u32,
    pub core_sync: bool,
    pub target_freq_mhz: u32,
}
