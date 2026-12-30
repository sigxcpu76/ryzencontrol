#[derive(Debug, Default)]
pub struct ParsedCore {
    pub temp_c: f64,
    pub power_w: f64,
    pub c0_pct: f64,
    pub c6_pct: f64,
    pub limit_ghz: f64,
    pub eff_clock_mhz: f64,
}

#[derive(Debug, Default)]
pub struct ParsedPmTable {
    pub valid: bool,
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
    pub ccd0_temp_c: f64,
    pub ccd1_temp_c: f64,
    pub ccd0_peak_temp_c: f64,
    pub ccd1_peak_temp_c: f64,
    pub peak_clock_mhz: f64,
    pub avg_clock_mhz: f64,
    pub cores: Vec<ParsedCore>,
}

fn read_f32(raw: &[u8], offset: usize) -> f64 {
    if offset + 4 > raw.len() {
        return 0.0;
    }
    let bytes = [raw[offset], raw[offset + 1], raw[offset + 2], raw[offset + 3]];
    let v = f32::from_le_bytes(bytes) as f64;
    if v.is_finite() { v } else { 0.0 }
}

pub fn parse_pm_table(raw: &[u8], version: u32, core_count: usize) -> ParsedPmTable {
    let mut m = ParsedPmTable::default();
    if raw.len() < 0x150 {
        return m;
    }

    // Granite Ridge (Zen 5, 0x620205) — verified live on Ryzen 9 9950X
    if version == 0x620205 || raw.len() == 0x994 {
        m.valid = true;
        m.ppt_limit_w = read_f32(raw, 0x008);
        m.ppt_value_w = read_f32(raw, 0x00c);
        m.tdc_limit_a = read_f32(raw, 0x020);
        m.tdc_value_a = read_f32(raw, 0x024);
        m.thm_limit_c = read_f32(raw, 0x028);
        m.thm_value_c = read_f32(raw, 0x02c);
        m.vcore_peak_v = read_f32(raw, 0x048);
        m.vcore_avg_v = read_f32(raw, 0x04c);
        m.edc_value_a = read_f32(raw, 0x050);
        m.soc_current_a = read_f32(raw, 0x054);
        m.soc_voltage_v = read_f32(raw, 0x0d4);
        m.soc_telemetry_voltage_v = read_f32(raw, 0x0d8);
        m.soc_power_w = m.soc_telemetry_voltage_v * m.soc_current_a;
        m.vddio_voltage_v = read_f32(raw, 0x0e8);
        m.edc_limit_a = read_f32(raw, 0x0fc);
        m.fclk_mhz = read_f32(raw, 0x11c);
        m.uclk_mhz = read_f32(raw, 0x12c);
        m.mclk_mhz = read_f32(raw, 0x13c);

        m.ccd0_temp_c = read_f32(raw, 0x94c);
        m.ccd1_temp_c = read_f32(raw, 0x950);
        m.ccd0_peak_temp_c = read_f32(raw, 0x98c);
        m.ccd1_peak_temp_c = read_f32(raw, 0x990);

        let n = core_count.min(16);
        let mut sum_clk = 0.0;
        let mut active = 0usize;
        for i in 0..n {
            let eff = read_f32(raw, 0x7b4 + i * 4);
            if eff > m.peak_clock_mhz {
                m.peak_clock_mhz = eff;
            }
            if eff > 10.0 {
                sum_clk += eff;
                active += 1;
            }
            m.cores.push(ParsedCore {
                temp_c: read_f32(raw, 0x534 + i * 4),
                power_w: read_f32(raw, 0x574 + i * 4),
                c0_pct: read_f32(raw, 0x5f4 + i * 4),
                c6_pct: read_f32(raw, 0x634 + i * 4),
                limit_ghz: read_f32(raw, 0x6f4 + i * 4),
                eff_clock_mhz: eff,
            });
        }
        if active > 0 {
            m.avg_clock_mhz = sum_clk / active as f64;
        }
        return m;
    }

    // Generic fallback for Raphael / Vermeer
    m.valid = true;
    m.ppt_limit_w = read_f32(raw, 0x000);
    m.ppt_value_w = read_f32(raw, 0x004);
    m.tdc_limit_a = read_f32(raw, 0x008);
    m.tdc_value_a = read_f32(raw, 0x00c);
    m.thm_limit_c = read_f32(raw, 0x010);
    m.thm_value_c = read_f32(raw, 0x014);
    m.edc_limit_a = read_f32(raw, 0x020);
    m.edc_value_a = read_f32(raw, 0x024);
    for _ in 0..core_count.min(16) {
        m.cores.push(ParsedCore::default());
    }
    m
}
